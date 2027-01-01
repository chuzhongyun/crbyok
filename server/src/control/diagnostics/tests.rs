use super::logs::safe_log_event;
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use std::{fs, io::Read};

fn configured_model() -> ModelConfig {
    ModelConfig {
        id: "model-id".into(),
        provider_id: "provider-id".into(),
        sort_order: 0,
        display_name: "private model name".into(),
        group_name: None,
        provider_icon: String::new(),
        visible_clients: control_api::HarnessClient::all(),
        model_type: crate::model::ModelType::OpenAi,
        base_url: "https://example.invalid/v1?credential=query-value-secret".into(),
        use_full_url: false,
        has_secret: true,
        tooltip_data: String::new(),
        model_id: "model".into(),
        reasoning_effort: None,
        openai_endpoint: crate::model::OPENAI_CHAT_ENDPOINT.into(),
        openai_extra_params_enabled: false,
        openai_extra_params: serde_json::json!({}),
        custom_headers_enabled: false,
        custom_headers: serde_json::json!({"x-company-auth": "Custom actual-header-secret", "x-session": "opaque-header-value"}),
        anthropic_extra_params_enabled: false,
        anthropic_extra_params: serde_json::json!({}),
        context_window_tokens: None,
        max_completion_tokens: None,
        anthropic_max_tokens: None,
        anthropic_thinking_effort: None,
        thinking_budget_tokens: None,
        preset_context: None,
        preset_effort: None,
        preset_fast: None,
        created_at_ms: 0,
        updated_at_ms: 0,
    }
}

fn redactor() -> SecretRedactor {
    SecretRedactor::from_configuration(
        &[configured_model()],
        &["nonstandard-model-credential".to_owned()],
        "nonstandard-external-credential",
        &ProxySettingsSecret {
            username: "proxy-user".into(),
            password: "pa:ss/word+\"雪".into(),
            address: "http://inline-user:inline-password@127.0.0.1:7890".into(),
            ..ProxySettingsSecret::default()
        },
    )
}

const TEST_CURSOR_VERSION: &str = "3.33.30";

fn status() -> CursorHarnessStatus {
    CursorHarnessStatus {
        platform: std::env::consts::OS,
        ca: CaState::Ready,
        cursor_version: Some(TEST_CURSOR_VERSION.into()),
        compatibility: CursorCompatibility::InRange,
        compatibility_min_version: "3.27.0".into(),
        compatibility_max_version: "3.34.8".into(),
        configured_models: 2,
        enabled_models: 2,
        integration: IntegrationState::Enabled,
        settings_applied: true,
        auto_update_enabled: true,
        official_models: Default::default(),
        http2_preferred: true,
        http1_fallback: false,
        last_agent_http_version: None,
        agent_busy: false,
        molten_relay_enabled: false,
        molten_relay_configured: false,
        molten_relay_state: MoltenRelayState::Disabled,
        proxy_url: Some("http://must-not-export:password@127.0.0.1:1234".into()),
        ca_install_command: Some("sudo install /private/user/ca.crt".into()),
        cursor_running: None,
        proxy_restart_required: false,
        account_mode: crate::local_app::CursorAccountMode::Real,
        account_email: Some("dev@example.com".into()),
        has_real_account_backup: false,
    }
}

#[test]
fn no_windows_connection_sample_means_unknown() {
    let mut harness = status();
    harness.platform = "windows";
    let runtime = PluginRuntimeStatus {
        state: PluginRuntimeState::Ready,
        version: String::new(),
        target: None,
        phase: None,
        downloaded_bytes: 0,
        total_bytes: None,
        error: None,
    };
    let summary = DiagnosticsSummary::new("0.1.0", harness, &runtime, &[], &redactor());
    assert_eq!(summary.cursor.cursor_proxy_connection, Some("unknown"));
    assert!(!summary.network_probes_run);
}

