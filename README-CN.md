<div align="center">

<img src="./apps/desktop/src-tauri/icons/128x128.png" width="96" height="96" alt="CR BYOK">

# CR BYOK 2.0

**官网 [crbyok.cznova.com](https://crbyok.cznova.com/)**

在 **Cursor / Grok Build**、**Codex**、**Claude Code** 和 **Claude Desktop** 中使用自己的 API 密钥或插件账号。可为每个客户端单独选模型，也可以让多个客户端共用一个路由组，在遇到限流时自动切换模型。

macOS · Windows · Linux　｜　源码公开 · 个人使用免费

[下载桌面端](https://crbyok.cznova.com/download.html) · [桌面预览](#桌面预览) · [快速开始](#快速开始) · [提交问题](https://github.com/chuzhongyun/crbyok/issues) · [English](./README.md)

[![Release](https://img.shields.io/github/v/release/chuzhongyun/crbyok?style=flat-square)](https://github.com/chuzhongyun/crbyok/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/chuzhongyun/crbyok/total?style=flat-square)](https://github.com/chuzhongyun/crbyok/releases)
[![License](https://img.shields.io/badge/license-CR%20BYOK%20Community%201.0-blue?style=flat-square)](./LICENSE)
[![Platforms](https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-lightgrey?style=flat-square)](https://github.com/chuzhongyun/crbyok/releases/latest)

</div>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="./images/overview-dark-zh.png">
  <img src="./images/overview-zh.png" alt="CR BYOK 用量概览，展示调用次数、缓存命中率、Token 趋势与年度活跃日历" width="100%">
</picture>

[浅色概览](./images/overview-zh.png) · [深色概览](./images/overview-dark-zh.png)

在「用量统计」按日期和模型查看调用次数、Token 用量和缓存命中率。图中 162 次调用有 1 次失败，但用户的请求最终成功了。在[调用记录](#排查调用失败)中可以看到哪个模型接手了这次请求。

> 截图来自当前开发版 Demo，使用示例数据。公开安装包的界面和功能可能有所不同。

CR BYOK 是一款本地桌面应用，基于 [@leookun](https://github.com/leookun) 的 [cursor-byok](https://github.com/leookun/cursor-byok) 继续开发。开启接管后，你仍在原来的编辑器或终端里提问。CR BYOK 在本机接收请求，按配置转发到 OpenAI、Anthropic、Google Gemini、兼容中转或插件提供的模型服务。

常用操作 · [查看接管状态](#首页与个性化) · [排查模型不显示](#为不同客户端分配模型) · [恢复误操作](#发现新模型与恢复误操作) · [接入本机脚本](#让本机脚本调用模型)

> [!IMPORTANT]
> 模型服务商可能按用量收费，测试连通性也可能产生费用。CR BYOK 是独立项目，与 Cursor / Grok Build、OpenAI 和 Anthropic 官方无关联，亦未获得其认可。

## 快速开始

1. **选择客户端。** [安装 CR BYOK](#下载安装) 后，在首次引导中勾选一个或多个客户端。「智能引导」会跳过已有的配置，「逐步引导」可展开详细说明，「快速配置」可在同一页完成设置。选好后点「开始配置」。
2. **连接模型来源。** 可复用「已有配置」，或选「填写 API Key」，输入供应商名称、[协议](#协议选择参考)、地址和密钥。点「获取模型」，核对勾选项后点「保存供应商和已选模型」。用插件账号时，选「登录账号」，按提示安装插件并授权。
3. **选择模型并确认接管。** 选择这些客户端都能使用的模型或路由组，按需测试。首次接管 Cursor 需按提示信任本地 CA 证书。核对配置后点「确认并应用」。Codex 和 Claude 使用所选的第一个模型作为默认值，Cursor 在客户端内选模型。
4. **发送一条消息验证。** 在刚接入的客户端发消息，回到引导页查看是否显示「验证成功」。若仍显示「等待真实调用」，点「检查配置」，核对客户端和所选模型。

配置到一半可点「稍后继续」，从首页恢复进度。要接入其他工具，点侧栏的「添加客户端」。也可从「个性化 → 操作偏好」重新运行配置引导。

| 配置引导 | 首页 |
| :---: | :---: |
| ![同时选择 Codex 和 Claude Code，并使用智能引导](./images/setup-zh.png) | ![首页显示客户端接管状态、今日用量和最近调用](./images/home-zh.png) |

> [!TIP]
> 首次配置或升级 Cursor 后，请完全退出再重新打开 Cursor，新建对话并手动选择已配置的模型。**Auto** 仍走 Cursor 官方服务。想精简下拉列表，可以[调整官方模型的显示范围](#cursor-模型列表与通信协议)。

## 支持的工具

各客户端的接管开关互相独立。关闭某个开关时，CR BYOK 会还原该客户端原有的配置。

| 工具 | 支持范围 | 接入方式 | 可单独配置 |
| --- | --- | --- | --- |
| **Cursor / Grok Build** | macOS、Windows、Linux 桌面端 | 本地 HTTPS 代理和证书 | 官方模型显示范围、Agent 通信协议、TAB 补全、提交信息、代码审查 |
| **Cursor CLI / Grok CLI** | `cursor-agent`、`grok` | 前者通过 Shell 包装命令加载代理和证书，后者在 `~/.grok/config.toml` 中配置模型路由 | 两个命令行工具可分别开启接管 |
| **Codex** | CLI、App、IDE 扩展 | `~/.codex/config.toml` | 默认模型、推理强度、模型列表同步 |
| **Claude Code** | CLI、IDE 扩展 | `~/.claude/settings.json` | 默认模型、Opus / Sonnet / Haiku 映射、长上下文 |
| **Claude Desktop** | 桌面端 | 独立的第三方配置（3P profile） | 模型映射、连通性测试、可选中文语言包 |

Cursor 的版本范围随[在线兼容配置](https://crbyok.cznova.com/config/protocols/cursor/compatibility.json)更新。仓库中的[内置范围](./protocols/cursor/compatibility.json)用于离线回退。升级后可在「Cursor → 诊断」点击「运行自检」，检查本机版本和证书。

## 桌面预览

点击截图可查看原图。桌面端支持简体中文、英文和葡萄牙语，可跟随系统切换深浅主题。

### 首页与个性化

首页列出各客户端的接管状态和最近使用的模型。点「最近调用」中的模型名可直接查看详情。点「自定义首页」可以调整显示的内容和顺序。

在「个性化 → 导航」可调整侧栏顺序、隐藏不常用的入口，或让应用启动时回到上次页面。编辑供应商时，可在「浮层」和「并排编辑」之间切换。找不到入口时，用侧栏顶部的「找功能」搜索关键词。

### 排查调用失败

「调用记录」可按客户端、状态或模型筛选。选「按会话」回看同一对话，选「按请求」展开一次请求中的多轮调用，选「按尝试」逐条查看实际调用的模型、耗时和状态。

图中 **Daily Coding** 的两条记录属于同一次请求。DeepSeek V3.2 在 812 毫秒后返回 **HTTP 429**，随后 Claude Sonnet 4 用 1.63 秒完成请求。点开失败记录，可以同时查看供应商报错和整次路由的结果。

| 调用记录 | 调用详情 |
| :---: | :---: |
| ![调用记录先显示组名，再显示实际模型](./images/calls-zh.png) | ![DeepSeek 限流及后续成功的路由结果](./images/call-details-zh.png) |

### 让多个模型共用一个入口

在「路由组 → 新建组」中添加供应商或插件提供的模型，选择策略和允许使用的客户端。保存并启用后，在客户端选择组名即可。也可以打开单个模型，点「加入路由组」。

示例中的 **Daily Coding** 按顺序尝试 DeepSeek V3.2、Claude Sonnet 4 和插件中的 GPT-5.2。第二个模型成功后，第三个无需调用。打开成功记录，在「调用信息 → 路由结果」里可核对每次尝试的来源、状态和耗时。

| 路由组与成员顺序 | 实际模型与尝试过程 |
| :---: | :---: |
| ![Daily Coding 包含普通供应商和插件模型](./images/routing-groups-zh.png) | ![DeepSeek 被限流后由 Claude Sonnet 4 完成请求](./images/route-details-zh.png) |

### 为不同客户端分配模型

在「供应商与账号」中打开供应商，进入「模型管理」选择要启用的模型。示例中 Anthropic 启用了 Claude Sonnet 4 和 Claude Opus 4。已有本机 Magpie 配置时，也可以从「添加供应商」导入。

| 供应商 | 模型管理 |
| :---: | :---: |
| ![接口供应商和插件供应商列表](./images/providers-zh.png) | ![Anthropic 的已选模型及批量测试入口](./images/provider-editor-zh.png) |

在侧栏打开「模型管理」，可按客户端、用途和状态筛选。默认使用自动布局，也可切换为「分组列表」「顶部分类」或图中的「左侧目录」。选中供应商后，点模型旁的「编辑」调整开放范围。

**客户端里看不到模型？** 先选目标客户端，再把「全部状态」切换为「检查未显示原因」。在「Cursor → 模型」中，关闭「显示」只会隐藏列表项，关闭「使用」还会影响已有对话和路由组。

| 按供应商查看模型 | 在 Cursor 中查看路由组 |
| :---: | :---: |
| ![模型页按供应商分栏，当前选中 OpenAI](./images/models-zh.png) | ![Cursor 模型页单独列出路由组](./images/cursor-models-zh.png) |

### 发现新模型与恢复误操作

「模型管理 → 新模型」列出供应商新提供的模型。选定供应商后，可选择「提醒我」「自动添加」或「不提醒」。只想试用其中几个时，勾选后点「添加」即可。也可以按关键词或前缀设置忽略规则。

下图只忽略了 Anthropic 的 `anthropic-preview`，已启用的模型保持不变。若想改回去，可从「已忽略」中单独恢复这个模型，或在「操作历史」中点「预览恢复」，核对后恢复整批操作前的忽略列表和规则。

| 新模型与忽略选项 | 操作历史中的恢复预览 |
| :---: | :---: |
| ![勾选 anthropic-preview，仅忽略所选模型](./images/discovery-zh.png) | ![预览恢复本次操作前的忽略列表和规则](./images/history-zh.png) |

误删供应商、模型或路由组时，先查看「回收站」。恢复的供应商默认停用，需要重新填写地址、密钥和请求头。「操作历史」中标为「仅保留记录」的条目无法撤销。可在「个性化 → 操作偏好」分别设置操作历史、回收站和撤销快照的保留天数。

### Cursor 模型列表与通信协议

「Cursor → 概览」显示接管状态、客户端版本和本地证书状态。在「Cursor 官方模型」中可以选择全部显示、仅隐藏 Auto、仅保留 Auto 或全部隐藏。这个设置只影响官方选项，BYOK 和插件模型仍然可用。

![Cursor 概览中的代理、证书、官方模型显示范围及命令行工具接管](./images/harness-cursor-zh.png)

在「Cursor → 诊断」调整 **Cursor 通信协议**，适用于普通 IDE 和 Agents Window 中的 Agent。默认优先使用 HTTP/2，若 Cursor 已禁用 HTTP/2，则保留该设置。关闭开关即可使用 HTTP/1.1。

等当前任务结束后再切换协议。重启 Cursor，新建 Agent 对话并发送一条消息，回到这里查看最近一次请求实际使用的协议。如果本机 Agents Window 没有走代理，可在「重启 Cursor」中选择通过本地代理启动。

### 配置 Codex 和 Claude

在「Codex」选择默认模型和推理强度，展开「配置文件与本机网关」可查看对应路径和地址。在「Claude Code」中可分别指定 Opus、Sonnet 和 Haiku，也可以让它们跟随默认模型。

| Codex | Claude Code |
| :---: | :---: |
| ![设置 Codex 默认模型和推理强度](./images/harness-codex-zh.png) | ![为 Claude Code 分配不同模型](./images/harness-claude-code-zh.png) |

「Claude Desktop」有独立的模型映射，更改接管配置后需完全退出并重新打开 Claude Desktop。已安装汉化包时，点「检查更新」会先比较版本，有新版时才提示安装。

![Claude Desktop 模型映射、已安装的语言包版本和检查更新入口](./images/harness-claude-desktop-zh.png)


### 管理插件和手机配对

- 在「插件管理 → 插件市场」直接切换「随包附带」「自有源」和「社区插件」，或从 npm、GitHub、本机目录或 ZIP 包安装。
- 在「远程控制 → 设备与配对」开启手机 App，扫码并核对安全码。在「客户端权限」选择开放的客户端。配对后可查看连接方式和延迟，也可随时撤销配对。

| 插件市场 | 手机远控 |
| :---: | :---: |
| ![插件市场的来源分类与安装入口](./images/plugin-marketplace-zh.png) | ![已配对的示例手机、局域网直连状态与撤销入口](./images/remote-zh.png) |

### 核对隐私脱敏结果

在「设置 → 隐私与脱敏」开启出站隐私脱敏，按需选择密钥与凭据、个人数据或自定义敏感词。CR BYOK 在本机替换请求正文中识别出的内容，收到回复时还原其中的占位符。

开启「记录脱敏审计日志」后，可在「调用详情 → 隐私脱敏」核对每类数据的处理次数。示例请求共脱敏 9 处，回复中还原了 3 处。

| 隐私脱敏 | 脱敏审计 |
| :---: | :---: |
| ![设置敏感信息类型、自定义词和处理规则](./images/redaction-settings-zh.png) | ![单次调用的脱敏命中和还原结果](./images/redaction-audit-zh.png) |

### 让本机脚本调用模型

在侧栏打开「API 服务」，设置独立的 API 密钥，开启「外部 API」并保存。将页面显示的「基础地址」和这把密钥填入本机工具，即可调用已配置的模型，包括插件模型。网关支持 OpenAI 的 Chat Completions、Responses 和 Anthropic 的 Messages 接口。需要更改监听端口时，点「端口设置」。

<details>
<summary>更多设置与高级用法</summary>

- **默认请求头** 提供 Claude Code 与 Codex 动态预设，可填入系统和会话信息。供应商自定义请求头优先。
- **供应商与插件** 支持自定义图标、按模型调整推理参数、查看多账号额度和设置账号打码方式。
- **隐私脱敏** 可选用本地 AstrLink Guard 模型辅助识别敏感信息。

</details>

## 下载安装

桌面测试版 **`v2.0.9-beta.5`**

> **关于恢复源码同步**
>
> 从 **`v2.0.9-beta.4`** 开始，我们将恢复在 GitHub 上同步 CR BYOK 的源码。
>
> `v2.0.7` 发布后，我们暂停了源码同步，原本打算等远程控制功能完善后再随 `v2.1.0` 一起公开。这次提前恢复同步，是希望大家能在功能还处于开发阶段时就参与进来。
>
> 欢迎提交 Pull Request，一起完善远程控制功能。也欢迎在 [GitHub Issues](https://github.com/chuzhongyun/crbyok/issues) 分享你对 CR BYOK 未来发展方向的想法。

[查看 v2.0.9-beta.5 全部安装包](https://github.com/chuzhongyun/crbyok/releases/tag/v2.0.9-beta.5) · [SHA256SUMS.txt 校验和](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.9-beta.5/SHA256SUMS.txt)

| 平台 | 架构 / 发行版 | 安装包 | 下载链接 |
| --- | --- | --- | --- |
| **macOS** | Apple Silicon（ARM64） | 磁盘映像（`.dmg`） | [crbyok-2.0.9-beta.5-macos-arm64.dmg](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.9-beta.5/crbyok-2.0.9-beta.5-macos-arm64.dmg) |
| **macOS** | Intel（x64） | 磁盘映像（`.dmg`） | [crbyok-2.0.9-beta.5-macos-amd64.dmg](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.9-beta.5/crbyok-2.0.9-beta.5-macos-amd64.dmg) |
| **Windows** | x64（推荐） | 安装向导（`.exe`） | [CR.BYOK_2.0.9-beta.5_x64-setup.exe](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.9-beta.5/CR.BYOK_2.0.9-beta.5_x64-setup.exe) |
| **Windows** | x64（便携版） | 免安装压缩包（`.zip`） | [crbyok-2.0.9-beta.5-windows-amd64.zip](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.9-beta.5/crbyok-2.0.9-beta.5-windows-amd64.zip) |
| **Linux** | x64 通用 | `.AppImage` | [CR.BYOK_2.0.9-beta.5_amd64.AppImage](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.9-beta.5/CR.BYOK_2.0.9-beta.5_amd64.AppImage) |
| **Linux** | Debian / Ubuntu（x64） | `.deb` | [CR.BYOK_2.0.9-beta.5_amd64.deb](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.9-beta.5/CR.BYOK_2.0.9-beta.5_amd64.deb) |
| **Linux** | Fedora / RHEL（x64） | `.rpm` | [CR.BYOK-2.0.9-beta.5-1.x86_64.rpm](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.9-beta.5/CR.BYOK-2.0.9-beta.5-1.x86_64.rpm) |
| **iOS** | iOS 14.0+（ARM64） | 手机远控端（未签名 IPA） | [crbyok-2.0.9-beta.3-ios-arm64-unsigned.ipa](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.9-beta.3/crbyok-2.0.9-beta.3-ios-arm64-unsigned.ipa) |

> **iOS 版本说明**　手机远控端自 `v2.0.9-beta.1` 以来没有功能更新，目前沿用 `v2.0.9-beta.3` 发布的 IPA。**已安装的用户无需重复下载安装。**

> macOS 打开 `.dmg` 后将 `CR BYOK.app` 拖入「应用程序」目录即可运行（[GitHub Releases](https://github.com/chuzhongyun/crbyok/releases/tag/v2.0.9-beta.5) 同时提供 `.tar.gz` 压缩包）。

> **iOS 首次安装**　下载 IPA 后，使用 AltStore、SideStore 或 Sideloadly 签名并安装。在桌面端打开「远程控制」，启用手机 App，再用手机扫码配对。详见[手机端说明](./apps/mobile/README.md)。

## 协议选择参考

![新建供应商与原生协议及多客户端分发配置](./images/provider-create-zh.png)

| 模型系列 | 建议协议类型 | 说明 |
| --- | --- | --- |
| Claude 系列 | **Anthropic** | 使用 Messages 接口；支持 Claude Code `[1m]` 长上下文路由 |
| GPT / OpenAI 系列 | **OpenAI（Responses）** | 优先推荐，更好保留提示词缓存并原生契合 Codex |
| Gemini 系列 | **Gemini** | 原生适配 Google AI Studio 及兼容中转，支持思考与工具调用 |
| 其他模型 / 通用中转 | **OpenAI（Chat Completions）** | 适用于多数 OpenAI 兼容聚合站 |

## Cursor 功能配置

在「Cursor → 功能」中，可以为不同任务单独选择模型。

- **TAB 补全**默认直连官方服务。也可选择「使用公益服务」，或选择「自定义」并填写自建服务地址，例如 [cursor-tab-server](https://github.com/leookun/cursor-byok/tree/archive/v0.0.49/cursor-tab-server)。
- **Git 提交信息**可以指定生成模型，选择「直连」沿用 Cursor 默认行为。
- **Agent Review** 负责代码审查。**Auto-Review** 在执行命令或写入文件前判断是否自动批准，判断失败或超时会转为手动审批。
- **Agent 生图**需要在对话中确认后才会开始，可能产生费用。

![Cursor 的 TAB、提交信息、代码审查、自动审批与图片生成设置](./images/cursor-features-zh.png)

## 存储与迁移

打开「设置 → 存储与数据」查看磁盘占用、调整运行时配额和设置自动清理。自动清理过期对话时会跳过已置顶和正在运行的对话。

换电脑时，可以只导出模型和配置，也可以导出包含对话与附件的完整便携归档。归档不包含已保存的 API 密钥或密码，导入后需要重新填写。单个对话也可导出为 Markdown。

![设置中的存储占用、运行时配额和清理选项](./images/storage-zh.png)

## 使用说明

- **本机优先与隐私保护**：桌面端在本机管理模型配置、会话历史和加密凭据。模型请求会发往你选择的服务商，可在发出前启用**隐私脱敏**。
- **独立接管** Cursor、Codex、Claude Code 和 Claude Desktop 的接管开关互相独立，关闭后各自恢复原配置。
- **Cursor 自动更新控制**：可在 **Cursor → 概览** 中独立一键开关 Cursor 自动更新，不随代理接管状态重置。
- **独立目录互不干扰**：2.0 使用独立的应用数据目录，不会读取、修改或删除旧版 1.x 的历史数据。
- **轻量模式**在重启后生效。新对话和调用记录只存内存，桌面启动日志仍按天写入本机，最多保留 15 个文件。
- **诊断日志**位于「设置 → 运行与诊断」。可在本机导出运行状态和筛选后的启动日志。原始日志可能含私人信息，请勿公开分享。上传前请核对文件清单和处理后的备注，勿填写密钥或对话内容。macOS 和 Windows 可选附带最近 7 天内可识别的 CR BYOK 故障摘要，原始报告留在本机。只有确认后才发送至 `crbyok.cznova.com` 排障，服务按网络地址限流，报告保留 14 天并定时清理。反馈问题时提供返回的 8 位诊断码即可。

## 本地开发

需要已安装 Rust、Node.js（npm）与 Tauri 2 系统构建依赖：

```bash
npm --prefix apps/desktop install
make dev-desktop      # 启动本地开发桌面端
make check            # 运行代码检查与测试
make build-desktop    # 构建桌面安装包
```

## 致谢与原作者声明

- **原项目与原作者**：特别感谢 **[@leookun](https://github.com/leookun)** 创立并开源 **[leookun/cursor-byok](https://github.com/leookun/cursor-byok)**。本项目基于原仓库的核心思路与基础进行 2.0 演进与持续维护（源码公开 · 个人使用免费），并在 [NOTICE](./NOTICE) 中完整保留上游 MIT 许可声明及随包附带插件的原作者署名（`codex-auth`、`grok-auth`：`@leookun`；`antigravity-auth`：`@masudranaxpert`）。
- **社区插件生态**：感谢 [magpie-community/plugins](https://github.com/magpie-community/plugins) 提供的社区插件生态支持。
- **Claude Desktop 汉化包**：感谢 [javaht/claude-desktop-zh-cn](https://github.com/javaht/claude-desktop-zh-cn) 提供的中文语言包，供用户在桌面端按需下载使用。

## 开发者碎碎念

如果你翻过这个仓库的提交记录，可能会发现，这个项目更新得挺勤快的，连许可证都换了两次（笑）。

从最初的 MIT，到 PolyForm Noncommercial，再到现在的社区许可证，前后甚至不到一个月。

以前 README 里有一句「坚持免费开源、非商业化」，是我自己写的，后来也是我自己删的。

最初接手这个项目的时候，想法其实很简单。自己需要这么个工具，原作者又暂停维护了，那就自己接着修，顺便分享给有同样需求的人。

后来做着做着，功能越加越多，坑越填越多，花的时间也越来越多。然后我发现，自己好像没有想象中那么无私。

我开始有点介意别人把我折腾了这么久的东西，换个名字、改个 Logo，就拿去当自己的产品卖。

当然，你可能会问，自己享受了上游 MIT 许可证带来的好处，怎么到了自己这里就不愿意了？

嗯……这个问题确实问得挺好的。

我自己也想过很多次，暂时还没想出一个能完全说服自己的答案。

人多少都有点私心，我也一样。

我希望大家能自由选择自己喜欢的模型、API 供应商和插件，能查看源码、检查有没有什么奇怪的东西，能按照自己的需求修改，也能拿它上班、接单、赚钱。

至于这个软件本身，我还是想给自己留一点以后商业化的可能。

以后会不会接广告、接受赞助，或者搞点其他商业合作？

不知道。

仔细想想，我连广告都还没接到，就已经开始担心自己以后会不会变质了（笑）。

以前的我可能会很坚定地说，这个项目永远不会商业化。现在想想，还是别这么早替以后的自己把话说死了，毕竟 README 已经改过一次了。

作为用户，我也遇到过不少原本很好用的软件，更新着更新着，就慢慢变成了自己不喜欢的样子。

以前总觉得这些开发者怎么就变了。

现在自己也开始给更换许可证找各种理由了，想想还挺有意思的。

所以，趁着现在还有时间、有兴趣折腾，也趁着自己还没变得那么多，我会尽量多做点功能，多修点 Bug，多写点文档，能给大家多留点东西就多留点。

万一哪天我也做了些曾经作为用户的我不太喜欢的事情，或者单纯懒得维护了，至少大家还可以留在自己喜欢的版本，或者在当时许可证允许的范围内 Fork 一份，自己接着折腾。

已经发布的版本，也不会因为我后来改变了想法，就失去原有的授权。

就像当初我接着折腾这个项目一样。

当然，说了这么多，搞得好像这个项目以后真能做多大、赚多少钱似的。

说不定哪天 Cursor 自己把这些功能做好了，我就可以愉快地删掉这个软件了。

如果真有那么一天，我应该也挺开心的，毕竟我最开始只是想用自己喜欢的模型写代码而已。

至于我以后会变成什么样，就留给以后的我去回答吧。

**如果哪天你们发现我变了，也欢迎把这段话翻出来，问问我还记不记得自己当初说过些什么。**

最后，感谢原作者 [@leookun](https://github.com/leookun) 的开源分享，也感谢每一位愿意使用、反馈和帮助完善 CR BYOK 的朋友。

希望这个小工具能让你少折腾一点环境，多写一点自己真正想写的代码。

## 反馈与许可证

欢迎通过 [GitHub Issues](https://github.com/chuzhongyun/crbyok/issues) 反馈问题或提交 Pull Request（反馈时请勿附带 API Key 等敏感信息）。

提交代码、文档等贡献前，请阅读[贡献指南](./CONTRIBUTING.md)和[贡献者许可协议（CLA）](./CLA.md)。贡献者保留著作权，并授权项目方商用、闭源发布及再许可其贡献。每个 PR 须单独确认，普通问题反馈无须签署。

本仓库当前采用 [CR BYOK 社区许可证 1.0](./LICENSE)。个人可免费自用，包括受雇工作和有偿项目。个人非商业分发衍生版本须沿用同一许可证，并免费提供对应源码。经营者可按许可条件免费分发未经改动的官方原版发行文件，不得套壳、改包或捆绑促销。组织部署及超出许可范围的商业利用须另行取得书面授权。

已发布版本仍按各自随附的许可证使用。`v2.0.5` 及此前版本采用 MIT，此后按 PolyForm Noncommercial 1.0.0 发布的版本继续适用原条款。

另说明：应用内的公告与推广卡片接口自项目早期版本即已存在，并非因本次许可证变更而新增；当前未启用商业推广，但保留该接口，后续是否视维护需要启用可关闭的推广/赞助卡片将视实际情况而定，且不影响核心功能与本地数据隐私。

上游原项目 `leookun/cursor-byok` 的原始 MIT 许可与随包内置插件署名完整保留于 [NOTICE](./NOTICE)；通过插件市场安装的第三方插件以及用户按需下载的 `javaht/claude-desktop-zh-cn` 汉化包各自遵循其原始许可证。
