<div align="center">

# crbyok 2.0

A local multi-client model gateway and desktop management workspace for **Cursor (Grok Build)**, **Codex**, and **Claude Code**.

Continued and evolved into 2.0 from [leookun/cursor-byok](https://github.com/leookun/cursor-byok) by [@leookun](https://github.com/leookun) · Source available · Free for individual use.

[Download](https://github.com/chuzhongyun/crbyok/releases/latest) · [Report an Issue](https://github.com/chuzhongyun/crbyok/issues) · [中文版本说明](./README-CN.md)

[![Release](https://img.shields.io/github/v/release/chuzhongyun/crbyok?style=flat-square)](https://github.com/chuzhongyun/crbyok/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/chuzhongyun/crbyok/total?style=flat-square)](https://github.com/chuzhongyun/crbyok/releases)
[![License](https://img.shields.io/badge/license-CR%20BYOK%20Community%201.0-blue?style=flat-square)](./LICENSE)
[![Platforms](https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-lightgrey?style=flat-square)](https://github.com/chuzhongyun/crbyok/releases/latest)

</div>

![CR BYOK 2.0 overview dashboard](./images/en/overview.png)

## About

**crbyok 2.0 (CR BYOK)** is a source-available local desktop app that brings **Cursor (Grok Build)**, **Codex**, and **Claude Code** together under one unified model gateway. Route requests from your editors, CLIs, desktop apps, and IDE extensions to your own **OpenAI**, **Anthropic**, **Google Gemini**, or plugin-backed model services while keeping tool calling, Skills, MCP, reasoning controls, and multi-turn workflows intact. Everything runs inside a single local app on macOS, Windows, and Linux.

Currently tested and compatible with Grok Build / Cursor **`3.27.0` – `3.34.19`**.

> [!IMPORTANT]
> CR BYOK is free for individual use under the terms included with your release. Model providers may charge for API usage. This is an independent project and is not affiliated with or endorsed by Cursor / Grok Build, OpenAI, or Anthropic.

## Multi-Client Takeover

CR BYOK automatically detects installed CLIs, desktop apps, and IDE extensions across **macOS, Windows, and Linux**, provides one-click lossless takeover and clean restoration, and keeps client-specific settings inside each client's dedicated workspace:

| Client | Detected Runtimes | Takeover & Key Capabilities |
| --- | --- | --- |
| **Cursor** *(Grok Build)* | Desktop app & user settings | Dedicated 3-tab workspace (**Takeover & Diagnostics** · **Features** · **Storage**): one-click local CA trust, HTTPS MITM proxy takeover, independent **Cursor Auto-Update** toggle, **TAB completion** modes, **Commit** model, localized Cursor error dialogs (preserving raw errors), layered self-test, and local conversation/storage management. |
| **Codex** | `Codex CLI` · `Codex App` (macOS / Windows Store / Linux `/usr/lib/chatgpt`) · `Codex IDE Extension` | Dedicated local Responses gateway with isolated auth, lossless `~/.codex/config.toml` takeover & restore, default model & reasoning effort (`low` / `medium` / `high` / `xhigh` / `max`), auto-synced model catalog, and live connectivity test using Codex's configured default model. |
| **Claude Code** | `Claude Code CLI` · `Claude Desktop` · `Claude Code IDE Extension` | Dedicated local Messages gateway, lossless `~/.claude/settings.json` model slot mapping (**Default / Opus / Sonnet / Haiku**), `[1m]` long-context adaptation, optional **Skip official onboarding** toggle (`~/.claude.json`), and live connectivity test using Claude Code's configured default model. |

![Cursor takeover and diagnostics workspace](./images/en/harness-cursor.png)

| Codex | Claude Code |
| :---: | :---: |
| ![Codex client workspace](./images/en/harness-codex.png) | ![Claude Code client workspace](./images/en/harness-claude-code.png) |

## Highlights & Features

- **Unified Providers & Multi-Client Distribution:** Manage standard HTTP providers and plugin providers side by side in the dedicated **Providers & Models** page. Configure each provider once, choose which clients (**Cursor**, **Codex**, **Claude Code**) can access it—with optional per-model client visibility overrides (`provider ∩ model`)—filter by client or keyword, tune per-model reasoning levels and parameters, import directly from a local **Magpie** instance in one click, run batch connectivity tests (**Test all / Cancel**), customize provider icons (auto-fetched favicon, brand icon, emoji, or image), and manage multi-account plugin quotas with **3-mode account masking** (**Partial** / **Full** / **Blur**).
- **Decoupled Extensions Marketplace & Lightweight Plugin Runtime:** Manage the Deno runtime, bundled plugins, custom registries, and community marketplace plugins from **Extensions**—supporting npm packages, GitHub repositories, local folders, and ZIP archives, plus background update checks, parallel catalog scanning, and idle worker eviction.
- **Native Multi-Protocol & External BYOK API:** Native **OpenAI (Responses / Chat Completions)**, **Anthropic (Messages)**, and **Google Gemini** routing, plus an optional local **External API** (OpenAI / Anthropic compatible HTTP endpoints) so other local tools and scripts can share your configured providers.
- **Outbound Privacy Redaction:** Optional local privacy redaction under **System Settings** detects and replaces API keys, custom sensitive words, and personal data before requests leave your machine—supporting shape-preserving token vaulting, streaming response restoration, an optional local **AstrLink Guard** model, and plaintext-free audit logs inside call details.
- **Global Default Request Headers & Dynamic Presets:** Optional global HTTP header overrides under **System Settings → Default Request Headers** with built-in dynamic **Claude Code (`claude-cli`)** and **Codex** presets (auto-filling OS/arch/timezone/runtime fields and expanding per-session/per-request placeholders while protecting auth and `Content-Type` headers).
- **Client-Attributed Call Logs & Usage Insights:** Track cache hit rate, token usage, daily charts, activity heatmaps, and per-call history with explicit **Client attribution** (**Cursor**, **Codex**, **Claude Code**, **External API**, **Model Test**) alongside unified provider/plugin source badges and full request/response inspection.
- **Refined Desktop Experience:** Compact sidebar grouped by **Overview / Clients / Resources** with **System Settings** pinned at the bottom, **Follow System / Dark / Light** themes, `zh-CN` / `en-US` / `pt-BR` localization, an Easter-egg **Cursor Display Name** option (`Cursor` / `Grok Build` / `Cursor / Grok Build`) with adaptive sidebar width, silent autostart, and optional macOS Dock visibility.

![Unified providers and multi-client distribution](./images/en/providers.png)

| Client-Attributed Call Details | Extensions Marketplace |
| :---: | :---: |
| ![Call details with client filter](./images/en/calls.png) | ![Extensions marketplace](./images/en/extensions.png) |

## Download

Latest release: **`v2.0.7`** (see [GitHub Releases](https://github.com/chuzhongyun/crbyok/releases/latest) for all assets and [`SHA256SUMS.txt`](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.7/SHA256SUMS.txt)).

| Platform | Architecture / Distro | Format | Download |
| --- | --- | --- | --- |
| **macOS** | Apple Silicon (M1–M4) | Disk Image (`.dmg`) | [crbyok-2.0.7-macos-arm64.dmg](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.7/crbyok-2.0.7-macos-arm64.dmg) |
| **macOS** | Intel (x64) | Disk Image (`.dmg`) | [crbyok-2.0.7-macos-amd64.dmg](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.7/crbyok-2.0.7-macos-amd64.dmg) |
| **Windows** | x64 (Recommended) | Installer (`.exe`) | [CR.BYOK_2.0.7_x64-setup.exe](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.7/CR.BYOK_2.0.7_x64-setup.exe) |
| **Windows** | x64 (Portable) | Archive (`.zip`) | [crbyok-2.0.7-windows-amd64.zip](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.7/crbyok-2.0.7-windows-amd64.zip) |
| **Linux** | x64 Universal | `.AppImage` | [CR.BYOK_2.0.7_amd64.AppImage](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.7/CR.BYOK_2.0.7_amd64.AppImage) |
| **Linux** | Debian / Ubuntu (x64) | `.deb` | [CR.BYOK_2.0.7_amd64.deb](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.7/CR.BYOK_2.0.7_amd64.deb) |
| **Linux** | Fedora / RHEL (x64) | `.rpm` | [CR.BYOK-2.0.7-1.x86_64.rpm](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.7/CR.BYOK-2.0.7-1.x86_64.rpm) |

> On macOS, open the `.dmg` and drag `CR BYOK.app` into `Applications` (`.tar.gz` archives are also available on [GitHub Releases](https://github.com/chuzhongyun/crbyok/releases/latest)).

## Quick Start

1. Download the latest release for your OS from [GitHub Releases](https://github.com/chuzhongyun/crbyok/releases/latest) and launch **CR BYOK**.
2. Open **Providers & Models** in the sidebar, click **Add Provider** (or install a plugin provider from **Extensions**), enter your protocol, URL, and API key, choose target clients (**Cursor / Codex / Claude Code**), enable your models, and test connectivity.
3. Enable takeover for the clients you use:
   - **Cursor:** Open **Cursor → Takeover & Diagnostics**, trust the local CA certificate, enable takeover, **fully quit and restart Cursor**, and manually pick one of your configured models in a new chat.
   - **Codex:** Open **Codex**, pick a default model and reasoning effort, save, enable takeover, and run **Test Connectivity**.
   - **Claude Code:** Open **Claude Code**, map your default / Opus / Sonnet / Haiku model slots, save, enable takeover, and run **Test Connectivity**.

> [!TIP]
> After first setup or upgrading Cursor (Grok Build), fully restart the editor and start a new chat. Manually select your configured model rather than **Auto**.

## Protocol Guide

![Create a provider with native protocol and multi-client selection](./images/en/provider-create.png)

| Model Family | Recommended Protocol | Notes |
| --- | --- | --- |
| Claude series | **Anthropic** | Native Messages API; supports Claude Code `[1m]` long-context routing |
| GPT / OpenAI series | **OpenAI (Responses)** | Recommended for better prompt-cache retention and Codex native compatibility |
| Gemini series | **Gemini** | Native support for Google AI Studio and relays, including thinking & tool calling |
| Other models / relays | **OpenAI (Chat Completions)** | Works with most OpenAI-compatible gateways |

## Cursor TAB Completion, Storage & Official Accounts

- **TAB completion modes** (under **Cursor → Features**):
  - **Official Direct (recommended default):** Connects directly to the official TAB service for your signed-in account with no third-party relay.
  - **Public Service:** Built-in multi-node public pool with automatic failover; notifies once if unavailable so you can switch back to Direct anytime.
  - **Custom:** Point to your own self-hosted compatible TAB service (such as [`cursor-tab-server`](https://github.com/leookun/cursor-byok/tree/archive/v0.0.49/cursor-tab-server)).
- **Works alongside your official account:**
  - Sign in with your own Cursor account and freely mix official models with your configured models; **Auto** continues using official models.
  - Extensions, codebase indexing, and other native editor features continue to work normally.
- **Storage & Backup** (under **Cursor → Storage**): Manage disk quotas, auto-cleanup, pinned conversations, Markdown export, and secret-free portable archive backups covering both providers and plugins.

## Good to Know

- **Local-first privacy:** Configuration, history, and encrypted credentials stay on your machine; only your model requests go to the providers you configure, with optional outbound **Privacy Redaction** before anything leaves your computer.
- **Isolated per-client takeover:** Enabling or disabling takeover for **Cursor**, **Codex**, or **Claude Code** is completely independent and cleanly restores your original local settings when turned off.
- **Cursor auto-update control:** Toggle Cursor's automatic updates independently under **Cursor → Takeover & Diagnostics** without affecting proxy takeover.
- **Isolated 2.0 data directory:** 2.0 keeps its own data directory and never reads, modifies, or deletes legacy 1.x data.
- **Lightweight mode:** Available under **System Settings** to keep new sessions and logs in memory only (takes effect after restart).

## Local Development

Requires Rust, Node.js (npm), and Tauri 2 system prerequisites:

```bash
npm --prefix apps/desktop install
make dev-desktop      # Run the desktop app in development
make check            # Run checks and tests
make build-desktop    # Build desktop installers
```

## Credits & Original Author

- **Original Project & Author:** Special thanks to **[@leookun](https://github.com/leookun)**, creator of **[leookun/cursor-byok](https://github.com/leookun/cursor-byok)**. CR BYOK 2.0 continues and evolves the original project as a source-available project free for individual use, preserving original MIT license notices and author attribution for retained bundled plugins (`codex-auth` and `grok-auth` by `@leookun`; `antigravity-auth` by `@masudranaxpert`) in [NOTICE](./NOTICE).
- **Community Plugin Ecosystem:** Thanks to [magpie-community/plugins](https://github.com/magpie-community/plugins) for the community plugin ecosystem.

## Feedback & License

Issues and pull requests are welcome via [GitHub Issues](https://github.com/chuzhongyun/crbyok/issues) (please never share API keys or credentials).

Before contributing code or documentation, read the [contribution guide](./CONTRIBUTING.md) and [Contributor License Agreement (CLA)](./CLA.md). Contributors retain copyright and allow the Maintainer to commercialize, distribute under proprietary terms and sublicense their contributions. Confirm separately on each PR. Issue reports need no CLA.

The [CR BYOK Community License 1.0](./LICENSE) applies starting with the **first commit after** [`ac0903e`](https://github.com/chuzhongyun/crbyok/commit/ac0903e545d7e7ee5dc9760a1074cacd702cc839). Commit `ac0903e` (`v2.0.7`) and earlier versions retain their original terms. Releases `v2.0.6` and `v2.0.7` remain under [PolyForm Noncommercial 1.0.0](https://github.com/chuzhongyun/crbyok/blob/ac0903e545d7e7ee5dc9760a1074cacd702cc839/LICENSE). Releases through `v2.0.5` remain under MIT.

The community license permits free individual use, including employment and paid projects. Individuals sharing derivative versions noncommercially must keep the same license and provide corresponding source free of charge. Business operators may distribute unmodified official releases free of charge under the license conditions. They may not rebrand, repackage or bundle the software with promotions. Organizational deployment and commercial uses outside the license require separate written permission.

Note: The in-app announcements and promotions interface has existed since early versions of the project and was not added as part of this license change. Commercial promotions are currently not enabled, though the interface remains in place; whether dismissible promotional/sponsorship cards will be enabled in the future depends on ongoing maintenance needs, and will never affect core functionality or local privacy.

Upstream MIT notices for `leookun/cursor-byok` and bundled plugin attributions are preserved in [NOTICE](./NOTICE). Third-party plugins installed via the marketplace remain governed by their own respective licenses.