#[test]
fn redacts_every_loaded_secret_including_disabled_custom_headers_and_proxy_password() {
    let redactor = redactor();
    let secrets = [
        "nonstandard-model-credential",
        "Custom actual-header-secret",
        "actual-header-secret",
        "opaque-header-value",
        "nonstandard-external-credential",
        "pa:ss/word+\"雪",
        "query-value-secret",
        "inline-password",
    ];
    for secret in secrets {
        let redacted = redactor.redact(&format!("unlabelled value {secret} end"));
        assert!(
            !redacted.contains(secret),
            "loaded secret leaked: {redacted}"
        );
    }
    let basic = STANDARD.encode("proxy-user:pa:ss/word+\"雪");
    assert!(!redactor
        .redact(&format!("unlabelled {basic}"))
        .contains(&basic));
}

#[test]
fn redacts_json_percent_encoded_and_overlapping_secret_variants() {
    let secret = "pa:ss/word+\"雪";
    let encoded: String = url::form_urlencoded::byte_serialize(secret.as_bytes()).collect();
    let quoted = serde_json::to_string(secret).unwrap();
    let redactor = redactor();
    for value in [
        &encoded,
        &encoded.to_ascii_lowercase(),
        &quoted[1..quoted.len() - 1].to_owned(),
    ] {
        assert!(!redactor.redact(value).contains(value));
    }
    let redactor = SecretRedactor::new([
        "overlapping-secret".into(),
        "overlapping-secret-with-suffix".into(),
    ]);
    assert_eq!(redactor.redact("overlapping-secret-with-suffix"), REDACTED);
}

#[test]
fn redacts_unloaded_custom_key_patterns_auth_url_credentials_and_private_keys() {
    let redactor = SecretRedactor::new([]);
    let examples = [
        (
            "X-Custom-Vendor-Api-Key: not-a-standard-prefix",
            "not-a-standard-prefix",
        ),
        (
            "x-company-auth='separate-custom-auth'",
            "separate-custom-auth",
        ),
        (
            r#"{"my_private_key":"escaped-credential"}"#,
            "escaped-credential",
        ),
        (
            "Authorization: Bearer independent-bearer-token",
            "independent-bearer-token",
        ),
        (
            "Proxy-Authorization: Basic dXNlcjpwYXNzd29yZA==",
            "dXNlcjpwYXNzd29yZA==",
        ),
        (
            "https://someone:hidden-password@example.invalid",
            "hidden-password",
        ),
        (
            "key material -----BEGIN PRIVATE KEY-----\nsecret-material\n-----END PRIVATE KEY-----",
            "secret-material",
        ),
        (
            "unlabelled sk-proj-unloadedApiCredential123",
            "sk-proj-unloadedApiCredential123",
        ),
    ];
    for (line, secret) in examples {
        assert!(
            !redactor.redact(line).contains(secret),
            "pattern failed to redact {line}"
        );
    }
}

