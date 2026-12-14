//! Localizes high-frequency upstream/network errors at the Cursor UI exit.
//!
//! Strictly presentation-only: never modifies internal `run/` errors, retry
//! classification, auto-compaction heuristics, `llm_calls` rows, or logs.

use crate::{
    storage::{CursorErrorSettings, InterfaceLocale},
    Error,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct LocalizedCursorError {
    pub(super) title: String,
    pub(super) detail: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ErrorKind {
    UpstreamStreamInterrupted,
    ContextLengthExceeded,
    AuthenticationFailed,
    InsufficientQuota,
    RateLimited,
    AccessDenied,
    ModelOrEndpointNotFound,
    UpstreamServiceUnavailable,
    LocalNetworkError,
}

pub(super) fn localize_provider_error(
    error: &Error,
    settings: CursorErrorSettings,
) -> LocalizedCursorError {
    let raw = error.to_string();
    let passthrough = || LocalizedCursorError {
        title: "Provider Error".into(),
        detail: raw.clone(),
    };

    if !settings.localize_enabled || settings.interface_locale == InterfaceLocale::EnUs {
        return passthrough();
    }

    let Some(kind) = classify_error(error, &raw) else {
        return passthrough();
    };

    let (title, explanation, raw_prefix) = match settings.interface_locale {
        InterfaceLocale::ZhCn => {
            let (title, explanation) = zh_cn_copy(kind);
            (title, explanation, "原始错误：")
        }
        InterfaceLocale::PtBr => {
            let (title, explanation) = pt_br_copy(kind);
            (title, explanation, "Erro original: ")
        }
        InterfaceLocale::EnUs => return passthrough(),
    };

    LocalizedCursorError {
        title: title.into(),
        detail: format!("{explanation}\n\n{raw_prefix}{raw}"),
    }
}

fn classify_error(error: &Error, raw: &str) -> Option<ErrorKind> {
    if let Error::Http(source) = error {
        if source.is_body() {
            return Some(ErrorKind::UpstreamStreamInterrupted);
        }
        if source.is_timeout() || source.is_connect() {
            return Some(ErrorKind::LocalNetworkError);
        }
    }

    let lower = raw.to_ascii_lowercase();

    if is_upstream_stream_interrupted(&lower) {
        return Some(ErrorKind::UpstreamStreamInterrupted);
    }
    if is_context_length_exceeded(&lower) {
        return Some(ErrorKind::ContextLengthExceeded);
    }
    if is_authentication_failed(&lower) {
        return Some(ErrorKind::AuthenticationFailed);
    }
    if is_insufficient_quota(&lower) {
        return Some(ErrorKind::InsufficientQuota);
    }
    if is_rate_limited(&lower) {
        return Some(ErrorKind::RateLimited);
    }
    if is_access_denied(&lower) {
        return Some(ErrorKind::AccessDenied);
    }
    if is_model_or_endpoint_not_found(&lower) {
        return Some(ErrorKind::ModelOrEndpointNotFound);
    }
    if is_upstream_service_unavailable(&lower) {
        return Some(ErrorKind::UpstreamServiceUnavailable);
    }
    if matches!(error, Error::Http(_)) || is_local_network_error(&lower) {
        return Some(ErrorKind::LocalNetworkError);
    }

    None
}

fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| haystack.contains(needle))
}

fn is_upstream_stream_interrupted(lower: &str) -> bool {
    contains_any(
        lower,
        &[
            "upstream http/2 stream failed",
            "http/2 stream",
            "http2 error",
            "h2 protocol error",
            "stream error received",
            "rst_stream",
            "goaway",
            "provider stream transport failed",
            "provider stream idle timeout",
            "stream ended without",
            "stream ended with an incomplete",
            "unexpected eof",
            "unexpected end of file",
            "early eof",
            "error decoding response body",
            "connection closed before message completed",
            "incomplete message",
        ],
    )
}

fn is_context_length_exceeded(lower: &str) -> bool {
    has_http_status(lower, "413")
        || contains_any(
            lower,
            &[
                "context_length_exceeded",
                "context length exceeded",
                "maximum context length",
                "too many tokens",
                "prompt is too long",
                "input is too long",
                "exceeds the maximum number of tokens",
                "exceeds the context window",
                "token limit exceeded",
                "max_tokens_exceeded",
                "content_too_large",
                "payload too large",
                "request entity too large",
                "input token count exceeds",
            ],
        )
}

fn is_authentication_failed(lower: &str) -> bool {
    has_http_status(lower, "401")
        || contains_any(
            lower,
            &[
                "invalid_api_key",
                "invalid api key",
                "incorrect api key",
                "authentication_error",
                "authentication failed",
                "unauthorized",
                "invalid x-api-key",
                "api key not valid",
                "api_key_invalid",
                "unauthenticated",
            ],
        )
}

