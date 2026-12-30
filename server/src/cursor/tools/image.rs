//! One task owns each generation, from chat confirmation through the write receipt.
mod confirmation;

use super::{
    runtime::{now_ms, ExecStage},
    tool_call_dispatch::ToolStart,
    *,
};
use crate::{
    cursor::transport::TransportHandle,
    image_generation::{self, Candidate, Request},
    model::ToolResult,
};
use confirmation::Confirmation;
use control_api::{ImageGenerationMode as Mode, ImageGenerationSettings};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::{sync::oneshot, time::timeout};
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub struct ImageContext {
    plugins: Option<crate::plugin::PluginRegistry>,
    settings: ImageGenerationSettings,
    candidates: Vec<Candidate>,
    root: PathBuf,
    run: String,
    pub(crate) round_id: String,
}

impl std::fmt::Debug for ImageContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImageContext")
            .field("candidates", &self.candidates)
            .finish_non_exhaustive()
    }
}

pub(crate) async fn prepare(
    store: &Store,
    plugins: Option<&crate::plugin::PluginRegistry>,
    env: impl std::future::Future<Output = Option<pb::RequestContextEnv>>,
    run: String,
) -> Result<Option<Arc<ImageContext>>> {
    let settings = store.image_settings().await?;
    if settings.mode == Mode::Off {
        return Ok(None);
    }
    let mut candidates = store
        .image_models()
        .await?
        .iter()
        .filter_map(|m| Candidate::new(m).ok())
        .collect::<Vec<_>>();
    if let Some(registry) = plugins {
        candidates.extend(registry.image_models().await.iter().map(Candidate::plugin));
    }
    if candidates.is_empty()
        || (settings.mode == Mode::Fixed
            && !candidates
                .iter()
                .any(|m| Some(&m.id) == settings.model_hash.as_ref()))
    {
        return Ok(None);
    }
    // Resolve a missing workspace only for a usable image configuration.
    let Some(env) = env.await else {
        return Ok(None);
    };
    let [workspace] = env.workspace_paths.as_slice() else {
        return Ok(None);
    };
    let root = Path::new(workspace);
    if !root.is_absolute()
        || root.parent().is_none()
        || workspace.starts_with("//")
        || workspace.starts_with(r"\\")
        || env.is_working_dir_home_dir == Some(true)
        || root
            .components()
            .any(|c| c == std::path::Component::ParentDir)
        || !safe_root(root).await
    {
        return Ok(None);
    }
    Ok(Some(Arc::new(ImageContext {
        plugins: plugins.cloned(),
        settings,
        candidates,
        root: root.into(),
        run,
        round_id: String::new(),
    })))
}

async fn safe_root(root: &Path) -> bool {
    if !tokio::fs::metadata(root).await.is_ok_and(|m| m.is_dir()) {
        return false;
    }
    match tokio::fs::symlink_metadata(root.join("assets")).await {
        Ok(m) => m.is_dir() && !m.is_symlink(),
        Err(err) => err.kind() == std::io::ErrorKind::NotFound,
    }
}

type Emit = Arc<dyn Fn(&pb::AgentServerMessage) -> Result<()> + Send + Sync>;
#[derive(Clone)]
pub(super) struct Channel {
    emit: Emit,
    superseded: CancellationToken,
    finished: CancellationToken,
    disconnected: CancellationToken,
}
impl ToolDispatcher {
    pub(crate) fn with_image_channel(
        mut self,
        handle: TransportHandle,
        superseded: CancellationToken,
        finished: CancellationToken,
    ) -> Self {
        self.image_channel = Some(Channel {
            disconnected: handle.disconnect_token(),
            emit: Arc::new(move |m| handle.emit(m)),
            superseded,
            finished,
        });
        self
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    description: String,
    filename: Option<String>,
    aspect_ratio: Option<String>,
    #[serde(default)]
    ask_for_model: bool,
}

impl Args {
    fn parse(call: &ToolCall) -> Result<Self> {
        let args:Self=serde_json::from_value(call.arguments.clone()).map_err(|_|{
            Error::Protocol("Expected a text description, optional PNG name, aspect ratio and ask_for_model. Reference images are unsupported.".into())
        })?;
        validate_prompt(&args.description)?;
        args.size()?;
        let name = args.stem();
        if name.is_empty()
            || name.len() > 120
            || !name
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
        {
            return Err(Error::Protocol(
                "Use a simple PNG filename without a directory.".into(),
            ));
        }
        Ok(args)
    }
    fn stem(&self) -> &str {
        let file = self.filename.as_deref().unwrap_or("image");
        file.strip_suffix(".png").unwrap_or(file)
    }
    fn size(&self) -> Result<&'static str> {
        match self.aspect_ratio.as_deref().unwrap_or("1:1") {
            "1:1" => Ok("1024x1024"),
            "3:2" => Ok("1536x1024"),
            "2:3" => Ok("1024x1536"),
            _ => Err(Error::Protocol(
                "Supported aspect ratios are 1:1, 3:2 and 2:3.".into(),
            )),
        }
    }
}
fn validate_prompt(prompt: &str) -> Result<()> {
    if prompt.trim().is_empty() || prompt.len() > 32000 {
        return Err(Error::Protocol("Invalid image description.".into()));
    }
    Ok(())
}

