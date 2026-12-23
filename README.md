<div align="center">

# CR BYOK 2.0

**Your coding tools, your own models.**

Set up your API keys locally, then choose which models to use in **Cursor / Grok Build**, **Codex**, and **Claude Code**.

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

Overview · Sample data · [Light](./images/overview-en.png) · [Dark](./images/overview-dark-en.png)

CR BYOK is a desktop app built on [cursor-byok](https://github.com/leookun/cursor-byok) by [@leookun](https://github.com/leookun). Keep working in your editor or terminal. CR BYOK receives requests locally and routes them to OpenAI, Anthropic, Google Gemini, a compatible endpoint, or a provider installed through a plugin.

> [!IMPORTANT]
> Your model provider may charge for requests, including connection tests. CR BYOK is an independent project and is not affiliated with or endorsed by Cursor / Grok Build, OpenAI, or Anthropic.

## Quick Start

1. **Choose your coding tool.** [Install CR BYOK](#download), select a client during setup, and confirm the disk quota. Cursor users can also set up Tab completion here.
2. **Add a provider and models.** In **Providers & Models**, choose a [protocol](#protocol-guide) and enter your endpoint and API key, or import your local Magpie configuration. Enable a model and choose which clients can use it.
3. **Connect and verify.** Review the settings on the client page and enable takeover. Codex and Claude Code have a **Test Connectivity** button. For Cursor, trust the local CA certificate before enabling takeover for the first time.

> [!TIP]
> After initial setup or a Cursor upgrade, fully quit and reopen Cursor. Start a new chat and select your configured model manually. **Auto** continues to use the official models.

## Supported tools

Each client has its own takeover switch. Turning it off restores that client’s original configuration.

| Tool | Supported clients | Integration | What you can configure |
| --- | --- | --- | --- |
| **Cursor / Grok Build** | Desktop on macOS, Windows, and Linux | Local HTTPS proxy and certificate | Automatic updates, Tab completion, commit model, and conversation backups |
| **Codex** | CLI, App, IDE extension | `~/.codex/config.toml` | Default model, reasoning effort (`low` to `max`), and model catalog sync |
| **Claude Code** | CLI, Desktop, IDE extension | `~/.claude/settings.json` | Default model, Opus / Sonnet / Haiku mappings, long context, and optional onboarding skip |

The [compatibility range](./protocols/cursor/compatibility.json) for Cursor / Grok Build is **`3.27.0` – `3.34.19`**. Use it as a guide. For other versions, run the self-test in **Takeover & Diagnostics** to check your installation.

## Product tour

All screenshots use sample data. Click an image for the full-size view. The desktop app supports English, Simplified Chinese, and Portuguese, and can follow your system theme.

### Investigate a failed request

Filter by status and model, then narrow the loaded calls by client. In the example below, selecting an HTTP 429 response shows the rate limit error beside the list. You can also inspect the request, response stream, and Cursor trace.

| Call history | Call details |
| :---: | :---: |
| ![Call history with client, status, model, and duration](./images/calls-en.png) | ![HTTP 429 request and provider error in the details pane](./images/call-details-en.png) |

### Choose models for each client

Filter providers by client to see model counts and enabled providers. Select a provider on the left and choose clients and models on the right. Test several models together or limit access to an individual model.

| Providers & Models | Model settings |
| :---: | :---: |
| ![Providers filtered by client](./images/providers-en.png) | ![Client access for Anthropic models](./images/provider-editor-en.png) |

### Check client settings

In **Cursor / Grok Build**, check the installed version, available models, and certificate status. Run the self-test if the connection fails.

![Cursor takeover and diagnostics](./images/harness-cursor-en.png)

In **Codex**, choose a default model and reasoning effort. Expand the connection details to find the config file and local gateway address. In **Claude Code**, map Opus, Sonnet, and Haiku individually or let them use the default model.

| Codex | Claude Code |
| :---: | :---: |
| ![Codex default model and reasoning effort](./images/harness-codex-en.png) | ![Claude Code model mappings](./images/harness-claude-code-en.png) |

### Manage plugins and paired phones

- **Plugin marketplace** lets you browse by source or installation status. You can also install from npm, GitHub, a local folder, or a ZIP archive.
- **Phone pairing** starts on your computer. Verify the safety code and choose which clients to share. Revoke a phone’s access from the desktop app at any time.

| Plugin marketplace | Phone pairing |
| :---: | :---: |
| ![Browse and install provider plugins](./images/plugin-marketplace-en.png) | ![Desktop pairing controls and client permissions](./images/remote-en.png) |

### Privacy and local data

CR BYOK stores API keys locally and uses them to authenticate with the selected provider. With outbound redaction enabled, it replaces detected secrets, private keys, database URLs, and custom terms in the request body before sending it. It restores the original values in replies. Enable auditing to see what matched, how often, and how many values were restored.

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

Desktop beta **`v2.0.9-beta.1`**

Latest public release: **`v2.0.8`** (see [GitHub Releases](https://github.com/chuzhongyun/crbyok/releases/latest) for all assets and [`SHA256SUMS.txt`](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.8/SHA256SUMS.txt)).

| Platform | Architecture / Distro | Format | Download |
| --- | --- | --- | --- |
| **macOS** | Apple Silicon (M1–M4) | Disk Image (`.dmg`) | [crbyok-2.0.8-macos-arm64.dmg](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.8/crbyok-2.0.8-macos-arm64.dmg) |
| **macOS** | Intel (x64) | Disk Image (`.dmg`) | [crbyok-2.0.8-macos-amd64.dmg](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.8/crbyok-2.0.8-macos-amd64.dmg) |
| **Windows** | x64 (Recommended) | Installer (`.exe`) | [CR.BYOK_2.0.8_x64-setup.exe](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.8/CR.BYOK_2.0.8_x64-setup.exe) |
| **Windows** | x64 (Portable) | Archive (`.zip`) | [crbyok-2.0.8-windows-amd64.zip](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.8/crbyok-2.0.8-windows-amd64.zip) |
| **Linux** | x64 Universal | `.AppImage` | [CR.BYOK_2.0.8_amd64.AppImage](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.8/CR.BYOK_2.0.8_amd64.AppImage) |
| **Linux** | Debian / Ubuntu (x64) | `.deb` | [CR.BYOK_2.0.8_amd64.deb](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.8/CR.BYOK_2.0.8_amd64.deb) |
| **Linux** | Fedora / RHEL (x64) | `.rpm` | [CR.BYOK-2.0.8-1.x86_64.rpm](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.8/CR.BYOK-2.0.8-1.x86_64.rpm) |

> On macOS, open the `.dmg` and drag `CR BYOK.app` into `Applications` (`.tar.gz` archives are also available on [GitHub Releases](https://github.com/chuzhongyun/crbyok/releases/latest)).

## Protocol Guide

![Create a provider with native protocol and multi-client selection](./images/provider-create-en.png)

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

- **Local-first privacy:** The desktop app manages model settings, history, and encrypted credentials locally. You can redact sensitive data before sending requests to your chosen provider.
- **Isolated per-client takeover:** Enabling or disabling takeover for **Cursor**, **Codex**, or **Claude Code** is completely independent and cleanly restores your original local settings when turned off.
- **Cursor auto-update control:** Toggle Cursor's automatic updates independently under **Cursor → Takeover & Diagnostics** without affecting proxy takeover.
- **Isolated 2.0 data directory:** 2.0 keeps its own data directory and never reads, modifies, or deletes legacy 1.x data.
- **Lightweight mode** takes effect after you restart CR BYOK. It keeps new conversations and call records in memory only. The desktop app still writes daily startup logs locally and keeps up to 15 files.
- **Diagnostic logs** are available under Settings → Advanced → Runtime mode and diagnostics. You can export runtime status and filtered startup events offline. Raw local logs may contain private information. Review the file list and processed note before confirming any upload. Leave out secrets and conversation text. On macOS and Windows, you can include recognized CR BYOK fault summaries from the past seven days. Original reports stay local. Confirmed reports go to `crbyok.cznova.com` for troubleshooting. The service rate-limits by network address and schedules deletion after 14 days. Share the eight-character code when requesting help.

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

Upstream MIT notices for `leookun/cursor-byok` and bundled plugin attributions are preserved in [NOTICE](./NOTICE). Third-party plugins installed via the marketplace remain governed by their own respective licenses.
