//! Defines the Cursor HTTP routes intercepted by the local application proxy.
use axum::{http::Method, routing::MethodFilter};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RouteMethod {
    Get,
    Post,
}

impl RouteMethod {
    pub const fn method_filter(self) -> MethodFilter {
        match self {
            Self::Get => MethodFilter::GET,
            Self::Post => MethodFilter::POST,
        }
    }

    fn matches(self, method: &Method) -> bool {
        match self {
            Self::Get => method == Method::GET,
            Self::Post => method == Method::POST,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RouteSpec {
    pub method: RouteMethod,
    pub path: &'static str,
}

impl RouteSpec {
    const fn get(path: &'static str) -> Self {
        Self {
            method: RouteMethod::Get,
            path,
        }
    }

    const fn post(path: &'static str) -> Self {
        Self {
            method: RouteMethod::Post,
            path,
        }
    }

    fn matches(self, method: &Method, path: &str) -> bool {
        self.path == path && self.method.matches(method)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RouteClass {
    AlwaysLocal,
    Tab,
    RemotePresence,
}

pub const REMOTE_PRESENCE_PREFIX: &str = "/aiserver.v1.RemoteAgentHostPresenceService/";

pub const RUN: RouteSpec = RouteSpec::post("/agent.v1.AgentService/Run");
pub const RUN_POLL: RouteSpec = RouteSpec::post("/agent.v1.AgentService/RunPoll");
pub const RUN_SSE: RouteSpec = RouteSpec::post("/agent.v1.AgentService/RunSSE");
pub const BIDI_APPEND: RouteSpec = RouteSpec::post("/aiserver.v1.BidiService/BidiAppend");
pub const AVAILABLE_DOCS: RouteSpec = RouteSpec::post("/aiserver.v1.AiService/AvailableDocs");
pub const GET_EFFECTIVE_USER_PLUGINS: RouteSpec =
    RouteSpec::post("/aiserver.v1.DashboardService/GetEffectiveUserPlugins");
pub const GET_USER_PRIVACY_MODE: RouteSpec =
    RouteSpec::post("/aiserver.v1.DashboardService/GetUserPrivacyMode");
pub const UPDATE_CONVERSATION_METADATA: RouteSpec =
    RouteSpec::post("/agent.v1.AgentService/UpdateConversationMetadata");
pub const AI_SERVICE_GET_SERVER_CONFIG: RouteSpec =
    RouteSpec::post("/aiserver.v1.AiService/GetServerConfig");
pub const SERVER_CONFIG_SERVICE_GET_SERVER_CONFIG: RouteSpec =
    RouteSpec::post("/aiserver.v1.ServerConfigService/GetServerConfig");
pub const AVAILABLE_MODELS: RouteSpec = RouteSpec::post("/aiserver.v1.AiService/AvailableModels");
pub const AGENT_GET_USABLE_MODELS: RouteSpec =
    RouteSpec::post("/agent.v1.AgentService/GetUsableModels");
pub const AI_GET_USABLE_MODELS: RouteSpec =
    RouteSpec::post("/aiserver.v1.AiService/GetUsableModels");
pub const WRITE_GIT_COMMIT_MESSAGE: RouteSpec =
    RouteSpec::post("/aiserver.v1.AiService/WriteGitCommitMessage");
pub const STREAM_BUGBOT_AGENTIC_SSE: RouteSpec =
    RouteSpec::post("/aiserver.v1.AiService/StreamBugBotAgenticSSE");
pub const STREAM_BUGBOT_AGENTIC: RouteSpec =
    RouteSpec::post("/aiserver.v1.AiService/StreamBugBotAgentic");
pub const CLASSIFY_AGENT_AUTO_REVIEW: RouteSpec =
    RouteSpec::post("/aiserver.v1.AiService/ClassifyAgentAutoReview");
pub const IS_CONNECTED: RouteSpec = RouteSpec::post("/aiserver.v1.NetworkService/IsConnected");
pub const AGENT_GET_DEFAULT_MODEL_FOR_CLI: RouteSpec =
    RouteSpec::post("/agent.v1.AgentService/GetDefaultModelForCli");
pub const AI_GET_DEFAULT_MODEL_FOR_CLI: RouteSpec =
    RouteSpec::post("/aiserver.v1.AiService/GetDefaultModelForCli");
pub const GET_DEFAULT_MODEL: RouteSpec = RouteSpec::post("/aiserver.v1.AiService/GetDefaultModel");
pub const GET_DEFAULT_MODEL_NUDGE_DATA: RouteSpec =
    RouteSpec::post("/aiserver.v1.AiService/GetDefaultModelNudgeData");
pub const GET_EMAIL: RouteSpec = RouteSpec::post("/aiserver.v1.AuthService/GetEmail");
pub const GET_USER_META: RouteSpec = RouteSpec::post("/aiserver.v1.AuthService/GetUserMeta");
pub const GET_ME: RouteSpec = RouteSpec::post("/aiserver.v1.DashboardService/GetMe");
pub const GET_TEAMS: RouteSpec = RouteSpec::post("/aiserver.v1.DashboardService/GetTeams");
pub const GET_USER_PROFILE: RouteSpec =
    RouteSpec::post("/aiserver.v1.DashboardService/GetUserProfile");
pub const GET_CURRENT_PERIOD_USAGE: RouteSpec =
    RouteSpec::post("/aiserver.v1.DashboardService/GetCurrentPeriodUsage");
pub const GET_USAGE_LIMIT_STATUS_AND_ACTIVE_GRANTS: RouteSpec =
    RouteSpec::post("/aiserver.v1.DashboardService/GetUsageLimitStatusAndActiveGrants");
pub const KNOWLEDGE_BASE_ADD: RouteSpec =
    RouteSpec::post("/aiserver.v1.AiService/KnowledgeBaseAdd");
pub const KNOWLEDGE_BASE_LIST: RouteSpec =
    RouteSpec::post("/aiserver.v1.AiService/KnowledgeBaseList");
pub const KNOWLEDGE_BASE_UPDATE: RouteSpec =
    RouteSpec::post("/aiserver.v1.AiService/KnowledgeBaseUpdate");
pub const KNOWLEDGE_BASE_REMOVE: RouteSpec =
    RouteSpec::post("/aiserver.v1.AiService/KnowledgeBaseRemove");
pub const BOOTSTRAP_STATSIG: RouteSpec =
    RouteSpec::post("/aiserver.v1.AnalyticsService/BootstrapStatsig");
pub const FULL_STRIPE_PROFILE: RouteSpec = RouteSpec::get("/auth/full_stripe_profile");
pub const STRIPE_PROFILE: RouteSpec = RouteSpec::get("/auth/stripe_profile");

pub const ALWAYS_LOCAL_ROUTES: [RouteSpec; 35] = [
    RUN_SSE,
    RUN_POLL,
    BIDI_APPEND,
    AVAILABLE_DOCS,
    GET_EFFECTIVE_USER_PLUGINS,
    GET_USER_PRIVACY_MODE,
    UPDATE_CONVERSATION_METADATA,
    AI_SERVICE_GET_SERVER_CONFIG,
    SERVER_CONFIG_SERVICE_GET_SERVER_CONFIG,
    AVAILABLE_MODELS,
    AGENT_GET_USABLE_MODELS,
    AI_GET_USABLE_MODELS,
    WRITE_GIT_COMMIT_MESSAGE,
    STREAM_BUGBOT_AGENTIC_SSE,
    STREAM_BUGBOT_AGENTIC,
    CLASSIFY_AGENT_AUTO_REVIEW,
    IS_CONNECTED,
    AGENT_GET_DEFAULT_MODEL_FOR_CLI,
    AI_GET_DEFAULT_MODEL_FOR_CLI,
    GET_DEFAULT_MODEL,
    GET_DEFAULT_MODEL_NUDGE_DATA,
    GET_EMAIL,
    GET_USER_META,
    GET_ME,
    GET_TEAMS,
    GET_USER_PROFILE,
    GET_CURRENT_PERIOD_USAGE,
    GET_USAGE_LIMIT_STATUS_AND_ACTIVE_GRANTS,
    KNOWLEDGE_BASE_ADD,
    KNOWLEDGE_BASE_LIST,
    KNOWLEDGE_BASE_UPDATE,
    KNOWLEDGE_BASE_REMOVE,
    BOOTSTRAP_STATSIG,
    FULL_STRIPE_PROFILE,
    STRIPE_PROFILE,
];

pub const TAB_ROUTES: [RouteSpec; 16] = [
    RouteSpec::post("/aiserver.v1.AiService/StreamCpp"),
    RouteSpec::post("/aiserver.v1.AiService/StreamNextCursorPrediction"),
    RouteSpec::post("/aiserver.v1.AiService/GetCppEditClassification"),
    RouteSpec::post("/aiserver.v1.AiService/RefreshTabContext"),
    RouteSpec::post("/aiserver.v1.AiService/CppConfig"),
    RouteSpec::post("/aiserver.v1.AiService/CppEditHistoryStatus"),
    RouteSpec::post("/aiserver.v1.AiService/CppAppend"),
    RouteSpec::post("/aiserver.v1.AiService/CppEditHistoryAppend"),
    RouteSpec::post("/aiserver.v1.AiService/ReportAiCodeChangeMetrics"),
    RouteSpec::post("/aiserver.v1.AiService/WriteGitBranchName"),
    RouteSpec::post("/aiserver.v1.CppService/AvailableModels"),
    RouteSpec::post("/aiserver.v1.CppService/RecordCppFate"),
    RouteSpec::post("/aiserver.v1.FileSyncService/FSSyncFile"),
    RouteSpec::post("/aiserver.v1.FileSyncService/FSIsEnabledForUser"),
    RouteSpec::post("/aiserver.v1.FileSyncService/FSConfig"),
    RouteSpec::post("/aiserver.v1.FileSyncService/FSUploadFile"),
];

pub fn classify(method: &Method, path: &str) -> Option<RouteClass> {
    if ALWAYS_LOCAL_ROUTES
        .iter()
        .any(|route| route.matches(method, path))
    {
        Some(RouteClass::AlwaysLocal)
    } else if TAB_ROUTES.iter().any(|route| route.matches(method, path)) {
        Some(RouteClass::Tab)
    } else if method == Method::POST && path.starts_with(REMOTE_PRESENCE_PREFIX) {
        Some(RouteClass::RemotePresence)
    } else {
        None
    }
}

pub fn should_route_locally(
    method: &Method,
    path: &str,
    route_tab_locally: bool,
    route_remote_locally: bool,
) -> bool {
    match classify(method, path) {
        Some(RouteClass::AlwaysLocal) => true,
        Some(RouteClass::Tab) => route_tab_locally,
        Some(RouteClass::RemotePresence) => route_remote_locally,
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_presence_routes_only_when_enabled() {
        let path = "/aiserver.v1.RemoteAgentHostPresenceService/ConnectTarget";
        assert_eq!(
            classify(&Method::POST, path),
            Some(RouteClass::RemotePresence)
        );
        assert_eq!(classify(&Method::GET, path), None);
        assert!(!should_route_locally(&Method::POST, path, false, false));
        assert!(should_route_locally(&Method::POST, path, false, true));
    }
}