fn is_insufficient_quota(lower: &str) -> bool {
    has_http_status(lower, "402")
        || contains_any(
            lower,
            &[
                "insufficient_quota",
                "insufficient quota",
                "insufficient_balance",
                "insufficient balance",
                "exceeded your current quota",
                "quota exceeded",
                "credit balance is too low",
                "out of credits",
                "payment required",
                "余额不足",
            ],
        )
}

fn is_rate_limited(lower: &str) -> bool {
    has_http_status(lower, "429")
        || contains_any(
            lower,
            &[
                "rate_limit_exceeded",
                "rate_limit_error",
                "rate_limit",
                "rate limit",
                "too many requests",
                "resource_exhausted",
                "requests per min",
                "tokens per min",
            ],
        )
}

fn is_access_denied(lower: &str) -> bool {
    has_http_status(lower, "403")
        || contains_any(
            lower,
            &[
                "permission_error",
                "permission_denied",
                "access denied",
                "forbidden",
                "unsupported_country_region_territory",
                "region not supported",
                "account suspended",
                "account disabled",
            ],
        )
}

fn is_model_or_endpoint_not_found(lower: &str) -> bool {
    has_http_status(lower, "404")
        || contains_any(
            lower,
            &[
                "model_not_found",
                "model not found",
                "not_found_error",
                "no such model",
                "unknown model:",
                "404 not found",
            ],
        )
        || (lower.contains("model") && lower.contains("does not exist"))
}

fn is_upstream_service_unavailable(lower: &str) -> bool {
    has_http_status(lower, "500")
        || has_http_status(lower, "502")
        || has_http_status(lower, "503")
        || has_http_status(lower, "504")
        || has_http_status(lower, "529")
        || contains_any(
            lower,
            &[
                "overloaded_error",
                "service unavailable",
                "bad gateway",
                "gateway timeout",
                "internal server error",
                "the server had an error",
                "temporarily unavailable",
                "overloaded",
            ],
        )
}

fn is_local_network_error(lower: &str) -> bool {
    contains_any(
        lower,
        &[
            "provider request timed out",
            "operation timed out",
            "connection timed out",
            "connect timeout",
            "timed out",
            "dns error",
            "failed to lookup address",
            "no such host",
            "name or service not known",
            "nodename nor servname",
            "connection refused",
            "tcp connect error",
            "error trying to connect",
            "network is unreachable",
            "host is unreachable",
            "econnrefused",
            "enotfound",
            "etimedout",
            "proxy error",
            "socks",
            "tls handshake",
            "ssl error",
            "invalid peer certificate",
            "unknown issuer",
            "certificate verify failed",
            "error sending request for url",
        ],
    )
}

/// Detects an HTTP status code token (e.g. `OpenAI Responses 401 Unauthorized:`,
/// `HTTP 429`, `status=503`, `(404)`) while rejecting ordinary numbers such as
/// `max_tokens: 500` or hex/ID fragments.
fn has_http_status(lower: &str, code: &str) -> bool {
    let bytes = lower.as_bytes();
    let mut offset = 0;
    while let Some(pos) = lower[offset..].find(code) {
        let start = offset + pos;
        let end = start + code.len();
        let left_ok = start == 0 || !bytes[start - 1].is_ascii_alphanumeric();
        let right_ok = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
        if left_ok && right_ok {
            let before = lower[..start].trim_end();
            let after = lower[end..].trim_start();
            let prefix_matches = [
                "http",
                "status",
                "status:",
                "status=",
                "code",
                "code:",
                "code=",
                "error",
                "responses",
                "chat",
                "anthropic",
                "gemini",
                "plugin",
                "(",
            ]
            .iter()
            .any(|marker| before.ends_with(marker));
            let suffix_matches = after.starts_with(':')
                || after.starts_with(')')
                || after.starts_with("unauthorized")
                || after.starts_with("payment")
                || after.starts_with("forbidden")
                || after.starts_with("not found")
                || after.starts_with("payload")
                || after.starts_with("too many")
                || after.starts_with("internal")
                || after.starts_with("bad gateway")
                || after.starts_with("service unavailable")
                || after.starts_with("gateway timeout");
            if prefix_matches || suffix_matches {
                return true;
            }
        }
        offset = end;
    }
    false
}