#[test]
fn zip_only_contains_safe_summary_and_log_events_without_free_form_data() {
    let directory = tempfile::tempdir().unwrap();
    let logs = directory.path().join("logs");
    fs::create_dir(&logs).unwrap();
    fs::write(
        directory.path().join("settings-journal.json"),
        "private journal",
    )
    .unwrap();
    fs::write(directory.path().join("crbyok.db"), "private database").unwrap();
    fs::write(logs.join("raw-config.yaml"), "private config").unwrap();
    fs::write(logs.join("crbyok.2026-11-21.log"), concat!(
        "2026-11-21T10:20:30.123456Z INFO crbyok_desktop::desktop: desktop starting log_directory=/private/user\n",
        "2026-11-21T10:20:31.123456Z WARN crbyok_server::error: request failed error=nonstandard-model-credential conversation=private-conversation-payload\n",
        "2026-11-21T10:20:31.123457Z INFO crbyok_server::local_app: Cursor process started mode=proxy path=/private/user\n",
        "2026-11-21T10:20:31.123458Z INFO crbyok_server::local_app: Cursor inference proxy rpc=Run http=2 dispatch=passthrough url=https://private.invalid\n",
        "2026-11-21T10:20:31.123459Z INFO crbyok_server::api: Cursor inference stage stage=byok flow=81234567 request_id=private-conversation-payload\n",
        "2026-11-21T10:20:31.123460Z INFO crbyok_server::api: Cursor inference stage stage=official flow=91234567\n",
        "2026-11-21T10:20:31.123461Z INFO crbyok_server::api: Cursor inference stage stage=completed flow=81234567\n",
        "2026-11-21T10:20:31.123462Z WARN crbyok_server::api: Cursor inference stage stage=bidi_decode error=private-response flow=888\n",
        "2026-11-21T10:20:31.123463Z WARN crbyok_server::api: Cursor inference stage stage=private-response flow=999\n",
        "2026-11-21T10:20:31.123464Z WARN crbyok_server::cursor::transport: Cursor will use HTTP/1.1 on next negotiation reason=legacy_client url=https://private.invalid\n",
        "2026-11-21T10:20:31.123465Z INFO crbyok_server::api: Cursor inference proxy rpc=Run http=2 dispatch=direct flow=81234567\n",
        "multiline private payload or private key continuation\n",
        "2026-11-21T10:20:32.123456Z DEBUG crbyok_server::provider: dynamic-private-message payload=private-response\n",
    )).unwrap();
    let redactor = redactor();
    let runtime = PluginRuntimeStatus {
        state: PluginRuntimeState::Ready,
        version: "2.0.0".into(),
        target: None,
        phase: None,
        downloaded_bytes: 0,
        total_bytes: None,
        error: None,
    };
    let recorder = crate::cursor::diagnostics::Recorder::default();
    recorder.stage("private-id", "unlisted_model");
    recorder.stage("private-id", "official");
    recorder.stage("private-id", "upstream_unknown_model");
    let report = recorder.report();
    let mut summary = DiagnosticsSummary::new("0.1.0", status(), &runtime, &[], &redactor);
    summary.cursor.cursor_proxy_connection = Some("agent_no_connection_observed");
    let upload =
        build_archive(summary, &logs, &redactor, &[], &report, Destination::Upload).unwrap();
    let mut zip = zip::ZipArchive::new(Cursor::new(upload.zip)).unwrap();
    let body = std::io::read_to_string(zip.by_name("logs/redacted.log").unwrap()).unwrap();
    assert!(body.contains("agent_no_connection_observed"));
    assert!(body.contains("Cursor observation "));
    assert!(body.contains("upstream_unknown_model"));
    assert!(!body.contains("private-id"));
    let uploaded = std::io::read_to_string(zip.by_name("summary.json").unwrap()).unwrap();
    assert!(!uploaded.contains("cursor_proxy_connection"));
    let summary = DiagnosticsSummary::new("0.1.0", status(), &runtime, &[], &redactor);
    let archive = build_archive(summary, &logs, &redactor, &[], &report, Destination::Local)
        .unwrap()
        .zip;
    let mut zip = zip::ZipArchive::new(Cursor::new(archive)).unwrap();
    assert_eq!(zip.len(), 5);
    for name in ["cursor.json", "inference.json", "findings.json"] {
        let body = std::io::read_to_string(zip.by_name(name).unwrap()).unwrap();
        assert!(!body.contains("private-id"));
        let value: serde_json::Value = serde_json::from_str(&body).unwrap();
        if name == "inference.json" {
            assert_eq!(value[2]["flow"], 1);
            assert_eq!(value[2]["stage"], "upstream_unknown_model");
        }
    }
    let mut exported_logs = String::new();
    zip.by_name("logs/redacted.log")
        .unwrap()
        .read_to_string(&mut exported_logs)
        .unwrap();
    assert!(exported_logs.contains("desktop starting"));
    assert!(exported_logs.contains("request failed"));
    assert!(exported_logs.contains("[message omitted]"));
    for expected in [
        "reason=legacy_client",
        "rpc=Run http=2 dispatch=direct",
        "mode=proxy",
        "rpc=Run http=2 dispatch=passthrough",
        "stage=byok flow=1",
        "stage=official flow=2",
        "stage=completed flow=1",
        "stage=bidi_decode;",
    ] {
        assert!(exported_logs.contains(expected), "missing {expected}");
    }
    for private in [
        "1234567",
        "flow=3",
        "private.invalid",
        "request_id=",
        "nonstandard-model-credential",
        "/private/user",
        "private-conversation-payload",
        "private-response",
        "dynamic-private-message",
    ] {
        assert!(
            !exported_logs.contains(private),
            "log export leaked {private}"
        );
    }
    let mut summary_json = String::new();
    zip.by_name("summary.json")
        .unwrap()
        .read_to_string(&mut summary_json)
        .unwrap();
    let value: serde_json::Value = serde_json::from_str(&summary_json).unwrap();
    assert_eq!(value["network_probes_run"], false);
    assert_eq!(value["logs"]["free_form_details_included"], false);
    assert_eq!(value["harness"]["cursor_version"], TEST_CURSOR_VERSION);
    assert_eq!(value["logs"]["omitted_lines"], 1);
    for excluded in [
        "proxy_url",
        "ca_install_command",
        "must-not-export",
        "private model name",
        "api_key",
    ] {
        assert!(
            !summary_json.contains(excluded),
            "summary leaked {excluded}"
        );
    }
}

