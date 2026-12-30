//! HTTP Connect unary handler for `POST /aiserver.v1.AiService/ClassifyAgentAutoReview`.
use std::time::{Duration, Instant};

use axum::{
    body::Body,
    extract::{Extension, State},
    http::{header, HeaderValue, Request, Response, StatusCode},
};
use prost::Message;

use crate::{
    api::cursor::{
        body,
        proxy::{self, CursorProxy},
    },
    cursor::{
        protocol::{
            connect,
            proto::{agent::v1 as agent, aiserver::v1 as ai},
        },
        services::auto_review::{
            classify_with_local_model, fail_closed_block_result, has_explicit_decision,
            manual_block_result, replay_cache_key, AutoReviewFailureKind, AutoReviewReplayCache,
            ClassifierFailure,
        },
        transport::TransportRegistry,
    },
    storage::AutoReviewMode,
    Result,
};

pub async fn classify_agent_auto_review(
    State(registry): State<TransportRegistry>,
    Extension(proxy): Extension<CursorProxy>,
    Extension(replay_cache): Extension<AutoReviewReplayCache>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    let started = Instant::now();
    let settings = registry.store().review_settings().await?;
    let timeout = Duration::from_secs(u64::from(settings.auto_review_timeout_secs));
    let deadline = started + timeout;

    let (parts, body_stream) = request.into_parts();
    let raw_body = body::read(body_stream, body::UNARY_LIMIT).await?;
    let decoded: ai::ClassifyAgentAutoReviewRequest = connect::decode_unary(&raw_body)?;
    let cache_key = replay_cache_key(&decoded);

    if let Some(key) = cache_key.as_deref() {
        if let Some(cached) = replay_cache.get(key) {
            tracing::debug!(mode = ?settings.auto_review_mode, "Auto-Review reused cached decision");
            return Ok(proto_response(cached, started.elapsed()));
        }
    }

    match settings.auto_review_mode {
        AutoReviewMode::Manual => {
            let decision = manual_block_result();
            if let Some(key) = cache_key {
                replay_cache.put(key, decision.clone());
            }
            Ok(proto_response(decision, started.elapsed()))
        }
        AutoReviewMode::Official => {
            let forwarded = Request::from_parts(parts, Body::from(raw_body));
            let upstream =
                tokio::time::timeout(timeout, proxy::forward_buffered(&proxy, forwarded)).await;
            let failure = match upstream {
                Ok(Ok(response)) if response.status.is_success() => {
                    if let Ok(parsed) =
                        connect::decode_unary::<ai::ClassifyAgentAutoReviewResponse>(&response.body)
                    {
                        if has_explicit_decision(&parsed) {
                            return Ok(response.into_response());
                        }
                        if !settings.auto_review_fallback_enabled {
                            return Ok(response.into_response());
                        }
                        ClassifierFailure {
                            kind: AutoReviewFailureKind::InvalidResponse,
                            detail: "official classifier returned no explicit decision".into(),
                        }
                    } else {
                        return Ok(response.into_response());
                    }
                }
                Ok(Ok(response)) => {
                    if !settings.auto_review_fallback_enabled {
                        return Ok(response.into_response());
                    }
                    let kind = if response.status == StatusCode::UNAUTHORIZED
                        || response.status == StatusCode::FORBIDDEN
                    {
                        AutoReviewFailureKind::Auth
                    } else {
                        AutoReviewFailureKind::UpstreamStatus
                    };
                    ClassifierFailure {
                        kind,
                        detail: format!("official classifier HTTP {}", response.status),
                    }
                }
                Ok(Err(error)) => {
                    if !settings.auto_review_fallback_enabled {
                        return Err(error);
                    }
                    ClassifierFailure {
                        kind: AutoReviewFailureKind::Network,
                        detail: error.to_string(),
                    }
                }
                Err(_) => ClassifierFailure {
                    kind: AutoReviewFailureKind::Timeout,
                    detail: format!("official classifier timed out after {}s", timeout.as_secs()),
                },
            };

            let fallback_model = settings.auto_review_fallback_model_id.trim();
            if settings.auto_review_fallback_enabled && !fallback_model.is_empty() {
                let provider = registry.conversations().dependencies().provider.clone();
                let fallback_deadline = Instant::now() + timeout;
                match classify_with_local_model(
                    provider,
                    fallback_model,
                    &decoded,
                    &settings,
                    fallback_deadline,
                )
                .await
                {
                    Ok(decision) => {
                        if let Some(key) = cache_key {
                            replay_cache.put(key, decision.clone());
                        }
                        tracing::info!(
                            fallback_model,
                            failure_kind = failure.kind.as_str(),
                            elapsed_ms = started.elapsed().as_millis() as u64,
                            "Auto-Review fell back to local model after official failure"
                        );
                        return Ok(proto_response(decision, started.elapsed()));
                    }
                    Err(fallback_failure) => {
                        tracing::warn!(
                            failure_kind = fallback_failure.kind.as_str(),
                            detail = %fallback_failure.detail,
                            "Auto-Review fallback model also failed; failing closed to manual review"
                        );
                        return Ok(proto_response(
                            fail_closed_block_result(
                                "fallback",
                                &fallback_failure,
                                started.elapsed().as_millis() as u64,
                            ),
                            started.elapsed(),
                        ));
                    }
                }
            }

            Ok(proto_response(
                fail_closed_block_result(
                    "official",
                    &failure,
                    started.elapsed().as_millis() as u64,
                ),
                started.elapsed(),
            ))
        }
        AutoReviewMode::Byok => {
            let model_id = settings.auto_review_model_id.trim();
            if model_id.is_empty() {
                return Ok(proto_response(
                    fail_closed_block_result(
                        "byok",
                        &ClassifierFailure {
                            kind: AutoReviewFailureKind::Config,
                            detail: "未配置 Auto-Review 主分类模型".into(),
                        },
                        started.elapsed().as_millis() as u64,
                    ),
                    started.elapsed(),
                ));
            }
            let provider = registry.conversations().dependencies().provider.clone();
            match classify_with_local_model(
                provider.clone(),
                model_id,
                &decoded,
                &settings,
                deadline,
            )
            .await
            {
                Ok(decision) => {
                    if let Some(key) = cache_key {
                        replay_cache.put(key, decision.clone());
                    }
                    tracing::info!(
                        model_id,
                        decision = decision.decision,
                        elapsed_ms = started.elapsed().as_millis() as u64,
                        "Auto-Review classified locally"
                    );
                    Ok(proto_response(decision, started.elapsed()))
                }
                Err(primary_failure) => {
                    let fallback_model = settings.auto_review_fallback_model_id.trim();
                    if settings.auto_review_fallback_enabled
                        && !fallback_model.is_empty()
                        && fallback_model != model_id
                    {
                        let fallback_deadline = Instant::now() + timeout;
                        if let Ok(decision) = classify_with_local_model(
                            provider,
                            fallback_model,
                            &decoded,
                            &settings,
                            fallback_deadline,
                        )
                        .await
                        {
                            if let Some(key) = cache_key {
                                replay_cache.put(key, decision.clone());
                            }
                            return Ok(proto_response(decision, started.elapsed()));
                        }
                    }
                    tracing::warn!(
                        model_id,
                        failure_kind = primary_failure.kind.as_str(),
                        detail = %primary_failure.detail,
                        elapsed_ms = started.elapsed().as_millis() as u64,
                        "Auto-Review local classification failed; failing closed to manual review"
                    );
                    Ok(proto_response(
                        fail_closed_block_result(
                            "byok",
                            &primary_failure,
                            started.elapsed().as_millis() as u64,
                        ),
                        started.elapsed(),
                    ))
                }
            }
        }
    }
}

fn proto_response(success: agent::SmartModeClassifierSuccess, elapsed: Duration) -> Response<Body> {
    let payload = ai::ClassifyAgentAutoReviewResponse {
        result: Some(agent::SmartModeClassifierResult {
            result: Some(agent::smart_mode_classifier_result::Result::Success(
                success,
            )),
        }),
        server_duration_ms: Some(elapsed.as_millis().min(u32::MAX as u128) as u32),
    }
    .encode_to_vec();
    let mut response = Response::new(Body::from(payload));
    *response.status_mut() = StatusCode::OK;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/proto"),
    );
    response
}
