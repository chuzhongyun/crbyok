<div align="center">

<img src="./images/cr-byok.png" width="96" height="96" alt="CR BYOK">

# CR BYOK 2.0

Manage API keys locally and choose models for **Cursor / Grok Build**, **Codex**, **Claude Code**, and **Claude Desktop** independently.

macOS · Windows · Linux  ·  Source available · Free for individual use

[Website](https://crbyok.cznova.com/) · [Download](https://crbyok.cznova.com/download.html) · [Product tour](#product-tour) · [Quick start](#quick-start) · [Report an issue](https://github.com/chuzhongyun/crbyok/issues) · [简体中文](./README-CN.md)

[![Release](https://img.shields.io/github/v/release/chuzhongyun/crbyok?style=flat-square)](https://github.com/chuzhongyun/crbyok/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/chuzhongyun/crbyok/total?style=flat-square)](https://github.com/chuzhongyun/crbyok/releases)
[![License](https://img.shields.io/badge/license-CR%20BYOK%20Community%201.0-blue?style=flat-square)](./LICENSE)
[![Platforms](https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-lightgrey?style=flat-square)](https://github.com/chuzhongyun/crbyok/releases/latest)

</div>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="./images/overview-dark-en.png">
  <img src="./images/overview-en.png" alt="CR BYOK overview with request counts, token usage and a year of activity" width="100%">
</picture>

[Light overview](./images/overview-en.png) · [Dark overview](./images/overview-dark-en.png)

Filter by model and date to see call counts, token usage, and cache hit rate. In this example, one of the 162 calls in the past month failed. Open [Call history](#investigate-a-failed-request) to see why.

> These screenshots show the development build running in demo mode with sample data. The public release may have different features and layouts.

CR BYOK is a desktop app built on [cursor-byok](https://github.com/leookun/cursor-byok) by [@leookun](https://github.com/leookun). Keep working in your editor or terminal. CR BYOK receives requests locally and routes them to OpenAI, Anthropic, Google Gemini, a compatible endpoint, or a provider installed through a plugin.

> [!IMPORTANT]
> Your model provider may charge for requests, including connection tests. CR BYOK is an independent project and is not affiliated with or endorsed by Cursor / Grok Build, OpenAI, or Anthropic.

## Quick Start

1. **Choose your coding tool.** [Install CR BYOK](#download), select a client during setup, and confirm the disk quota. Cursor users can also set up Tab completion here.
2. **Add a provider and models.** In **Providers & Models**, choose a [protocol](#protocol-guide) and enter your endpoint and API key, or import your local Magpie configuration. Enable a model and choose which clients can use it.
3. **Connect and verify.** Review the settings on the client page and enable takeover. Codex and Claude Code have a **Test connection** button. For Cursor, trust the local CA certificate before enabling takeover for the first time.

> [!TIP]
> After initial setup or a Cursor upgrade, fully quit and reopen Cursor. Start a new chat and select your configured model manually. **Auto** still uses Cursor’s own service. You can [choose which official models appear](#cursor-model-visibility-and-agent-protocol).

## Supported tools

Each client has its own takeover switch. Turning it off restores that client’s original configuration.

| Tool | Supported clients | Integration | What you can configure |
| --- | --- | --- | --- |
| **Cursor / Grok Build** | Desktop on macOS, Windows, and Linux | Local HTTPS proxy and certificate | Official model visibility, Agent protocol, TAB completion, commit messages, code review |
| **Cursor CLI / Grok CLI** | `cursor-agent`, `grok` | A shell wrapper loads the proxy and CA for Cursor CLI. Grok CLI uses model routes in `~/.grok/config.toml` | Separate switches for each CLI |
| **Codex** | CLI, app, IDE extension | `~/.codex/config.toml` | Default model, reasoning effort, model catalog sync |
| **Claude Code** | CLI, IDE extension | `~/.claude/settings.json` | Default model, Opus / Sonnet / Haiku mappings, long context |
| **Claude Desktop** | Desktop app | Separate third-party profile (3P profile) | Model mappings, connection test, optional Chinese localization |

The app checks Cursor versions against the [live compatibility list](https://crbyok.cznova.com/config/protocols/cursor/compatibility.json) and uses the range bundled with the app when offline. After an upgrade, choose **Cursor → Takeover & Diagnostics → Run self-test** to check the local installation and certificate.

## Product tour

Click an image for the full-size view. The desktop app supports English, Simplified Chinese, and Portuguese, and can follow your system theme.

### Investigate a failed request

In **Call history**, filter by **Failed** and select a call to inspect the error. Here, the DeepSeek V3.2 request returned **HTTP 429** because the provider rate-limited it. Open the request or response stream for more detail.

| Call history | Call details |
| :---: | :---: |
| ![Call history with client, status, model, and duration](./images/calls-en.png) | ![HTTP 429 request and provider error in the details pane](./images/call-details-en.png) |

### Choose models for each client

In **Providers & Models**, filter by client, open a provider, and choose **Target Clients**. The Anthropic example shows Claude Sonnet 4 and Claude Opus 4 selected. You can also restrict an individual model to specific clients in its settings.

| Providers & Models | Model settings |
| :---: | :---: |
| ![Providers filtered by client](./images/providers-en.png) | ![Client access for Anthropic models](./images/provider-editor-en.png) |

### Cursor model visibility and Agent protocol

Under **Cursor → Takeover & Diagnostics**, set **Official Cursor models** to **Show all**, **Hide only Auto**, **Keep only Auto**, or **Hide all**. For example, if Auto is the only official option you use on a free account, choose **Keep only Auto**. **BYOK and plugin models are unaffected.** You can keep your current account. [View the four options](./images/cursor-models-en.png)

![Cursor diagnostics with Keep only Auto selected and HTTP/2 preferred](./images/harness-cursor-en.png)

**Cursor communication protocol** applies to Agent in both the standard IDE and Agents Window. CR BYOK prefers HTTP/2 by default and respects Cursor’s setting if you disabled HTTP/2 there. Turn the switch off to use HTTP/1.1.

Wait for active tasks to finish before switching. Restart Cursor, send a message in a new Agent chat, and return here to see the protocol used by the last request. If a local Agents Window bypasses the proxy, use the proxy launch option under **Restart Cursor**.

### Configure Codex and Claude

In **Codex**, choose a default model and reasoning effort. Expand the connection details to find the config file and local gateway address. In **Claude Code**, map Opus, Sonnet, and Haiku individually or let them use the default model. **Claude Desktop** has its own tab under **Claude**. Fully quit and reopen Claude Desktop after changing its takeover settings.

| Codex | Claude Code |
| :---: | :---: |
| ![Codex default model and reasoning effort](./images/harness-codex-en.png) | ![Claude Code model mappings](./images/harness-claude-code-en.png) |

### Manage plugins and paired phones

- **Plugin marketplace** lets you browse by source or installation status. You can also install from npm, GitHub, a local folder, or a ZIP archive.
- In **Remote control**, enable **Mobile app**, display the pairing QR code, scan it with your phone, and verify the safety code. When you enable remote access for Cursor, paired phones can read conversations, send messages, and browse workspace files.

| Plugin marketplace | Phone pairing |
| :---: | :---: |
| ![Browse and install provider plugins](./images/plugin-marketplace-en.png) | ![Desktop pairing controls and client permissions](./images/remote-en.png) |

### Check what was redacted

In **System settings → Privacy**, enable outbound redaction and choose whether to mask credentials, personal data, or custom terms. CR BYOK replaces matches locally before sending the request and restores placeholders that appear in the reply.

Enable **Record redaction audit log** to see counts by category in the **Privacy Redaction** tab of a call. In this example, CR BYOK masked nine values in the request and restored three in the reply.

| Redaction settings | Redaction audit |
| :---: | :---: |
| ![Sensitive data types, custom terms, and rules](./images/redaction-settings-en.png) | ![Redactions and restorations for a single request](./images/redaction-audit-en.png) |

<details>
<summary>More settings and advanced options</summary>

- **External API** exposes local OpenAI- and Anthropic-compatible endpoints so scripts and other tools can use your providers.
- **Default request headers** include Claude Code and Codex presets for system and session information. Provider-specific headers take precedence.
- **Providers and plugins** support custom icons, per-model reasoning settings, account quotas, and account masking.
- **Privacy redaction** can use the optional local AstrLink Guard model to help detect sensitive information.

</details>

## Download

Desktop beta **`v2.0.9-beta.3`**

> **About recent source updates**
>
> The `v2.0.9-beta.x` series is still in testing. Source updates are temporarily less frequent while we focus on fixing long-standing issues and running regression tests.

[All v2.0.9-beta.3 downloads](https://github.com/chuzhongyun/crbyok/releases/tag/v2.0.9-beta.3) · [SHA256SUMS.txt checksums](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.9-beta.3/SHA256SUMS.txt)

| Platform | Architecture / Distro | Format | Download |
| --- | --- | --- | --- |
| **macOS** | Apple Silicon (ARM64) | Disk Image (`.dmg`) | [crbyok-2.0.9-beta.3-macos-arm64.dmg](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.9-beta.3/crbyok-2.0.9-beta.3-macos-arm64.dmg) |
| **macOS** | Intel (x64) | Disk Image (`.dmg`) | [crbyok-2.0.9-beta.3-macos-amd64.dmg](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.9-beta.3/crbyok-2.0.9-beta.3-macos-amd64.dmg) |
| **Windows** | x64 (Recommended) | Installer (`.exe`) | [CR.BYOK_2.0.9-beta.3_x64-setup.exe](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.9-beta.3/CR.BYOK_2.0.9-beta.3_x64-setup.exe) |
| **Windows** | x64 (Portable) | Archive (`.zip`) | [crbyok-2.0.9-beta.3-windows-amd64.zip](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.9-beta.3/crbyok-2.0.9-beta.3-windows-amd64.zip) |
| **iOS** | iOS 14.0+ (ARM64) | Remote control app (unsigned IPA) | [crbyok-2.0.9-beta.3-ios-arm64-unsigned.ipa](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.9-beta.3/crbyok-2.0.9-beta.3-ios-arm64-unsigned.ipa) |

> **Linux** packages are available in [v2.0.7](https://github.com/chuzhongyun/crbyok/releases/tag/v2.0.7). This beta covers Windows, macOS, and the iOS companion app.

> On macOS, open the `.dmg` and drag `CR BYOK.app` into `Applications` (`.tar.gz` archives are also available on [GitHub Releases](https://github.com/chuzhongyun/crbyok/releases/tag/v2.0.9-beta.3)).

> **iOS** — Sign and install the IPA with AltStore, SideStore, or Sideloadly. On the desktop, open **Remote control**, enable **Mobile app**, and scan the pairing QR code with your phone. Check the safety code on both devices before confirming.

## Protocol Guide

![Create a provider with native protocol and multi-client selection](./images/provider-create-en.png)

| Model Family | Recommended Protocol | Notes |
| --- | --- | --- |
| Claude series | **Anthropic** | Native Messages API; supports Claude Code `[1m]` long-context routing |
| GPT / OpenAI series | **OpenAI (Responses)** | Recommended for better prompt-cache retention and Codex native compatibility |
| Gemini series | **Gemini** | Native support for Google AI Studio and relays, including thinking & tool calling |
| Other models / relays | **OpenAI (Chat Completions)** | Works with most OpenAI-compatible gateways |

## Cursor features

Open **Cursor → Features** to set up each task separately.

- **TAB completion** uses Cursor’s service directly by default. Choose **Use public service** for the shared service or **Custom** for a self-hosted endpoint such as [cursor-tab-server](https://github.com/leookun/cursor-byok/tree/archive/v0.0.49/cursor-tab-server).
- **Git commit messages** can use a dedicated model. Choose **Direct** to keep Cursor’s default behavior.
- **Agent Review** reviews code. **Auto-Review** decides whether to approve shell commands and file writes. A failed or timed-out decision requires manual approval.
- **Agent image generation** starts after you confirm in chat and may incur charges.

![Cursor settings for TAB, commit messages, code review, automatic approvals, and image generation](./images/cursor-features-en.png)

## Storage and migration

Go to **System settings → Storage** to check disk usage, change the runtime quota, and configure automatic cleanup. Cleanup skips pinned conversations and conversations that are still running.

To move to another computer, export just your models and settings or include conversations and attachments in a full portable archive. Saved API keys and passwords are excluded, so enter them again after import. You can also export individual conversations as Markdown.

![Storage quota, cleanup controls, and portable archive options](./images/storage-en.png)

## Good to Know

- **Local-first privacy:** The desktop app manages model settings, history, and encrypted credentials locally. You can redact sensitive data before sending requests to your chosen provider.
- **Isolated per-client takeover:** Enabling or disabling takeover for **Cursor**, **Codex**, or **Claude Code** is completely independent and cleanly restores your original local settings when turned off.
- **Cursor auto-update control:** Toggle Cursor's automatic updates independently under **Cursor → Takeover & Diagnostics** without affecting proxy takeover.
- **Isolated 2.0 data directory:** 2.0 keeps its own data directory and never reads, modifies, or deletes legacy 1.x data.
- **Lightweight mode** takes effect after you restart CR BYOK. It keeps new conversations and call records in memory only. The desktop app still writes daily startup logs locally and keeps up to 15 files.
- **Diagnostic logs** are available under System settings → Advanced → Runtime mode and diagnostics. You can export runtime status and filtered startup events offline. Raw local logs may contain private information. Review the file list and processed note before confirming any upload. Leave out secrets and conversation text. On macOS and Windows, you can include recognized CR BYOK fault summaries from the past seven days. Original reports stay local. Confirmed reports go to `crbyok.cznova.com` for troubleshooting. The service rate-limits by network address and schedules deletion after 14 days. Share the eight-character code when requesting help.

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
- **Claude Desktop Chinese Localization:** Thanks to [javaht/claude-desktop-zh-cn](https://github.com/javaht/claude-desktop-zh-cn) for the optional Chinese localization pack downloaded on demand when triggered by the user.

## A Note from the Developer

If you’ve looked through the commit history, you’ll have noticed I’ve been pretty busy. I even managed to change the license twice.

We went from MIT to PolyForm Noncommercial to the current Community License, all in less than a month.

The README used to say I was committed to keeping the project free, open source and noncommercial. I wrote that line. I’m also the one who took it out.

When I picked up the project, my reasons were pretty simple. I needed a tool like this, and the original author had put development on hold. I figured I’d keep fixing it and share it with anyone else who needed it.

Then the features, the bugs and the hours all started adding up. And I realized I wasn’t quite as selfless as I’d thought.

It started to bother me that someone could take something I’d spent all that time tinkering with, change the name, swap out the logo and sell it as their own.

You might ask, “You benefited from the original author’s decision to use MIT. Why won’t you give the next person the same freedom?”

Well… that’s a pretty good question.

I’ve asked myself that a lot. I still don’t have an answer that entirely convinces me.

We’re all a little selfish. Me too.

I want you to be able to pick your own models, API providers and plugins, poke around the source to see if anything looks fishy, change things to suit you and use it at work or to make a living freelancing.

As for the app itself, I’d like to leave myself the option of making some money from it someday.

Will I run ads, take sponsorships or try other kinds of commercial partnerships?

I don’t know.

Come to think of it, I haven’t landed a single ad yet and I’m already worried about selling out.

I used to be pretty sure I’d never take this project commercial. These days I’m a little more careful about making promises on behalf of my future self. I’ve already had to edit the README once.

As a user, I’ve seen plenty of apps I loved turn into something I didn’t much like, one update at a time.

I used to wonder what happened to the people making them.

And here I am, coming up with all sorts of reasons for changing the license. Funny how that works.

So while I still have the time and the itch to tinker, and before I change too much myself, I’ll try to add a few more features, fix a few more bugs and write a bit more documentation. I’d like to leave you with as much useful stuff as I can.

Maybe one day I’ll make the kind of decision that used to annoy me as a user. Or maybe I’ll just get too lazy to keep this up. At least you can stick with a version you like or fork it and keep tinkering within the terms of that version’s license.

Changing my mind later won’t take away the rights you got with an earlier release.

That’s how I got to pick up this project in the first place.

Listen to me going on about all this. You’d think I was expecting this thing to get huge and make a fortune.

Maybe one day Cursor will get all this working out of the box and I can happily uninstall CR BYOK.

I think I’d actually be pretty pleased. All I wanted in the first place was to write code with the models I like.

As for what I’ll be like by then, I’ll let future me answer that one.

**If you ever catch me changing my tune, feel free to pull up these words and ask me if I remember what I said back then.**

Finally, thanks to [@leookun](https://github.com/leookun) for sharing the original project, and to everyone who uses CR BYOK, sends feedback or helps make it better.

I hope this little tool lets you spend less time fiddling with your setup and more time writing the code you actually want to write.

## Feedback & License

Issues and pull requests are welcome via [GitHub Issues](https://github.com/chuzhongyun/crbyok/issues) (please never share API keys or credentials).

Before contributing code or documentation, read the [contribution guide](./CONTRIBUTING.md) and [Contributor License Agreement (CLA)](./CLA.md). Contributors retain copyright and allow the Maintainer to commercialize, distribute under proprietary terms and sublicense their contributions. Confirm separately on each PR. Issue reports need no CLA.

The current repository uses the [CR BYOK Community License 1.0](./LICENSE). Individual use is free, including employment and paid projects. Individuals sharing derivative versions noncommercially must keep the same license and provide corresponding source free of charge. Business operators may distribute unmodified official releases free of charge under the license conditions. Rebranding, repackaging and promotional bundles are prohibited. Organizational deployment and commercial uses outside the license require separate written permission.

Existing releases retain their original terms. Releases through `v2.0.5` remain under MIT. Later releases issued under PolyForm Noncommercial 1.0.0 remain under that license.

Note: The in-app announcements and promotions interface has existed since early versions of the project and was not added as part of this license change. Commercial promotions are currently not enabled, though the interface remains in place; whether dismissible promotional/sponsorship cards will be enabled in the future depends on ongoing maintenance needs, and will never affect core functionality or local privacy.

Upstream MIT notices for `leookun/cursor-byok` and bundled plugin attributions are preserved in [NOTICE](./NOTICE). Third-party plugins installed via the marketplace and optional localization packs downloaded on demand from `javaht/claude-desktop-zh-cn` remain governed by their own respective licenses.