#[test]
fn forged_tracing_targets_cannot_export_payload_text() {
    for target in [
        "crbyok_server::private_conversation_text",
        "crbyok_server::provider::private_conversation_text",
    ] {
        let event = safe_log_event(&format!(
            "2026-11-21T10:20:30.123456Z INFO {target}: request failed error=private_payload\n"
        ))
        .unwrap();
        assert!(!event.contains("private_conversation_text"));
        assert!(!event.contains("private_payload"));
    }
}

#[test]
fn forged_numeric_timestamps_cannot_export_payload_values() {
    let directory = tempfile::tempdir().unwrap();
    fs::write(
        directory.path().join("crbyok.2026-11-21.log"),
        concat!(
            "2026-11-21T123456789012345678Z INFO crbyok_server::provider: request failed\n",
            "2026-99-21T10:20:30.123456Z INFO crbyok_server::provider: request failed\n",
            "2026-11-21T10:20:30.123456Z INFO crbyok_server::app: cursor server listening\n",
        ),
    )
    .unwrap();
    let (logs, summary) = collect_logs(directory.path(), &SecretRedactor::new([]));
    assert!(!logs.contains("123456789012345678"));
    assert!(!logs.contains("2026-99-21"));
    assert!(logs.contains("2026-11-21T10:20:30.123456Z"));
    assert_eq!(summary.omitted_lines, 2);
}

#[test]
fn log_budget_is_global_and_tail_fragments_are_omitted() {
    let directory = tempfile::tempdir().unwrap();
    let event = "2026-11-21T10:20:30.123456Z INFO crbyok_server::app: cursor server listening address=127.0.0.1:1234\n";
    fs::write(
        directory.path().join("crbyok.2026-11-20.log"),
        event.repeat(20_000),
    )
    .unwrap();
    fs::write(
        directory.path().join("crbyok.2026-11-21.log"),
        event.repeat(20_000),
    )
    .unwrap();
    let (logs, summary) = collect_logs(directory.path(), &SecretRedactor::new([]));
    assert_eq!(summary.files_read, 1);
    assert!(summary.raw_bytes_read <= MAX_LOG_BYTES);
    assert!(summary.exported_bytes <= MAX_LOG_BYTES);
    assert_eq!(summary.exported_bytes, logs.len());
    assert!(summary.omitted_lines > 0);
    assert!(!logs.contains("127.0.0.1"));
}

#[test]
fn log_collection_skips_missing_dirs_unrelated_names_and_unterminated_lines() {
    let directory = tempfile::tempdir().unwrap();
    let redactor = SecretRedactor::new([]);
    assert!(
        !collect_logs(&directory.path().join("missing"), &redactor)
            .1
            .available
    );
    fs::write(
        directory.path().join("crbyok.settings.log"),
        "raw configuration",
    )
    .unwrap();
    fs::write(
        directory.path().join("crbyok.2026-11-21.log"),
        "2026-11-21T10:20:30.123456Z INFO crbyok_server::app: cursor server listening",
    )
    .unwrap();
    let (logs, summary) = collect_logs(directory.path(), &redactor);
    assert!(logs.is_empty());
    assert_eq!(summary.files_read, 1);
    assert_eq!(summary.omitted_lines, 1);
}