pub(super) async fn start(
    dispatcher: &ToolDispatcher,
    call: &ToolCall,
    context: &ExecContext,
) -> Result<ToolStart> {
    let Some(images) = context.images.clone() else {
        return Err(Error::Protocol(
            "Image generation is unavailable in this workspace.".into(),
        ));
    };
    let args = Args::parse(call)?;
    let (Some(channel), Some(store)) = (dispatcher.image_channel.clone(), dispatcher.store.clone())
    else {
        return Err(Error::Protocol("Image transport unavailable".into()));
    };
    let runtime = dispatcher.runtime.clone();
    let cancel = runtime.image_cancel.lock().clone();
    let shutdown = dispatcher.tasks.cancellation();
    let sender = dispatcher.results.clone();
    let question = Confirmation::new(&images, &args)?;
    let (tx, rx) = oneshot::channel();
    let id = runtime.reserve_query(call, Some(tx)).await?;
    let job = Job {
        runtime,
        context: context.clone(),
        images,
        call: call.clone(),
        started: now_ms(),
        args,
        store,
        emit: channel.emit,
    };
    let messages = question.messages(&job, id);
    dispatcher.tasks.spawn("cursor.generate_image", async move {
        tokio::select! {
            biased;
            _=cancel.cancelled()=>{},
            _=shutdown.cancelled()=>{},
            _=channel.finished.cancelled()=>{},
            _=channel.superseded.cancelled()=>{},
            _=channel.disconnected.cancelled()=>{},
            result=job.execute(question,id,rx)=>sender.send(job.complete(result)).await,
        }
    });
    Ok(ToolStart {
        messages,
        completion: None,
    })
}

struct Job {
    runtime: CursorToolRuntime,
    context: ExecContext,
    images: Arc<ImageContext>,
    call: ToolCall,
    started: u64,
    args: Args,
    store: Store,
    emit: Emit,
}
impl Job {
    async fn execute(
        &self,
        question: Confirmation,
        id: u32,
        rx: oneshot::Receiver<pb::InteractionResponse>,
    ) -> Result<(String, String)> {
        let candidate = self.confirm(question, id, rx).await?;
        let root = &self.images.root;
        if !safe_root(root).await {
            return Err(Error::Protocol(
                "Invalid workspace assets directory.".into(),
            ));
        }
        let name = format!("{}-{}.png", self.args.stem(), uuid::Uuid::new_v4().simple());
        let path = root.join("assets").join(name);
        let picture = image_generation::generate(
            &self.store,
            Request {
                plugins: self.images.plugins.as_ref(),
                candidate,
                settings: Some(&self.images.settings),
                prompt: &self.args.description,
                size: self.args.size()?,
                conversation: &self.context.conversation_id,
                run: &self.images.run,
                call_id: format!("image:{}:{}", self.images.round_id, self.call.call_id),
            },
        )
        .await?;
        let failed = || {
            Error::Protocol("Image generated, but saving failed or could not be confirmed. Charges may apply. Do not regenerate automatically.".into())
        };
        if !safe_root(root).await
            || !matches!(tokio::fs::symlink_metadata(&path).await,Err(e) if e.kind()==std::io::ErrorKind::NotFound)
        {
            return Err(failed());
        }
        let (tx, rx) = oneshot::channel();
        let id = self
            .runtime
            .reserve_exec_stage(
                &self.call,
                &self.context,
                ExecStage::ImageWrite(tx),
                Some(self.started),
            )
            .await?;
        let size = picture.bytes.len();
        let message = codec::image_write_request(
            id,
            &self.call,
            path.to_string_lossy().into_owned(),
            picture.bytes,
        );
        let sent = (self.emit)(&message);
        drop(message);
        if sent.is_err() {
            self.runtime.discard_exec(id).await;
            return Err(failed());
        }
        let result = timeout(Duration::from_secs(90), rx).await;
        self.runtime.discard_exec(id).await;
        let Some(pb::write_result::Result::Success(saved)) =
            result.ok().and_then(|r| r.ok()).and_then(|r| r.result)
        else {
            return Err(failed());
        };
        if saved.file_size as usize != size || path != Path::new(&saved.path) {
            return Err(failed());
        }
        Ok((saved.path, picture.preview))
    }

    fn complete(&self, outcome: Result<(String, String)>) -> ToolCompletion {
        use pb::generate_image_result::Result as R;
        let (result, content, preview) = match outcome {
            Ok((path, preview)) => (
                R::Success(pb::GenerateImageSuccess {
                    file_path: path.clone(),
                    image_data: String::new(),
                }),
                format!("Saved PNG to {path}"),
                Some(preview.into()),
            ),
            Err(err) => {
                let error = match err {
                    Error::Protocol(msg) | Error::Config(msg) | Error::Provider(msg) => msg,
                    _ => String::from("Image generation unavailable or status unknown. Do not retry automatically."),
                };
                (
                    R::Error(pb::GenerateImageError {
                        error: error.clone(),
                    }),
                    error,
                    None,
                )
            }
        };
        let tool = pb::tool_call::Tool::GenerateImageToolCall(pb::GenerateImageToolCall {
            args: Some(pb::GenerateImageArgs {
                description: self.args.description.clone(),
                file_path: self.args.filename.clone(),
                aspect_ratio: self.args.aspect_ratio.clone(),
                ..Default::default()
            }),
            result: Some(pb::GenerateImageResult {
                result: Some(result),
            }),
        });
        let mut completion = ToolCompletion::new(
            &self.call,
            self.started,
            ToolResult {
                call_id: self.call.call_id.clone(),
                content,
                is_error: preview.is_none(),
                image: None,
            },
            tool,
        );
        completion.image_preview = preview;
        completion
    }
}
#[cfg(test)]
mod tests;
