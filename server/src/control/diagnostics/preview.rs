//! One bounded, process-local snapshot. A retry always reuses its exact bytes.
use super::{crash_reports, upload, Archive, ControlService, Failure};
use control_api::{
    DiagnosticsCancelAction, DiagnosticsCancelInput, DiagnosticsCancelResult,
    DiagnosticsCancelState as State, DiagnosticsPreview, DiagnosticsPreviewInput,
    DiagnosticsUploadResult,
};
use parking_lot::Mutex;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const TTL: Duration = Duration::from_secs(600);

pub(super) struct Package {
    pub(super) destination: url::Url,
    pub(super) archive: Archive,
    pub(super) meta: String,
}

async fn build(
    service: &ControlService,
    input: DiagnosticsPreviewInput,
) -> Result<(DiagnosticsPreview, Package), Failure> {
    let locale = input.locale.unwrap_or_else(|| "en-US".into());
    if input.note.chars().count() > 2000 || !matches!(locale.as_str(), "en-US" | "zh-CN" | "pt-BR")
    {
        return Err(Failure::INVALID);
    }
    let report = service.capture.report();
    if report.capture.state == control_api::CaptureState::Recording {
        return Err(Failure::BUSY);
    }
    let (summary, redactor, path) = super::sources(service).await.map_err(|_| Failure::LOCAL)?;

    let destination = upload::destination()?;
    let assemble = move || {
        let note = redactor.redact(&super::redact::hide_home(
            &input.note,
            dirs::home_dir().as_deref(),
        ));
        if note.chars().count() > 2000 {
            return Err(Failure::INVALID);
        }
        let crashes = if input.include_crash_summaries {
            crash_reports::collect()
        } else {
            Default::default()
        };
        let app_version = summary.app_version.clone();
        let archive = super::build_archive(
            summary,
            &path,
            &redactor,
            &crashes.items,
            &report,
            super::Destination::Upload,
        )
        .map_err(|e| match e {
            crate::Error::PayloadTooLarge(_) => Failure(413, "too_large", None),
            _ => Failure::LOCAL,
        })?;
        let meta = serde_json::json!({
            "v": 1,
            "submission_id": Uuid::new_v4().to_string(),
            "app_version": app_version,
            "server_version": env!("CARGO_PKG_VERSION"),
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "locale": locale,
            "note": note,
            "files": archive.files,
        })
        .to_string();
        if meta.len() > 32768 {
            return Err(Failure::INVALID);
        }
        let preview = DiagnosticsPreview {
            capture: report.capture,
            preview_id: Uuid::new_v4().to_string(),
            expires_in_seconds: TTL.as_secs(),
            destination_host: destination.host_str().unwrap_or_default().into(),
            files: archive.files.clone(),
            zip_bytes: archive.zip.len(),
            source_log_count: archive.source_log_count,
            event_count: archive.event_count,
            included_count: crashes.items.len(),
            omitted_count: crashes.omitted,
            warnings: crashes.warnings,
            sanitized_note: note,
        };
        Ok((
            preview,
            Package {
                destination,
                archive,
                meta,
            },
        ))
    };
    tokio::task::spawn_blocking(assemble)
        .await
        .map_err(|_| Failure::LOCAL)?
}

#[derive(Clone, Default)]
pub(crate) struct Snapshots {
    current: Arc<Mutex<Option<Snapshot>>>,
    building: Arc<tokio::sync::Mutex<()>>,
}
struct Snapshot {
    id: String,
    created: Instant,
    phase: Phase,
}
enum Phase {
    Ready(Arc<Package>),
    Sending(CancellationToken),
    Unknown(Arc<Package>),
    Accepted(DiagnosticsUploadResult),
}

// A dropped HTTP handler must never leave a permanently busy slot.
struct Attempt<'a> {
    owner: &'a Snapshots,
    package: Arc<Package>,
    id: &'a str,
}
impl Drop for Attempt<'_> {
    fn drop(&mut self) {
        let mut current = self.owner.current.lock();
        if let Some(s) = current
            .as_mut()
            .filter(|s| s.id == self.id && matches!(s.phase, Phase::Sending(_)))
        {
            if s.created.elapsed() >= TTL {
                *current = None
            } else {
                s.phase = Phase::Unknown(self.package.clone())
            }
        }
    }
}