fn zh_cn_copy(kind: ErrorKind) -> (&'static str, &'static str) {
    match kind {
        ErrorKind::UpstreamStreamInterrupted => (
            "上游流传输中断",
            "上游模型服务或中转站在流式响应过程中断开了连接。这通常是上游服务波动或中转站网关异常导致的，与本机 Cursor 配置（如 HTTP/2 开关）或 CR BYOK 无关。请稍后重试，或切换其他模型 / 供应商。",
        ),
        ErrorKind::ContextLengthExceeded => (
            "上下文长度超限",
            "当前请求的内容超过了该模型允许的最大上下文长度。建议新建对话、精简上下文，或切换到更大上下文窗口的模型后重试。",
        ),
        ErrorKind::AuthenticationFailed => (
            "鉴权失败（401）",
            "上游服务拒绝了当前的 API Key 或账号凭据。请检查 CR BYOK 中对应供应商的密钥是否正确、未过期，或重新登录插件账号。",
        ),
        ErrorKind::InsufficientQuota => (
            "余额或配额不足",
            "当前供应商账号的可用余额或配额已耗尽。请前往对应服务商后台检查账单与额度，或切换到其他可用供应商。",
        ),
        ErrorKind::RateLimited => (
            "请求触发限流（429）",
            "当前供应商或账号的请求频率 / Token 速率已达到上限。请稍等片刻后重试，或降低并发、切换其他模型 / 渠道。",
        ),
        ErrorKind::AccessDenied => (
            "访问被拒绝或触发风控（403）",
            "上游服务拒绝了本次访问，可能是账号权限不足、地区受限或触发了风控拦截。请检查供应商账号状态、可用地区或代理出口 IP。",
        ),
        ErrorKind::ModelOrEndpointNotFound => (
            "模型不存在或接口路径错误（404）",
            "上游服务未找到请求的模型或接口地址。请检查 CR BYOK 中该模型的 Model ID、供应商 Base URL 以及接口路径（如 Responses / Chat Completions）是否配置正确。",
        ),
        ErrorKind::UpstreamServiceUnavailable => (
            "上游服务异常或过载（5xx）",
            "模型供应商或中转站服务端当前出现内部错误、网关异常或负载过高，并非本机配置问题。请稍后重试或切换其他渠道。",
        ),
        ErrorKind::LocalNetworkError => (
            "本机网络连接失败",
            "本机连接上游接口时在网络层失败（非模型服务端报错），常见原因包括连接超时、DNS 解析失败、目标端口不可达，或出站代理 / TLS 证书配置异常。请检查本机网络、CR BYOK「网络与接口 → 出站代理」及供应商地址。",
        ),
    }
}