#[cfg(unix)]
#[test]
fn log_collection_does_not_follow_file_or_directory_symlinks() {
    use std::os::unix::fs::symlink;
    let directory = tempfile::tempdir().unwrap();
    let logs = directory.path().join("logs");
    fs::create_dir(&logs).unwrap();
    let private = directory.path().join("private");
    fs::write(&private, "never read this file").unwrap();
    symlink(&private, logs.join("crbyok.2026-11-21.log")).unwrap();
    let redactor = SecretRedactor::new([]);
    assert_eq!(collect_logs(&logs, &redactor).1.files_read, 0);
    let alias = directory.path().join("linked-logs");
    symlink(&logs, &alias).unwrap();
    assert!(!collect_logs(&alias, &redactor).1.available);
}

#[test]
fn retains_whitelisted_status_and_kind_without_leaking_dynamic_error_text() {
    let request_failed = safe_log_event(
        "2026-12-14T10:20:31.123456Z  WARN crbyok_server::error: request failed status=400 kind=protocol error=sk-secret-key conversation=top-secret\n",
    )
    .unwrap();
    assert_eq!(
        request_failed,
        "2026-12-14T10:20:31.123456Z WARN crbyok_server::error: request failed [status=400 kind=protocol; other fields omitted]\n"
    );

    let prepare_failed = safe_log_event(
        "2026-12-14T10:20:32.123456Z ERROR crbyok_server::cursor::conversation::runtime::run_task: failed to prepare Cursor Run kind=protocol request_id=\"req-123\" error=private-prompt\n",
    )
    .unwrap();
    assert_eq!(
        prepare_failed,
        "2026-12-14T10:20:32.123456Z ERROR crbyok_server::cursor: failed to prepare Cursor Run [kind=protocol; other fields omitted]\n"
    );

    let forged = safe_log_event(
        "2026-12-14T10:20:33.123456Z  WARN crbyok_server::error: request failed error=fake status=400 kind=protocol secret=leak\n",
    )
    .unwrap();
    assert_eq!(
        forged,
        "2026-12-14T10:20:33.123456Z WARN crbyok_server::error: request failed [fields omitted]\n"
    );
    assert!(!forged.contains("status=400"));
    assert!(!forged.contains("kind=protocol"));
    assert!(!forged.contains("leak"));

    let unwhitelisted = safe_log_event(
        "2026-12-14T10:20:34.123456Z  WARN crbyok_server::error: unknown message status=400 kind=protocol\n",
    )
    .unwrap();
    assert_eq!(
        unwhitelisted,
        "2026-12-14T10:20:34.123456Z WARN crbyok_server::error: [message omitted] [fields omitted]\n"
    );
}

#[test]
fn tracing_subscriber_formatted_error_event_round_trips_through_safe_log_event() {
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct BufferWriter(Arc<Mutex<Vec<u8>>>);

    struct BufferGuard(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for BufferGuard {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for BufferWriter {
        type Writer = BufferGuard;
        fn make_writer(&'a self) -> Self::Writer {
            BufferGuard(self.0.clone())
        }
    }

    let buffer = BufferWriter::default();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_writer(buffer.clone())
        .finish();
    tracing::subscriber::with_default(subscriber, || {
        let error = crate::Error::Protocol("sk-secret-do-not-export".into());
        tracing::warn!(
            target: "crbyok_server::error",
            status = axum::http::StatusCode::BAD_REQUEST.as_u16(),
            kind = %error.kind(),
            error = %error,
            "request failed"
        );
    });
    let raw = String::from_utf8(buffer.0.lock().unwrap().clone()).unwrap();
    let redacted = safe_log_event(&raw).expect("formatted tracing line must parse");
    assert!(redacted.contains("request failed [status=400 kind=protocol; other fields omitted]"));
    assert!(!redacted.contains("sk-secret-do-not-export"));
}

#[test]
fn home_and_codes() {
    for (path, note) in [
        ("/Users/Person", r"\/Users\/Person\/test"),
        (r"C:\Users\Person", r"c:\\users\\Person\\test"),
        (r"C:\Users\Person", "C:/Users/Person/test"),
    ] {
        assert!(redact::hide_home(note, Some(Path::new(path))).starts_with('~'));
    }
    assert!(upload::valid_code("D7F3K2QX"));
    for invalid in ["DEMO7K2Q", "12345678", "D7F3K2Q", "D7F3K2QXX"] {
        assert!(!upload::valid_code(invalid));
    }
}
