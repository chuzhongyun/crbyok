<div align="center">

# crbyok 2.0

运行在本机的 **Cursor（Grok Build）**、**Codex** 与 **Claude Code** 多客户端模型网关与桌面端管理工具。

基于原作者 [@leookun](https://github.com/leookun) 创立的 [leookun/cursor-byok](https://github.com/leookun/cursor-byok) 接续维护与 2.0 升级 · 源码公开 · 个人使用免费。

[English README](./README.md) · [下载](https://github.com/chuzhongyun/crbyok/releases/latest) · [提交问题](https://github.com/chuzhongyun/crbyok/issues)

[![Release](https://img.shields.io/github/v/release/chuzhongyun/crbyok?style=flat-square)](https://github.com/chuzhongyun/crbyok/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/chuzhongyun/crbyok/total?style=flat-square)](https://github.com/chuzhongyun/crbyok/releases)
[![License](https://img.shields.io/badge/license-CR%20BYOK%20Community%201.0-blue?style=flat-square)](./LICENSE)
[![Platforms](https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-lightgrey?style=flat-square)](https://github.com/chuzhongyun/crbyok/releases/latest)

</div>

![CR BYOK 2.0 数据概览](./images/zh/overview.png)

## 项目简介

**crbyok 2.0（CR BYOK）** 是一款运行在本机的多客户端模型网关与桌面工作台（源码公开 · 个人使用免费），支持同时接管 **Cursor（Grok Build）**、**Codex** 与 **Claude Code** 的 CLI、桌面应用及 IDE 扩展，将模型请求统一路由到你自己的 **OpenAI**、**Anthropic**、**Google Gemini** 或插件模型服务，同时完整保留工具调用、Skills、MCP、推理档位与多轮对话体验。应用与本地服务集成在单个进程中，开箱即用，支持 macOS、Windows 与 Linux。

当前适配的 Grok Build / Cursor 版本范围：**`3.27.0` – `3.34.19`**。

> [!IMPORTANT]
> crbyok 源码公开 · 个人使用免费（具体授权以所用版本随附的许可证为准），但你连接的模型服务商可能会按用量收费。本项目为独立项目，与 Cursor / Grok Build、OpenAI、Anthropic 官方无关联，亦未获得其认可。

## 多客户端一键接管

CR BYOK 可跨平台（macOS / Windows / Linux）自动检测本机已安装的 CLI、桌面端与 IDE 扩展，提供无损接管与一键还原，并将各客户端专属配置收归到对应页面：

| 客户端 | 自动检测形态 | 核心接管与专属能力 |
| --- | --- | --- |
| **Cursor**（Grok Build） | 桌面端与用户配置 | 独立三标签工作区（**接管与诊断 / 功能配置 / 存储管理**）：本地 CA 一键信任与 HTTPS 代理接管、独立 **Cursor 自动更新**开关、**TAB 补全**模式、**Commit** 模型、Cursor 错误弹窗多语言本地化（保留原始报错）、分层自检与会话存储管理。 |
| **Codex** | `Codex CLI` · `Codex App`（macOS / Windows Store / Linux `/usr/lib/chatgpt`）· `Codex IDE Extension` | 独立本地 Responses 网关与隔离鉴权，无损编辑并还原 `~/.codex/config.toml`；支持默认模型与推理强度（`low` / `medium` / `high` / `xhigh` / `max`）、自动同步模型目录，并支持调用本机默认模型实测连通性。 |
| **Claude Code** | `Claude Code CLI` · `Claude Desktop` · `Claude Code IDE Extension` | 独立本地 Messages 网关，无损编辑 `~/.claude/settings.json` 模型槽位映射（**默认 / Opus / Sonnet / Haiku**），原生适配 `[1m]` 长上下文参数、支持开关**跳过官方登录引导**（`~/.claude.json`），并支持调用本机默认模型实测连通性。 |

![Cursor 接管与诊断工作区](./images/zh/harness-cursor.png)

| Codex 接管页 | Claude Code 接管页 |
| :---: | :---: |
| ![Codex 接入配置](./images/zh/harness-codex.png) | ![Claude Code 接入配置](./images/zh/harness-claude-code.png) |

## 2.0 核心亮点与功能

- **供应商与模型统一管理 & 多客户端分发**：独立一级菜单 **供应商与模型** 同屏管理普通 HTTP 供应商与插件供应商；一次填写地址与密钥，即可勾选向哪些客户端（**Cursor / Codex / Claude Code**）开放，并支持单模型级别覆盖可见客户端（取 `供应商 ∩ 模型` 交集）、按客户端筛选、单模型推理档位微调、**一键从本机 Magpie 导入**、批量连通性测试（**测试全部 / 取消全部测试**）、自定义图标（自动抓取站点图标、品牌标、Emoji 或上传图片），以及多账号插件额度卡片与**插件账号三档打码**（部分打码 / 全部显示 / 完全打码）。
- **独立的扩展管理与轻量化插件运行时**：在 **扩展管理** 中集中管理 Deno 运行时、随包附带插件、自定义远程源与社区插件市场，支持通过 npm 包名、GitHub 仓库、本机目录或 ZIP 包安装，具备后台更新检测、并行目录扫描与空闲 Worker 自动回收。
- **原生多协议 & 外部兼容 API**：原生支持 **OpenAI（Responses / Chat Completions）**、**Anthropic（Messages）** 与 **Google Gemini**，并提供可选的本机 **外部 API**（OpenAI / Anthropic 兼容 HTTP 接口），方便其他本地脚本与工具复用同一套模型池。
- **出站隐私脱敏与流式还原**：在 **系统设置** 中开启出站隐私脱敏后，请求发往上游前自动在本机替换识别到的 API 密钥、自定义敏感词与个人数据，支持密钥格式保留、流式响应自动还原、可选本地识别模型 **AstrLink Guard**，以及不含明文的调用级脱敏审计日志。
- **全局默认请求头与动态预设**：在 **系统设置 → 默认请求头** 中内置 **Claude Code（`claude-cli`）** 与 **Codex** 动态预设（自动填充本机系统/架构/时区/运行时信息并展开会话与请求占位符，自动保护鉴权与 `Content-Type` 请求头，供应商自定义头始终优先）。
- **客户端归属调用明细与数据概览**：提供缓存命中率、Token 统计、每日图表与活跃热力图；**调用详细** 明确区分每次调用的客户端来源（**Cursor / Codex / Claude Code / 外部 API / 模型测试**）与供应商/插件来源胶囊徽章，支持按客户端、状态、模型组合筛选并查看完整请求/响应详情。
- **清爽的桌面交互**：侧边栏按 **概览 / 客户端 / 资源** 简洁分组并将 **系统设置** 固定沉底；默认 **跟随系统** 主题（也支持暗色/亮色），内置简中 / 英文 / 葡语三语切换；提供 **Cursor 显示名称彩蛋**（`Cursor` / `Grok Build` / `Cursor / Grok Build`）且侧边栏宽度随选项平滑自适应，支持开机静默启动与 macOS Dock 显示开关。

![供应商与模型多客户端分发](./images/zh/providers.png)

| 调用详细（按客户端归属筛选） | 扩展管理与插件市场 |
| :---: | :---: |
| ![调用详细与客户端筛选](./images/zh/calls.png) | ![扩展管理与插件市场](./images/zh/extensions.png) |

## 下载安装

当前最新版本：**`v2.0.7`**（也可前往 [GitHub Releases](https://github.com/chuzhongyun/crbyok/releases/latest) 查看全部文件与 [`SHA256SUMS.txt`](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.7/SHA256SUMS.txt) 校验和）。

| 平台 | 架构 / 发行版 | 安装包 | 下载链接 |
| --- | --- | --- | --- |
| **macOS** | Apple Silicon（M1/M2/M3/M4） | 磁盘映像（`.dmg`） | [crbyok-2.0.7-macos-arm64.dmg](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.7/crbyok-2.0.7-macos-arm64.dmg) |
| **macOS** | Intel（x64） | 磁盘映像（`.dmg`） | [crbyok-2.0.7-macos-amd64.dmg](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.7/crbyok-2.0.7-macos-amd64.dmg) |
| **Windows** | x64（推荐） | 安装向导（`.exe`） | [CR.BYOK_2.0.7_x64-setup.exe](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.7/CR.BYOK_2.0.7_x64-setup.exe) |
| **Windows** | x64（便携版） | 免安装压缩包（`.zip`） | [crbyok-2.0.7-windows-amd64.zip](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.7/crbyok-2.0.7-windows-amd64.zip) |
| **Linux** | x64 通用 | `.AppImage` | [CR.BYOK_2.0.7_amd64.AppImage](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.7/CR.BYOK_2.0.7_amd64.AppImage) |
| **Linux** | Debian / Ubuntu（x64） | `.deb` | [CR.BYOK_2.0.7_amd64.deb](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.7/CR.BYOK_2.0.7_amd64.deb) |
| **Linux** | Fedora / RHEL（x64） | `.rpm` | [CR.BYOK-2.0.7-1.x86_64.rpm](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.7/CR.BYOK-2.0.7-1.x86_64.rpm) |

> macOS 打开 `.dmg` 后将 `CR BYOK.app` 拖入「应用程序」目录即可运行（[GitHub Releases](https://github.com/chuzhongyun/crbyok/releases/latest) 同时提供 `.tar.gz` 压缩包）。

## 快速开始

1. 从 [GitHub Releases](https://github.com/chuzhongyun/crbyok/releases/latest) 下载适合你系统的安装包并启动 **CR BYOK**。
2. 在左侧进入 **供应商与模型**，点击 **添加供应商**（或在 **扩展管理** 安装插件供应商），填写协议类型、接口地址与 API Key，勾选要开放给哪些客户端（**Cursor / Codex / Claude Code**），启用所需模型并测试连通性。
3. 按需开启对应客户端接管：
   - **Cursor**：进入 **Cursor → 接管与诊断**，一键信任本地 CA 证书并开启接管，**完全退出并重启 Cursor** 后在新对话中手动选择已配置模型。
   - **Codex**：进入 **Codex**，选择默认模型与推理强度并保存，开启接管后可点击 **测试连通性** 验证。
   - **Claude Code**：进入 **Claude Code**，配置默认 / Opus / Sonnet / Haiku 槽位模型并保存，开启接管后点击 **测试连通性** 验证。

> [!TIP]
> 首次配置或升级 Cursor（Grok Build）后，请务必完全退出并重启客户端再新建对话；使用自定义模型时请在模型列表中手动选择，不要选择 **Auto**。

## 协议选择参考

![新建供应商与原生协议及多客户端分发配置](./images/zh/provider-create.png)

| 模型系列 | 建议协议类型 | 说明 |
| --- | --- | --- |
| Claude 系列 | **Anthropic** | 使用 Messages 接口；支持 Claude Code `[1m]` 长上下文路由 |
| GPT / OpenAI 系列 | **OpenAI（Responses）** | 优先推荐，更好保留提示词缓存并原生契合 Codex |
| Gemini 系列 | **Gemini** | 原生适配 Google AI Studio 及兼容中转，支持思考与工具调用 |
| 其他模型 / 通用中转 | **OpenAI（Chat Completions）** | 适用于多数 OpenAI 兼容聚合站 |

## Cursor TAB 补全、存储管理与官方账号并存

- **TAB 补全模式**（位于 **Cursor → 功能配置**）：
  - **官方直连（默认推荐）**：直接连接当前账号对应的官方 TAB 服务，稳定可靠、不经第三方中转。
  - **使用公益服务**：内置多节点公益 TAB 服务并支持自动容灾；若节点不可用会温和提醒，可随时切回直连。
  - **自定义**：填写你自行部署的兼容 TAB 服务地址（例如 [`cursor-tab-server`](https://github.com/leookun/cursor-byok/tree/archive/v0.0.49/cursor-tab-server)）。
- **与官方账号并存**：
  - 可直接在 Cursor 中登录自己的官方账号，官方模型与自定义模型随时切换混用；**Auto** 仍使用官方模型。
  - 扩展插件、代码库索引等客户端原有功能不受影响。
- **存储与迁移**（位于 **Cursor → 存储管理**）：支持磁盘配额、自动清理、置顶对话保护、Markdown 导出，以及涵盖供应商与插件配置的不含密钥便携归档迁移。

## 使用说明

- **本机优先与隐私保护**：模型配置、会话历史与加密凭据均保存在本机；仅你发起的对话请求会发送到你配置的模型服务商，并可在发出前启用 **隐私脱敏**。
- **各客户端接管互不干扰**：**Cursor**、**Codex**、**Claude Code** 接管开关彼此独立，关闭接管时自动还原各自原有的本地配置。
- **Cursor 自动更新控制**：可在 **Cursor → 接管与诊断** 中独立一键开关 Cursor 自动更新，不随代理接管状态重置。
- **独立目录互不干扰**：2.0 使用独立的应用数据目录，不会读取、修改或删除旧版 1.x 的历史数据。
- **轻量模式**：在 **系统设置** 中开启后，新对话与日志仅暂存在内存，重启生效，适合不希望落盘历史的场景。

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

## 反馈与许可证

欢迎通过 [GitHub Issues](https://github.com/chuzhongyun/crbyok/issues) 反馈问题或提交 Pull Request（反馈时请勿附带 API Key 等敏感信息）。

提交代码、文档等贡献前，请阅读[贡献指南](./CONTRIBUTING.md)和[贡献者许可协议（CLA）](./CLA.md)。贡献者保留著作权，并授权项目方商用、闭源发布及再许可其贡献。每个 PR 须单独确认，普通问题反馈无须签署。

本仓库从 [`ac0903e`](https://github.com/chuzhongyun/crbyok/commit/ac0903e545d7e7ee5dc9760a1074cacd702cc839) **之后的第一个提交**起采用 [CR BYOK 社区许可证 1.0](./LICENSE)。`ac0903e`（`v2.0.7`）本身和此前的版本保留各自的授权。`v2.0.6` 和 `v2.0.7` 适用 [PolyForm Noncommercial 1.0.0](https://github.com/chuzhongyun/crbyok/blob/ac0903e545d7e7ee5dc9760a1074cacd702cc839/LICENSE)，`v2.0.5` 及此前版本适用 MIT。

按社区许可证，个人可免费自用，包括受雇工作和有偿项目。个人非商业分发衍生版本须沿用同一许可证，并免费提供对应源码。经营者可按许可条件免费分发官方原版发行文件，不得套壳、改包或捆绑促销。组织部署及超出许可范围的商业利用须另行取得书面授权。

另说明：应用内的公告与推广卡片接口自项目早期版本即已存在，并非因本次许可证变更而新增；当前未启用商业推广，但保留该接口，后续是否视维护需要启用可关闭的推广/赞助卡片将视实际情况而定，且不影响核心功能与本地数据隐私。

上游原项目 `leookun/cursor-byok` 的原始 MIT 许可与随包内置插件署名完整保留于 [NOTICE](./NOTICE)；通过插件市场安装的第三方插件各自遵循其原始许可证。
