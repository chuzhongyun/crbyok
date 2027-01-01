//! Manages plugin OAuth device-code and authorization-code sign-in sessions.
use std::{collections::HashMap, sync::Arc, time::Duration};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

use super::{
    catalog::PluginEntry,
    descriptor::{ResourceDefinition, OAUTH2_ADD_METHOD, OAUTH2_AUTHORIZATION_CODE_ADD_METHOD},
    oauth_callback::{self, CallbackHandle, CallbackOutcome, CallbackRequest},
    state::{now_ms, ResourceDraft},
    worker::PluginWorker,
};
use crate::{Error, Result};

const OAUTH_SLOW_DOWN_STEP_MS: i64 = 5_000;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OAuthBeginResponse {
    pub session_id: String,
    pub user_code: Option<String>,
    pub verification_url: String,
    pub verification_url_complete: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_mode: Option<String>,
    pub expires_at_ms: i64,
    pub poll_interval_ms: i64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase", tag = "status")]
pub enum OAuthPollResponse {
    #[serde(rename_all = "camelCase")]
    Pending { poll_interval_ms: i64 },
    #[serde(rename_all = "camelCase")]
    Completed {
        added: usize,
        updated: usize,
        model_sync_error: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    Denied { message: Option<String> },
    #[serde(rename_all = "camelCase")]
    Failed { message: String },
}

pub(crate) enum OAuthPollWork {
    DeviceCode {
        plugin_id: String,
        resource_type: String,
        method_id: String,
        session: serde_json::Value,
        poll_interval_ms: i64,
        is_code_mode: bool,
    },
    AuthorizationCode {
        plugin_id: String,
        resource_type: String,
        method_id: String,
        session: serde_json::Value,
        redirect_uri: String,
        code_verifier: String,
        callback_request: CallbackRequest,
    },
}

struct OAuthSession {
    plugin_id: String,
    resource_type: String,
    method_id: String,
    session: serde_json::Value,
    expires_at_ms: i64,
    poll_interval_ms: i64,
    next_poll_at_ms: i64,
    input_mode: Option<String>,
    flow: OAuthFlow,
}

enum OAuthFlow {
    DeviceCode,
    AuthorizationCode {
        redirect_uri: String,
        code_verifier: String,
        callback: CallbackHandle,
    },
}

#[derive(Clone)]
pub(crate) struct OAuthSessionStore {
    sessions: Arc<Mutex<HashMap<String, OAuthSession>>>,
}

impl OAuthSessionStore {
    pub(crate) fn new() -> Self {
        Self {
            sessions: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub(crate) async fn begin(
        &self,
        entry: &PluginEntry,
        plugin_name: String,
        resource: &ResourceDefinition,
        method_id: &str,
        values: serde_json::Value,
        worker: Arc<PluginWorker>,
    ) -> Result<OAuthBeginResponse> {
        let plugin_id = &entry.manifest.id;
        let resource_type = &resource.resource_type;
        let method = resource
            .add
            .iter()
            .find(|method| method.id == method_id)
            .ok_or_else(|| {
                Error::Config(format!(
                    "plugin '{plugin_id}' does not define OAuth method '{method_id}'"
                ))
            })?;
        // 同一添加入口只有一个活跃生命周期。重新开始时先丢弃旧会话，
        // Drop 授权码会话中的 CallbackHandle 会立即释放 loopback listener。
        self.sessions.lock().await.retain(|_, session| {
            session.plugin_id != *plugin_id
                || session.resource_type != *resource_type
                || session.method_id != method_id
        });
        let session_id = uuid::Uuid::new_v4().to_string();

        let (
            session,
            verification_url,
            verification_url_complete,
            expires_at_ms,
            poll_interval_ms,
            flow,
            user_code,
            instructions,
            input_mode,
        ) = match method.method_type.as_str() {
            OAUTH2_ADD_METHOD => {
                let value = worker
                    .invoke(
                        "oauth.begin",
                        serde_json::json!({
                            "resourceType": resource_type,
                            "methodId": method.id,
                            "values": values,
                        }),
                        CancellationToken::new(),
                    )
                    .await?;
                let begin: OAuth2Begin = serde_json::from_value(value)?;
                (
                    begin.session,
                    begin.verification_url,
                    begin.verification_url_complete,
                    begin.expires_at_ms,
                    begin.poll_interval_ms.max(1_000),
                    OAuthFlow::DeviceCode,
                    begin.user_code.filter(|code| !code.trim().is_empty()),
                    begin.instructions,
                    begin.input_mode,
                )
            }
            OAUTH2_AUTHORIZATION_CODE_ADD_METHOD => {
                let state = oauth_random_secret();
                let code_verifier = oauth_random_secret();
                let code_challenge =
                    URL_SAFE_NO_PAD.encode(Sha256::digest(code_verifier.as_bytes()));
                let callback = method.callback.as_ref();
                let callback = oauth_callback::bind(
                    callback.and_then(|value| value.port),
                    callback
                        .and_then(|value| value.path.as_deref())
                        .unwrap_or("/oauth-callback"),
                    state.clone(),
                    plugin_name,
                    entry.icon.clone(),
                    serde_json::to_value(&resource.display_name)?,
                )
                .await?;
                let redirect_uri = callback.redirect_uri.clone();
                let value = worker
                    .invoke(
                        "oauth.begin",
                        serde_json::json!({
                            "resourceType": resource_type,
                            "methodId": method.id,
                            "authorization": {
                                "redirectUri": redirect_uri,
                                "state": state,
                                "codeChallenge": code_challenge,
                                "hostId": values["hostId"],
                                "resource": values["resource"],
                            },
                        }),
                        CancellationToken::new(),
                    )
                    .await?;
                let begin: OAuth2AuthorizationCodeBegin = serde_json::from_value(value)?;
                let poll_interval_ms = begin.poll_interval_ms.unwrap_or(1_000).max(1_000);
                (
                    begin.session,
                    begin.authorization_url,
                    None,
                    begin.expires_at_ms,
                    poll_interval_ms,
                    OAuthFlow::AuthorizationCode {
                        redirect_uri,
                        code_verifier,
                        callback,
                    },
                    None,
                    None,
                    None,
                )
            }
            method_type => {
                return Err(Error::Config(format!(
                    "plugin '{plugin_id}' OAuth method '{method_id}' uses unsupported type '{method_type}'"
                )));
            }
        };

        if expires_at_ms <= now_ms() {
            return Err(Error::Protocol(format!(
                "plugin '{plugin_id}' OAuth method '{method_id}' returned an expired session"
            )));
        }
        self.sessions.lock().await.insert(
            session_id.clone(),
            OAuthSession {
                plugin_id: plugin_id.to_owned(),
                resource_type: resource_type.to_owned(),
                method_id: method_id.to_owned(),
                session,
                expires_at_ms,
                poll_interval_ms,
                next_poll_at_ms: now_ms() + poll_interval_ms,
                input_mode: input_mode.clone(),
                flow,
            },
        );
        let cleanup = Arc::clone(&self.sessions);
        let cleanup_session_id = session_id.clone();
        let cleanup_delay_ms = expires_at_ms.saturating_sub(now_ms()) as u64;
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(cleanup_delay_ms)).await;
            cleanup.lock().await.remove(&cleanup_session_id);
        });
        Ok(OAuthBeginResponse {
            session_id,
            user_code,
            verification_url,
            verification_url_complete,
            instructions,
            input_mode,
            expires_at_ms,
            poll_interval_ms,
        })
    }

    /// 校验会话并取出一次待执行的轮询动作，或直接返回早退状态。
    pub(crate) async fn take_poll_work(
        &self,
        session_id: &str,
        has_code: bool,
    ) -> std::result::Result<OAuthPollWork, OAuthPollResponse> {
        let now = now_ms();
        let mut sessions = self.sessions.lock().await;
        let Some(state) = sessions.get_mut(session_id) else {
            return Err(OAuthPollResponse::Failed {
                message: "authorization session no longer exists".into(),
            });
        };
        if now >= state.expires_at_ms {
            sessions.remove(session_id);
            return Err(OAuthPollResponse::Failed {
                message: "authorization expired".into(),
            });
        }
        if !has_code && now < state.next_poll_at_ms {
            return Err(OAuthPollResponse::Pending {
                poll_interval_ms: state.poll_interval_ms,
            });
        }
        state.next_poll_at_ms = now + state.poll_interval_ms;
        let is_code_mode = state.input_mode.as_deref() == Some("code");
        let common = (
            state.plugin_id.clone(),
            state.resource_type.clone(),
            state.method_id.clone(),
            state.session.clone(),
        );
        match &mut state.flow {
            OAuthFlow::DeviceCode => Ok(OAuthPollWork::DeviceCode {
                plugin_id: common.0,
                resource_type: common.1,
                method_id: common.2,
                session: common.3,
                poll_interval_ms: state.poll_interval_ms,
                is_code_mode,
            }),
            OAuthFlow::AuthorizationCode {
                redirect_uri,
                code_verifier,
                callback,
            } => match callback.receiver.try_recv() {
                Ok(callback_request) => Ok(OAuthPollWork::AuthorizationCode {
                    plugin_id: common.0,
                    resource_type: common.1,
                    method_id: common.2,
                    session: common.3,
                    redirect_uri: redirect_uri.clone(),
                    code_verifier: code_verifier.clone(),
                    callback_request,
                }),
                Err(tokio::sync::oneshot::error::TryRecvError::Empty) => {
                    Err(OAuthPollResponse::Pending {
                        poll_interval_ms: state.poll_interval_ms,
                    })
                }
                Err(tokio::sync::oneshot::error::TryRecvError::Closed) => {
                    sessions.remove(session_id);
                    Err(OAuthPollResponse::Failed {
                        message: "authorization callback stopped before completion".into(),
                    })
                }
            },
        }
    }

    pub(crate) async fn remove(&self, session_id: &str) {
        self.sessions.lock().await.remove(session_id);
    }

    pub(crate) async fn update(
        &self,
        session_id: &str,
        session: Option<serde_json::Value>,
        poll_interval_ms: Option<i64>,
    ) {
        let mut sessions = self.sessions.lock().await;
        if let Some(state) = sessions.get_mut(session_id) {
            if let Some(session) = session {
                state.session = session;
            }
            if let Some(interval) = poll_interval_ms {
                state.poll_interval_ms = interval;
            }
        }
    }
}

pub(crate) fn slow_down_interval(current_ms: i64) -> i64 {
    current_ms + OAUTH_SLOW_DOWN_STEP_MS
}

pub(crate) fn send_callback_outcome(
    response: tokio::sync::oneshot::Sender<CallbackOutcome>,
    success: bool,
    message: Option<String>,
) {
    let _ = response.send(CallbackOutcome { success, message });
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OAuth2Begin {
    session: serde_json::Value,
    #[serde(default)]
    user_code: Option<String>,
    #[serde(default)]
    verification_url: String,
    #[serde(default)]
    verification_url_complete: Option<String>,
    #[serde(default)]
    instructions: Option<String>,
    #[serde(default)]
    input_mode: Option<String>,
    expires_at_ms: i64,
    poll_interval_ms: i64,
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OAuth2AuthorizationCodeBegin {
    session: serde_json::Value,
    authorization_url: String,
    expires_at_ms: i64,
    #[serde(default)]
    poll_interval_ms: Option<i64>,
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "kebab-case", tag = "status")]
pub(crate) enum OAuth2Poll {
    #[serde(rename_all = "camelCase")]
    Pending {
        #[serde(default)]
        session: Option<serde_json::Value>,
    },
    #[serde(rename_all = "camelCase")]
    SlowDown {
        #[serde(default)]
        session: Option<serde_json::Value>,
    },
    #[serde(rename_all = "camelCase")]
    Completed { resources: Vec<ResourceDraft> },
    #[serde(rename_all = "camelCase")]
    Denied {
        #[serde(default)]
        message: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    Failed { message: String },
}

fn oauth_random_secret() -> String {
    let first = uuid::Uuid::new_v4();
    let second = uuid::Uuid::new_v4();
    let mut bytes = [0_u8; 32];
    bytes[..16].copy_from_slice(first.as_bytes());
    bytes[16..].copy_from_slice(second.as_bytes());
    URL_SAFE_NO_PAD.encode(bytes)
}
