//! Storage quota, retention, pinning, persisted jobs, audit events, reset, and export/import endpoints.
use axum::{
    body::{to_bytes, Body},
    extract::{Path, Query, State},
    http::header,
    response::Response,
    Json,
};
use control_api as api;
use serde::Deserialize;

use crate::{
    control::ControlService,
    storage::{
        ConversationFilter, ConversationListQuery, ConversationSort, StatisticsStorageScope,
        StorageQuota, StorageRetention,
    },
};

use super::{
    error::{ApiError, ApiJson, ApiResult},
    mapping,
};

const CONVERSATION_USAGE_LIMIT: i64 = 500;
const MAX_ARCHIVE_UPLOAD_BYTES: usize = 128 * 1024 * 1024;

pub(super) async fn get_quota(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::QuotaStatus>> {
    Ok(Json(mapping::quota_status(service.storage_quota().await?)))
}

pub(super) async fn update_quota(
    State(service): State<ControlService>,
    ApiJson(body): ApiJson<api::StorageQuotaInput>,
) -> ApiResult<Json<api::QuotaStatus>> {
    let saved = service
        .set_storage_quota(StorageQuota {
            limit_bytes: body.limit_bytes,
        })
        .await?;
    Ok(Json(mapping::quota_status(saved)))
}

pub(super) async fn report(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::StorageReport>> {
    Ok(Json(mapping::storage_report(
        service.storage_report().await?,
    )))
}

pub(super) async fn tables(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::StorageTableUsage>> {
    Ok(Json(mapping::table_usage(
        service.storage_table_usage().await?,
    )))
}

pub(super) async fn get_statistics(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::StatisticsStorage>> {
    Ok(Json(mapping::statistics_storage(
        service.statistics_storage().await?,
    )))
}

pub(super) async fn clear_statistics(
    State(service): State<ControlService>,
    ApiJson(body): ApiJson<api::ClearStatisticsStorageInput>,
) -> ApiResult<Json<api::StatisticsStorage>> {
    let stats = match body.scope {
        api::StatisticsStorageScope::Details => service.clear_statistics_storage().await?,
        api::StatisticsStorageScope::All => service.clear_all_statistics_storage().await?,
    };
    let _ = StatisticsStorageScope::Details;
    Ok(Json(mapping::statistics_storage(stats)))
}

pub(super) async fn get_retention(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::StorageRetention>> {
    let retention = service.storage_retention().await?;
    Ok(Json(api::StorageRetention {
        enabled: retention.enabled,
        retention_days: retention.retention_days,
    }))
}

pub(super) async fn update_retention(
    State(service): State<ControlService>,
    ApiJson(body): ApiJson<api::StorageRetention>,
) -> ApiResult<Json<api::StorageRetention>> {
    let current = service.storage_retention().await?;
    let saved = service
        .set_storage_retention(StorageRetention {
            enabled: body.enabled,
            retention_days: body.retention_days,
            explicitly_confirmed: body.enabled || current.explicitly_confirmed,
        })
        .await?;
    Ok(Json(api::StorageRetention {
        enabled: saved.enabled,
        retention_days: saved.retention_days,
    }))
}

pub(super) async fn list_conversations(
    State(service): State<ControlService>,
    Query(query): Query<api::StorageConversationsQuery>,
) -> ApiResult<Json<api::StorageConversationList>> {
    let sort = match query.sort.unwrap_or_default() {
        api::StorageConversationSort::UpdatedDesc => ConversationSort::UpdatedDesc,
        api::StorageConversationSort::SizeDesc => ConversationSort::SizeDesc,
    };
    let filter = match query.filter.unwrap_or_default() {
        api::StorageConversationFilter::All => ConversationFilter::All,
        api::StorageConversationFilter::Unpinned => ConversationFilter::Unpinned,
        api::StorageConversationFilter::Pinned => ConversationFilter::Pinned,
        api::StorageConversationFilter::Stale30d => ConversationFilter::Stale30d,
    };
    let list = service
        .conversation_usage_list(&ConversationListQuery {
            sort,
            filter,
            q: query.q,
            limit: query.limit,
            offset: query.offset,
        })
        .await?;
    Ok(Json(api::StorageConversationList {
        items: list
            .items
            .into_iter()
            .map(mapping::storage_conversation)
            .collect(),
        total_count: list.total_count,
        filtered_count: list.filtered_count,
        total_bytes: list.total_bytes,
        total_attachment_bytes: list.total_attachment_bytes,
        has_more: list.has_more,
    }))
}

pub(super) async fn preview_conversation(
    State(service): State<ControlService>,
    Path(conversation_id): Path<String>,
) -> ApiResult<Json<api::StorageConversationPreview>> {
    let preview = service.conversation_preview(&conversation_id).await?;
    Ok(Json(mapping::storage_conversation_preview(preview)))
}

pub(super) async fn pin_conversation(
    State(service): State<ControlService>,
    Path(conversation_id): Path<String>,
    ApiJson(body): ApiJson<api::PinConversationInput>,
) -> ApiResult<Json<api::StorageConversation>> {
    let updated = service
        .store()
        .set_conversation_pinned(&conversation_id, body.pinned)
        .await?;
    Ok(Json(mapping::storage_conversation(updated)))
}

pub(super) async fn conversation_sizes(
    State(service): State<ControlService>,
    ApiJson(body): ApiJson<api::StorageConversationIdsInput>,
) -> ApiResult<Json<api::StorageConversationSizeList>> {
    validate_conversation_ids(&body.conversation_ids)?;
    let items = service
        .conversation_sizes(&body.conversation_ids)
        .await?
        .into_iter()
        .map(|item| api::StorageConversationSize {
            conversation_id: item.conversation_id,
            bytes: item.bytes,
        })
        .collect();
    Ok(Json(api::StorageConversationSizeList { items }))
}

pub(super) async fn conversation_bytes(
    State(service): State<ControlService>,
    ApiJson(body): ApiJson<api::StorageConversationIdsInput>,
) -> ApiResult<Json<api::StorageConversationBytes>> {
    validate_conversation_ids(&body.conversation_ids)?;
    let bytes = service.conversation_bytes(&body.conversation_ids).await?;
    Ok(Json(api::StorageConversationBytes { bytes }))
}

pub(super) async fn prune(
    State(service): State<ControlService>,
    ApiJson(body): ApiJson<api::StoragePruneInput>,
) -> ApiResult<Json<api::StoragePruneResult>> {
    let outcomes = service
        .prune_conversations(
            &body.conversation_ids,
            mapping::domain_prune_mode(body.mode),
        )
        .await?
        .into_iter()
        .map(mapping::prune_outcome)
        .collect();
    Ok(Json(api::StoragePruneResult { outcomes }))
}

pub(super) async fn maintain(
    State(service): State<ControlService>,
    ApiJson(body): ApiJson<api::StorageMaintainInput>,
) -> ApiResult<Json<api::StorageMaintenanceStatus>> {
    Ok(Json(mapping::maintenance_status(
        service.maintain_storage(body.convert_auto_vacuum).await?,
    )))
}

pub(super) async fn list_jobs(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::StorageJobList>> {
    let items = service
        .store()
        .list_storage_jobs(50)
        .await?
        .into_iter()
        .map(mapping::storage_job)
        .collect();
    Ok(Json(api::StorageJobList { items }))
}

pub(super) async fn start_job(
    State(service): State<ControlService>,
    ApiJson(body): ApiJson<api::StartStorageJobInput>,
) -> ApiResult<Json<api::StorageJob>> {
    let job = service
        .store()
        .start_storage_job(mapping::domain_job_kind(body.kind))
        .await?;
    Ok(Json(mapping::storage_job(job)))
}

pub(super) async fn get_job(
    State(service): State<ControlService>,
    Path(job_id): Path<String>,
) -> ApiResult<Json<api::StorageJob>> {
    let job = service
        .store()
        .storage_job(&job_id)
        .await?
        .ok_or_else(|| ApiError::not_found(format!("storage job {job_id}")))?;
    Ok(Json(mapping::storage_job(job)))
}

pub(super) async fn cancel_job(
    State(service): State<ControlService>,
    Path(job_id): Path<String>,
) -> ApiResult<Json<api::StorageJob>> {
    let job = service
        .store()
        .cancel_storage_job(&job_id)
        .await?
        .ok_or_else(|| ApiError::not_found(format!("storage job {job_id}")))?;
    Ok(Json(mapping::storage_job(job)))
}

pub(super) async fn list_events(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::StorageAuditEventList>> {
    let items = service
        .store()
        .storage_events(100)
        .await?
        .into_iter()
        .map(mapping::storage_event)
        .collect();
    Ok(Json(api::StorageAuditEventList { items }))
}

pub(super) async fn reset_runtime(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::RuntimeResetResult>> {
    let scheduled = if service.store().is_memory() {
        false
    } else {
        let url = format!("sqlite://{}", service.store().database_path().display());
        crate::storage::request_runtime_reset(&url).await?
    };
    Ok(Json(api::RuntimeResetResult { scheduled }))
}

pub(super) async fn clear_logs(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::ClearLogsResult>> {
    let report = service.clear_old_logs().await?;
    Ok(Json(api::ClearLogsResult {
        removed_files: report.removed_files,
        removed_bytes: report.removed_bytes,
    }))
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct ExportArchiveQuery {
    #[serde(default)]
    include_conversations: bool,
}

pub(super) async fn export_archive(
    State(service): State<ControlService>,
    Query(query): Query<ExportArchiveQuery>,
) -> ApiResult<Response> {
    let plugin_model_states = service
        .plugin_registry()
        .plugins()
        .await
        .into_iter()
        .flat_map(|plugin| {
            let plugin_id = plugin.id;
            plugin.providers.into_iter().flat_map(move |provider| {
                let plugin_id = plugin_id.clone();
                let provider_id = provider.id;
                provider.models.into_iter().map(move |model| {
                    crate::storage::PluginModelStateRecord {
                        plugin_id: plugin_id.clone(),
                        provider_id: provider_id.clone(),
                        visible_clients: Some(model.visible_clients),
                        model_id: model.model_id,
                        display_name: Some(model.display_name),
                        enabled: model.enabled,
                        image_generation: model.image_generation,
                    }
                })
            })
        })
        .collect::<Vec<_>>();
    let bytes = service
        .store()
        .export_portable_archive_with_options(&plugin_model_states, query.include_conversations)
        .await?;
    let filename = if query.include_conversations {
        "crbyok-portable-full-v2.zip"
    } else {
        "crbyok-config-v2.zip"
    };
    Ok(Response::builder()
        .header(header::CONTENT_TYPE, "application/zip")
        .header(
            header::CONTENT_DISPOSITION,
            format!("attachment; filename=\"{filename}\""),
        )
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::from(bytes))
        .expect("static portable archive response"))
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct ImportArchiveQuery {
    #[serde(default)]
    overwrite: bool,
}

pub(super) async fn import_archive(
    State(service): State<ControlService>,
    Query(query): Query<ImportArchiveQuery>,
    body: Body,
) -> ApiResult<Json<api::ArchiveImportResult>> {
    let bytes = to_bytes(body, MAX_ARCHIVE_UPLOAD_BYTES)
        .await
        .map_err(|error| ApiError::invalid(format!("archive upload failed: {error}")))?;
    let mut report = service
        .store()
        .import_portable_archive(&bytes, query.overwrite)
        .await?;
    if !report.plugin_model_states.is_empty() {
        let mut skipped_plugin_models = 0usize;
        for state in &report.plugin_model_states {
            if service
                .plugin_registry()
                .set_model_enabled(
                    &state.plugin_id,
                    &state.provider_id,
                    &control_api::PluginModelEnabledRequest {
                        model_id: state.model_id.clone(),
                        enabled: state.enabled,
                        image_generation: Some(state.image_generation),
                        display_name: state.display_name.clone(),
                        visible_clients: state.visible_clients.clone(),
                    },
                )
                .await
                .is_err()
            {
                skipped_plugin_models += 1;
            }
        }
        if skipped_plugin_models > 0 {
            report.warnings.push(format!(
                "{skipped_plugin_models} plugin model state(s) could not be applied because the corresponding plugin or model catalog is not installed yet"
            ));
        }
    }
    Ok(Json(api::ArchiveImportResult {
        models_imported: report.models_imported,
        models_skipped: report.models_skipped,
        settings_imported: report.settings_imported,
        conversations_imported: report.conversations_imported,
        attachments_imported: report.attachments_imported,
        credential_required_count: report.credential_required_count,
        warnings: report.warnings,
    }))
}

pub(super) async fn export_conversation_markdown(
    State(service): State<ControlService>,
    Path(conversation_id): Path<String>,
) -> ApiResult<Response> {
    let markdown = service
        .store()
        .export_conversation_markdown(&conversation_id)
        .await?;
    let safe_id: String = conversation_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    Ok(Response::builder()
        .header(header::CONTENT_TYPE, "text/markdown; charset=utf-8")
        .header(
            header::CONTENT_DISPOSITION,
            format!("attachment; filename=\"conversation-{safe_id}.md\""),
        )
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::from(markdown))
        .expect("static markdown export response"))
}

fn validate_conversation_ids(conversation_ids: &[String]) -> ApiResult<()> {
    if conversation_ids.len() > CONVERSATION_USAGE_LIMIT as usize {
        return Err(ApiError::invalid(format!(
            "at most {CONVERSATION_USAGE_LIMIT} conversations may be measured at once"
        )));
    }
    Ok(())
}
