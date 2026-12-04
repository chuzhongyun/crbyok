<div align="center">

# crbyok 2.0

A local model gateway and desktop management app for **Grok Build (formerly Cursor)**.

Continued and evolved into 2.0 from [leookun/cursor-byok](https://github.com/leookun/cursor-byok) by [@leookun](https://github.com/leookun) · Free, open source, and non-commercial.

[Download](https://github.com/chuzhongyun/crbyok/releases/latest) · [Report an Issue](https://github.com/chuzhongyun/crbyok/issues) · [中文版本说明](./README-CN.md)

[![Release](https://img.shields.io/github/v/release/chuzhongyun/crbyok?style=flat-square)](https://github.com/chuzhongyun/crbyok/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/chuzhongyun/crbyok/total?style=flat-square)](https://github.com/chuzhongyun/crbyok/releases)
[![License](https://img.shields.io/github/license/chuzhongyun/crbyok?style=flat-square)](./LICENSE)
[![Platforms](https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-lightgrey?style=flat-square)](https://github.com/chuzhongyun/crbyok/releases/latest)

</div>

![CR BYOK 2.0 overview dashboard](./images/overview.png)

![CR BYOK 2.0 providers and plugin models](./images/providers.png)

## About

**crbyok 2.0 (CR BYOK)** is an open-source local desktop app that routes **Grok Build (formerly Cursor)** Agent requests to your own **OpenAI**, **Anthropic**, **Google Gemini**, or plugin-backed model services while preserving tool calling, Skills, MCP, and multi-turn conversations. Everything runs inside a single desktop app on macOS, Windows, and Linux.

Currently tested and compatible with Grok Build / Cursor **`3.27.0` – `3.32.25`**.

> [!IMPORTANT]
> crbyok is free and open source, though the model APIs you connect may charge for usage. This is an independent project and is not affiliated with or endorsed by Grok Build / Cursor.

## Highlights & Features

- **Provider-first & plugin model management:** Configure each provider's URL and API key once, fetch its available models, and toggle them by group. Search across both standard providers and plugin model groups, run batch connectivity tests (**Test all / Cancel**), customize provider icons (brand logos, emojis, uploaded images, or auto-fetched site icons), and tune per-model display names, context windows, and reasoning overrides.
- **Native multi-protocol support:** Built-in support for **OpenAI (Responses / Chat Completions)**, **Anthropic (Messages)**, and **Google Gemini**, keeping tool calling, thinking/reasoning controls, and relay compatibility intact.
- **Smooth setup & credential protection:** One-click native system trust dialogs for the local CA certificate; encrypted local credential storage without repetitive OS Keychain prompts; guided editor restart when toggling takeover, with clean restoration when turned off.
- **Extensible plugin marketplace & account masking:** Bundled plugins are optional and uninstallable on demand; browse community plugins, add custom remote registries, check for updates automatically, and install or update with live progress bars across OAuth, verification-code, form, and API key flows. Built-in **3-mode plugin account masking** (**Partial mask** / **Show full** / **Full mask**) protects account identities during screenshots or screen sharing without hiding plans, status, or quotas.
- **Flexible Tab completion modes:** Defaults to **Official Direct (recommended)** during onboarding and in Settings, with optional built-in multi-node public failover or your own custom endpoint.
- **Usage insights, self-test & storage management:** Track token usage, cache hit rates, and per-call `BYOK` vs `Plugin` routes with exact model filtering (including historical disabled or uninstalled plugin models); run layered self-tests (including reasoning/thinking models) with sanitized diagnostic export; manage disk quotas, auto-cleanup, pinned conversations, Markdown export, and secret-free portable archive backups covering both providers and plugins.
- **Refined desktop experience:** Clean three-section sidebar navigation, adaptive light/dark themes, live download progress for in-app updates, optional Dock visibility and silent startup controls, and clear separation between announcements and promotions.

## Download

Latest release: **`v2.0.0`** (see [GitHub Releases](https://github.com/chuzhongyun/crbyok/releases/latest) for all assets and [`SHA256SUMS.txt`](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.0/SHA256SUMS.txt)).

| Platform | Architecture / Distro | Format | Download |
| --- | --- | --- | --- |
| **macOS** | Apple Silicon (M1–M4) | `.tar.gz` | [crbyok-2.0.0-macos-arm64.tar.gz](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.0/crbyok-2.0.0-macos-arm64.tar.gz) |
| **macOS** | Intel (x64) | `.tar.gz` | [crbyok-2.0.0-macos-amd64.tar.gz](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.0/crbyok-2.0.0-macos-amd64.tar.gz) |
| **Windows** | x64 (Recommended) | Installer (`.exe`) | [CR.BYOK_2.0.0_x64-setup.exe](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.0/CR.BYOK_2.0.0_x64-setup.exe) |
| **Windows** | x64 (Portable) | Archive (`.zip`) | [crbyok-2.0.0-windows-amd64.zip](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.0/crbyok-2.0.0-windows-amd64.zip) |
| **Linux** | x64 Universal | `.AppImage` | [CR.BYOK_2.0.0_amd64.AppImage](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.0/CR.BYOK_2.0.0_amd64.AppImage) |
| **Linux** | Debian / Ubuntu (x64) | `.deb` | [CR.BYOK_2.0.0_amd64.deb](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.0/CR.BYOK_2.0.0_amd64.deb) |
| **Linux** | Fedora / RHEL (x64) | `.rpm` | [CR.BYOK-2.0.0-1.x86_64.rpm](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.0/CR.BYOK-2.0.0-1.x86_64.rpm) |

> On macOS, extract the archive and move `CR BYOK.app` into `/Applications`.

## Quick Start

1. Download the latest release for your OS from [GitHub Releases](https://github.com/chuzhongyun/crbyok/releases/latest) and launch **CR BYOK**.
2. Confirm your TAB mode (**Official Direct** is recommended by default) and disk quota during onboarding.
3. Open **Cursor** in the sidebar and follow the prompt to initialize and trust the local certificate.
4. Click **Add Provider**, enter your protocol, server URL, and API key, select the models you want, and run a connectivity test.
5. Enable takeover and keep CR BYOK running.
6. **Quit and restart Grok Build (Cursor) completely, open a new chat**, and manually pick one of your configured models.

> [!TIP]
> After first setup or upgrading Grok Build / Cursor, fully restart the editor and start a new chat. Manually select your configured model rather than **Auto**.

## Protocol Guide

![Create a provider in CR BYOK 2.0](./images/provider-create.png)

![Native OpenAI, Anthropic, and Gemini protocol selection](./images/provider-protocols.png)

| Model Family | Recommended Protocol | Notes |
| --- | --- | --- |
| Claude series | **Anthropic** | Uses the Messages API |
| GPT / OpenAI series | **OpenAI (Responses)** | Recommended for better prompt-cache retention |
| Gemini series | **Gemini** | Native support for Google AI Studio and relays, including thinking & tool calling |
| Other models / relays | **OpenAI (Chat Completions)** | Works with most OpenAI-compatible gateways |

## Tab Completion & Official Accounts

- **Tab completion modes** (configurable during onboarding or under **Settings → TAB Settings**):
  - **Official Direct (recommended default):** Connects directly to the official TAB service for your signed-in account with no third-party relay.
  - **Public Service:** Built-in multi-node public pool with automatic failover; notifies once if unavailable so you can switch back to Direct anytime.
  - **Custom:** Point to your own self-hosted compatible TAB service (such as [`cursor-tab-server`](https://github.com/leookun/cursor-byok/tree/archive/v0.0.49/cursor-tab-server)).
- **Works alongside your official account:**
  - Sign in with your own Grok Build / Cursor account and freely mix official models with your configured models.
  - **Auto** always uses official models; select your configured model manually when using your own API keys.
  - Extensions, codebase indexing, and other native editor features continue to work normally.

## Good to Know

- **Local-first privacy:** Configuration, history, and encrypted credentials stay on your machine; only your chat requests go to the model providers you configure.
- **Plugin account masking:** Switch between **Partial mask** (default), **Show full**, and **Full mask** (blurred bullets) under **Settings → App Settings** or directly inside any plugin's **Account Management** dialog.
- **Isolated 2.0 data directory:** 2.0 keeps its own data directory and never reads, modifies, or deletes legacy 1.x data.
- **Lightweight mode:** Available under **Runtime & Diagnostics** to keep new sessions and logs in memory only (takes effect after restart).

## Local Development

Requires Rust, Node.js (npm), and Tauri 2 system prerequisites:

```bash
npm --prefix apps/desktop install
make dev-desktop      # Run the desktop app in development
make check            # Run checks and tests
make build-desktop    # Build desktop installers
```

## Credits & Original Author

- **Original Project & Author:** Special thanks to **[@leookun](https://github.com/leookun)**, creator of **[leookun/cursor-byok](https://github.com/leookun/cursor-byok)**. CR BYOK 2.0 continues and evolves the original project as a free, open-source, non-commercial release, preserving original author attribution for retained bundled plugins (`Codex` and `Grok` by `@leookun`; `Google Antigravity` by `@masudranaxpert`).
- **Community Plugin Ecosystem:** Thanks to [magpie-community/plugins](https://github.com/magpie-community/plugins) for the community plugin ecosystem.

## Feedback & License

Issues and pull requests are welcome via [GitHub Issues](https://github.com/chuzhongyun/crbyok/issues) (please never share API keys or credentials).

Open source under the [MIT License](./LICENSE).