impl Snapshots {
    pub(crate) async fn prepare(
        &self,
        service: &ControlService,
        input: DiagnosticsPreviewInput,
    ) -> Result<DiagnosticsPreview, Failure> {
        let _guard = self.building.try_lock().map_err(|_| Failure::BUSY)?;
        {
            let mut slot = self.current.lock();
            if slot
                .as_ref()
                .is_some_and(|s| matches!(s.phase, Phase::Sending(_) | Phase::Unknown(_)))
            {
                return Err(Failure::BUSY);
            }
            *slot = None;
        }
        let (preview, package) = build(service, input).await?;
        let id = preview.preview_id.clone();
        *self.current.lock() = Some(Snapshot {
            id: id.clone(),
            created: Instant::now(),
            phase: Phase::Ready(Arc::new(package)),
        });
        let weak = Arc::downgrade(&self.current);
        tokio::spawn(async move {
            tokio::time::sleep(TTL).await;
            if let Some(owner) = weak.upgrade() {
                let mut slot = owner.lock();
                if slot
                    .as_ref()
                    .is_some_and(|s| s.id == id && !matches!(s.phase, Phase::Sending(_)))
                {
                    *slot = None
                }
            }
        });
        Ok(preview)
    }

    pub(crate) async fn submit(
        &self,
        store: &crate::storage::Store,
        id: &str,
    ) -> Result<DiagnosticsUploadResult, Failure> {
        let token = CancellationToken::new();
        let package = {
            let mut slot = self.current.lock();
            let s = slot
                .as_mut()
                .filter(|s| s.id == id)
                .ok_or(Failure::EXPIRED)?;
            if s.created.elapsed() >= TTL {
                return Err(Failure::EXPIRED);
            }
            let package = match &s.phase {
                Phase::Accepted(r) => return Ok(r.clone()),
                Phase::Sending(_) => return Err(Failure::BUSY),
                Phase::Ready(p) | Phase::Unknown(p) => p.clone(),
            };
            s.phase = Phase::Sending(token.clone());
            package
        };
        let attempt = Attempt {
            owner: self,
            package,
            id,
        };
        let report_id = tokio::select! {
            biased;
            _=token.cancelled()=>Err(Failure::UNKNOWN),
            result=upload::send(store,&attempt.package)=>result,
        };
        let mut slot = self.current.lock();
        let s = slot
            .as_mut()
            .filter(|s| s.id == id)
            .ok_or(Failure::EXPIRED)?;
        match report_id {
            Ok(report_id) => {
                let receipt = DiagnosticsUploadResult {
                    report_id,
                    zip_bytes: attempt.package.archive.zip.len(),
                    file_count: attempt.package.archive.files.len(),
                };
                s.phase = Phase::Accepted(receipt.clone());
                if s.created.elapsed() >= TTL {
                    *slot = None
                }
                Ok(receipt)
            }
            Err(e) => {
                if s.created.elapsed() >= TTL {
                    *slot = None
                } else if e.1 != "receipt_unknown" {
                    s.phase = Phase::Ready(attempt.package.clone())
                }
                Err(e)
            }
        }
    }

    pub(crate) fn cancel(&self, input: DiagnosticsCancelInput) -> DiagnosticsCancelResult {
        let mut slot = self.current.lock();
        let mut report_id = None;
        let state = match slot
            .as_ref()
            .filter(|s| s.id == input.preview_id)
            .map(|s| &s.phase)
        {
            None => State::Discarded,
            Some(Phase::Sending(token)) => {
                token.cancel();
                State::Stopping
            }
            Some(Phase::Accepted(r)) => {
                report_id = Some(r.report_id.clone());
                State::Accepted
            }
            Some(Phase::Unknown(_)) if matches!(input.action, DiagnosticsCancelAction::Stop) => {
                State::Unknown
            }
            _ => {
                *slot = None;
                State::Discarded
            }
        };
        DiagnosticsCancelResult { state, report_id }
    }
}
