/** Shared E2E configuration: the server port, token, and the CA precondition. */
export const E2E_PORT = 3917;
export const E2E_TOKEN = "e2e-control-token";

/**
 * The model page gates configuration behind a trusted local CA. Trusting a CA
 * needs the macOS keychain / Windows certificate store, which a headless run
 * cannot do, so the test serves this status instead of the real harness. Every
 * other request, including all model CRUD, goes to the real server.
 */
export const HARNESS_READY = {
  platform: "darwin",
  cursor_version: null,
  compatibility: "unknown",
  ca: "ready",
  configured_models: 0,
  enabled_models: 0,
  integration: "disabled",
  settings_applied: false,
  proxy_url: null,
  ca_install_command: null,
};