fn pt_br_copy(kind: ErrorKind) -> (&'static str, &'static str) {
    match kind {
        ErrorKind::UpstreamStreamInterrupted => (
            "Fluxo upstream interrompido",
            "O provedor de modelo ou serviço relay encerrou a conexão durante a resposta em streaming. Isso normalmente indica instabilidade no serviço upstream, e não um problema na configuração local do Cursor ou do CR BYOK. Tente novamente em instantes ou troque de modelo/provedor.",
        ),
        ErrorKind::ContextLengthExceeded => (
            "Limite de contexto excedido",
            "O conteúdo desta solicitação excede a janela de contexto máxima do modelo. Inicie uma nova conversa, reduza o contexto ou troque para um modelo com janela maior.",
        ),
        ErrorKind::AuthenticationFailed => (
            "Falha de autenticação (401)",
            "O serviço upstream rejeitou a chave de API ou credencial atual. Verifique se a chave do provedor no CR BYOK está correta e válida, ou faça login novamente na conta do plugin.",
        ),
        ErrorKind::InsufficientQuota => (
            "Saldo ou cota insuficiente",
            "O saldo ou a cota disponível da conta do provedor acabou. Verifique o faturamento e os limites no painel do provedor ou troque para outro provedor.",
        ),
        ErrorKind::RateLimited => (
            "Limite de taxa atingido (429)",
            "A taxa de solicitações ou tokens deste provedor/conta atingiu o limite. Aguarde alguns instantes e tente novamente, ou troque de modelo/provedor.",
        ),
        ErrorKind::AccessDenied => (
            "Acesso negado (403)",
            "O serviço upstream recusou o acesso devido a permissões da conta, restrição regional ou bloqueio de segurança. Verifique o status da conta, a região permitida ou o IP do proxy.",
        ),
        ErrorKind::ModelOrEndpointNotFound => (
            "Modelo ou endpoint não encontrado (404)",
            "O serviço upstream não encontrou o modelo ou caminho solicitado. Verifique no CR BYOK o Model ID, a Base URL do provedor e o endpoint configurado.",
        ),
        ErrorKind::UpstreamServiceUnavailable => (
            "Serviço upstream indisponível (5xx)",
            "O servidor do provedor de modelo ou relay está com erro interno ou sobrecarga no momento, não sendo um problema local. Tente novamente em breve ou troque de provedor.",
        ),
        ErrorKind::LocalNetworkError => (
            "Falha de rede local",
            "A conexão desta máquina ao endpoint upstream falhou na camada de rede (não é um erro da API do provedor), por timeout, falha de DNS, conexão recusada ou problema no proxy de saída / TLS. Verifique sua rede, o proxy de saída no CR BYOK e a URL do provedor.",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(localize_enabled: bool, interface_locale: InterfaceLocale) -> CursorErrorSettings {
        CursorErrorSettings {
            localize_enabled,
            interface_locale,
        }
    }

    #[test]
    fn passes_through_verbatim_when_disabled_or_en_us_or_unmatched() {
        let raw_err =
            Error::Provider("OpenAI Responses error: Upstream HTTP/2 stream failed".into());
        let expected_raw = raw_err.to_string();

        let disabled = localize_provider_error(&raw_err, settings(false, InterfaceLocale::ZhCn));
        assert_eq!(disabled.title, "Provider Error");
        assert_eq!(disabled.detail, expected_raw);

        let english = localize_provider_error(&raw_err, settings(true, InterfaceLocale::EnUs));
        assert_eq!(english.title, "Provider Error");
        assert_eq!(english.detail, expected_raw);

        let unknown = Error::Provider("some brand new custom vendor error code xyz".into());
        let unmatched = localize_provider_error(&unknown, settings(true, InterfaceLocale::ZhCn));
        assert_eq!(unmatched.title, "Provider Error");
        assert_eq!(unmatched.detail, unknown.to_string());
    }

    #[test]
    fn localizes_all_high_frequency_errors_in_zh_cn_and_preserves_raw_error() {
        let cases = [
            (
                "OpenAI Responses error: Upstream HTTP/2 stream failed",
                "上游流传输中断",
                "与本机 Cursor 配置",
            ),
            (
                "provider stream transport failed while reading the response body: unexpected EOF",
                "上游流传输中断",
                "流式响应",
            ),
            (
                "OpenAI Responses 401 Unauthorized: {\"error\":{\"code\":\"invalid_api_key\"}}",
                "鉴权失败（401）",
                "API Key",
            ),
            (
                "OpenAI Chat 429 Too Many Requests: {\"error\":{\"code\":\"insufficient_quota\"}}",
                "余额或配额不足",
                "余额或配额",
            ),
            (
                "Anthropic 402 Payment Required: credit balance is too low",
                "余额或配额不足",
                "余额或配额",
            ),
            (
                "OpenAI Responses 403 Forbidden: unsupported_country_region_territory",
                "访问被拒绝或触发风控（403）",
                "风控",
            ),
            (
                "OpenAI Chat 404 Not Found: {\"error\":{\"code\":\"model_not_found\"}}",
                "模型不存在或接口路径错误（404）",
                "Model ID",
            ),
            (
                "Anthropic 429 Too Many Requests: rate_limit_error",
                "请求触发限流（429）",
                "请求频率",
            ),
            (
                "OpenAI Responses 400 Bad Request: context_length_exceeded - too many tokens",
                "上下文长度超限",
                "上下文",
            ),
            (
                "OpenAI Responses 503 Service Unavailable: overloaded",
                "上游服务异常或过载（5xx）",
                "并非本机配置问题",
            ),
            (
                "error sending request for url (https://api.example.com/v1): dns error: failed to lookup address",
                "本机网络连接失败",
                "非模型服务端报错",
            ),
            (
                "tcp connect error: Connection refused (os error 61)",
                "本机网络连接失败",
                "出站代理",
            ),
        ];

        for (message, expected_title, expected_hint) in cases {
            let err = Error::Provider(message.into());
            let raw = err.to_string();
            let localized = localize_provider_error(&err, settings(true, InterfaceLocale::ZhCn));
            assert_eq!(localized.title, expected_title, "message={message}");
            assert!(
                localized.detail.contains(expected_hint),
                "expected hint {expected_hint:?} in {}",
                localized.detail
            );
            assert!(
                localized.detail.contains(&format!("原始错误：{raw}")),
                "raw error must be preserved verbatim for {message}"
            );
        }
    }

    #[test]
    fn localizes_in_pt_br_and_preserves_raw_error() {
        let err = Error::Provider("OpenAI Responses error: Upstream HTTP/2 stream failed".into());
        let raw = err.to_string();
        let localized = localize_provider_error(&err, settings(true, InterfaceLocale::PtBr));
        assert_eq!(localized.title, "Fluxo upstream interrompido");
        assert!(localized.detail.contains("Erro original: "));
        assert!(localized.detail.contains(&raw));
    }

    #[test]
    fn avoids_false_positive_http_status_matches_on_ordinary_numbers() {
        let err = Error::Provider("vendor rejected payload: max_tokens=500, id=404123".into());
        let localized = localize_provider_error(&err, settings(true, InterfaceLocale::ZhCn));
        assert_eq!(localized.title, "Provider Error");
        assert_eq!(localized.detail, err.to_string());
    }
}
