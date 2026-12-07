<div align="center">

# crbyok 2.0

运行在本机的 **Grok Build（原 Cursor）** 模型网关与桌面端管理工具。

基于原作者 [@leookun](https://github.com/leookun) 创立的 [leookun/cursor-byok](https://github.com/leookun/cursor-byok) 接续维护与 2.0 升级 · 开源免费、非商业化。

[English README](./README.md) · [下载](https://github.com/chuzhongyun/crbyok/releases/latest) · [提交问题](https://github.com/chuzhongyun/crbyok/issues)

[![Release](https://img.shields.io/github/v/release/chuzhongyun/crbyok?style=flat-square)](https://github.com/chuzhongyun/crbyok/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/chuzhongyun/crbyok/total?style=flat-square)](https://github.com/chuzhongyun/crbyok/releases)
[![License](https://img.shields.io/github/license/chuzhongyun/crbyok?style=flat-square)](./LICENSE)
[![Platforms](https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-lightgrey?style=flat-square)](https://github.com/chuzhongyun/crbyok/releases/latest)

</div>

![CR BYOK 2.0 数据概览](./images/overview.png)

![CR BYOK 2.0 供应商与插件模型](./images/providers.png)

## 项目简介

**crbyok 2.0（CR BYOK）** 是一款运行在本机的开源桌面应用，可将 **Grok Build（原 Cursor）** 的 Agent 请求转发到你自己的 **OpenAI**、**Anthropic**、**Google Gemini** 或插件模型服务，同时保留工具调用、Skills、MCP 与多轮对话体验。应用与本地服务集成在单个进程中，开箱即用，支持 macOS、Windows 与 Linux。

当前适配的 Grok Build / Cursor 版本范围：**`3.27.0` – `3.33.30`**。

> [!IMPORTANT]
> crbyok 免费且开源，但你连接的模型服务商可能会按用量收费。本项目为独立开源项目，与 Grok Build / Cursor 官方无关联，亦未获得其认可。

## 2.0 核心亮点与功能

- **供应商与插件统一管理**：在统一的 **Cursor** 页面同屏管理普通 HTTP 供应商与已安装插件供应商；同一供应商只需填写一次地址与 API Key，即可拉取模型目录、按关键词 / 已选 / 免费筛选并批量启用或停用；支持一键批量连通性测试（**测试全部 / 取消全部测试**）、自定义供应商图标（品牌标、Emoji、本地图片或自动识别站点图标）、单模型参数微调，以及多账号插件额度卡片（套餐标签、进度条、文本指标、并发限制、首选账号、签到/自定义操作、自动故障切换与冷却恢复）。
- **独立的扩展管理页与轻量化插件运行时**：新增独立的 **扩展管理** 页面，集中管理 Deno 运行时、随包/社区插件市场、自定义远程源、自动更新检测与实时安装进度，覆盖浏览器 OAuth、验证码、表单与 API Key 等多种授权流程；支持并行目录扫描、按需加载插件详情与空闲 Worker 自动回收，启动更快、内存更低；内置**插件账号显示三选一**（**部分打码 / 全部显示 / 完全打码**），截图或录屏时保护账号隐私且不影响套餐、状态与额度显示。
- **原生多协议支持**：原生适配 **OpenAI（Responses / Chat Completions）**、**Anthropic（Messages）** 与 **Google Gemini**，完整支持工具调用、思考/推理配置及各类兼容中转服务。
- **全局默认请求头与动态预设**：在 **系统设置 → 默认请求头** 中提供可选的全局 HTTP 请求头覆写，内置 **Claude Code（`claude-cli`）** 与 **Codex** 两套预设（仅覆写请求头，无需本机安装对应 CLI）。预设会实时读取本机已有的环境信息（系统、CPU 架构、系统版本、时区及已安装的运行时/CLI；未安装对应 CLI 时自动随机生成合理版本号），运行时动态渲染会话/请求/追踪占位符（`{{session_id}}`、`{{thread_id}}`、`{{request_id}}`、`{{turn_id}}`、`{{installation_id}}`、`{{model}}` 等），自动保护鉴权（`Authorization`、`x-api-key`、`x-goog-api-key`）与 `Content-Type` 协议头，且供应商单独配置的同名请求头始终优先。
- **更省心的安装、安全体验与 Cursor 自动更新开关**：本地证书支持系统弹窗一键安装信任；密钥统一加密保管在本地，避免系统钥匙串反复弹窗；开启或关闭接管时自动提示重启客户端，关闭接管完整还原原有代理设置；另提供跨平台（macOS / Windows / Linux）独立的 **Cursor 自动更新** 一键开关（位于 **系统设置 → 更新** 与 **运行与诊断**），无损修改 Cursor 用户配置 `settings.json` 中的 `update.mode`（保留注释与其他设置），与代理接管完全解耦、实时同步外部修改，并在 Cursor 运行时提示立即重启生效。
- **灵活的 TAB 补全模式**：首次启动与系统设置默认推荐 **官方直连**，同时也提供内置多节点公益服务与自定义服务地址，随时按需切换。
- **可视化统计、分层自检与存储管理**：内置调用统计、Token/缓存分析图表、调用明细路由区分（`BYOK` / `插件`）与完整详情查看，并在调用列表、调用详情及 Commit 模型设置中统一展示供应商/插件来源胶囊徽章；调用列表与概览页模型筛选仅展示实际调用过的模型，并将已移除渠道按原插件 ID 或域名独立分组为 `<来源>（已移除）`、单独归类 **Cursor 官方**；支持覆盖本地证书、代理、供应商模型、插件模型及思考/推理模型的一键自检与脱敏诊断导出；提供独立存储管理页，支持磁盘配额、自动清理、置顶对话保护、Markdown 导出以及涵盖供应商与插件配置的不含密钥便携归档迁移。
- **清爽的桌面交互**：三段式侧边栏、主题默认 **跟随系统**（首屏无闪烁且实时同步系统深浅色切换，也可手动选择暗色/亮色）、仅在下载与安装阶段展示的现代进度条、开机静默启动与 macOS Dock 栏显示开关，以及清晰隔离的重要公告与推广卡片。

## 下载安装

当前最新版本：**`v2.0.3`**（也可前往 [GitHub Releases](https://github.com/chuzhongyun/crbyok/releases/latest) 查看全部文件与 [`SHA256SUMS.txt`](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.3/SHA256SUMS.txt) 校验和）。

| 平台 | 架构 / 发行版 | 安装包 | 下载链接 |
| --- | --- | --- | --- |
| **macOS** | Apple Silicon（M1/M2/M3/M4） | 磁盘映像（`.dmg`） | [crbyok-2.0.3-macos-arm64.dmg](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.3/crbyok-2.0.3-macos-arm64.dmg) |
| **macOS** | Intel（x64） | 磁盘映像（`.dmg`） | [crbyok-2.0.3-macos-amd64.dmg](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.3/crbyok-2.0.3-macos-amd64.dmg) |
| **Windows** | x64（推荐） | 安装向导（`.exe`） | [CR.BYOK_2.0.3_x64-setup.exe](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.3/CR.BYOK_2.0.3_x64-setup.exe) |
| **Windows** | x64（便携版） | 免安装压缩包（`.zip`） | [crbyok-2.0.3-windows-amd64.zip](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.3/crbyok-2.0.3-windows-amd64.zip) |
| **Linux** | x64 通用 | `.AppImage` | [CR.BYOK_2.0.3_amd64.AppImage](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.3/CR.BYOK_2.0.3_amd64.AppImage) |
| **Linux** | Debian / Ubuntu（x64） | `.deb` | [CR.BYOK_2.0.3_amd64.deb](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.3/CR.BYOK_2.0.3_amd64.deb) |
| **Linux** | Fedora / RHEL（x64） | `.rpm` | [CR.BYOK-2.0.3-1.x86_64.rpm](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.3/CR.BYOK-2.0.3-1.x86_64.rpm) |

> macOS 打开 `.dmg` 后将 `CR BYOK.app` 拖入「应用程序」目录即可运行（[GitHub Releases](https://github.com/chuzhongyun/crbyok/releases/latest) 同时提供 `.tar.gz` 压缩包）。

## 快速开始

1. 从 [GitHub Releases](https://github.com/chuzhongyun/crbyok/releases/latest) 下载适合你系统的安装包并启动 **CR BYOK**。
2. 在首次引导中确认 TAB 模式（默认推荐 **官方直连**）与磁盘配额。
3. 打开 **Cursor** 页面，按提示一键初始化并信任本地证书。
4. 点击 **添加供应商**，填写协议类型、接口地址与 API Key；获取并勾选需要的模型，测试连通性。
5. 开启接管开关，并保持 CR BYOK 运行。
6. **完全退出并重新启动 Grok Build（原 Cursor），再新开一个对话**，在模型列表中手动选择已配置的模型即可使用。

> [!TIP]
> 首次配置模型或升级客户端后，请务必完全退出并重启客户端再新建对话；使用自定义模型时请在模型列表中手动选择，不要选择 **Auto**。

## 协议选择参考

![新建供应商配置](./images/provider-create.png)

![原生 OpenAI / Anthropic / Gemini 协议选择](./images/provider-protocols.png)

| 模型系列 | 建议协议类型 | 说明 |
| --- | --- | --- |
| Claude 系列 | **Anthropic** | 使用 Messages 接口 |
| GPT / OpenAI 系列 | **OpenAI（Responses）** | 优先推荐，可更好保留提示词缓存 |
| Gemini 系列 | **Gemini** | 原生适配 Google AI Studio 及兼容中转，支持思考与工具调用 |
| 其他模型 / 通用中转 | **OpenAI（Chat Completions）** | 适用于多数 OpenAI 兼容聚合站 |

## TAB 补全与官方账号并存

- **TAB 补全模式**（可在首次引导或 **系统设置 → TAB 设置** 中随时切换）：
  - **官方直连（默认推荐）**：直接连接当前账号对应的官方 TAB 服务，稳定可靠、不经第三方中转。
  - **使用公益服务**：内置多节点公益 TAB 服务并支持自动容灾；若节点不可用会温和提醒，可随时切回直连。
  - **自定义**：填写你自行部署的兼容 TAB 服务地址（例如 [`cursor-tab-server`](https://github.com/leookun/cursor-byok/tree/archive/v0.0.49/cursor-tab-server)）。
- **与官方账号并存**：
  - 可直接在 Grok Build（原 Cursor）中登录自己的官方账号，官方模型与自定义模型随时切换混用。
  - **Auto 仅使用官方模型**；账号无官方额度时，手动选择已配置的模型即可。
  - 扩展插件、代码库索引等客户端原有功能不受影响。

## 使用说明

- **数据留存与隐私**：模型配置、会话历史与加密凭据均保存在本机；仅你发起的对话请求会发送到你所配置的模型服务商。
- **默认请求头与预设**：可在 **系统设置 → 默认请求头** 中一键选用自动适配本机环境的 **Claude Code（`claude-cli`）** / **Codex** 预设并继续自定义；鉴权与 `Content-Type` 协议头会自动受保护，不会被全局默认头破坏。
- **Cursor 自动更新控制**：可在 **系统设置 → 更新** 或 **运行与诊断** 中独立一键开关 Cursor 自动更新，不随「接管 Cursor」状态重置。
- **插件账号打码**：默认开启**部分打码**，可在 **系统设置 → 应用设置** 或插件供应商详情页中一键切换为 **全部显示** 或 **完全打码**（模糊圆点）。
- **独立目录互不干扰**：2.0 使用独立的应用数据目录，不会读取、修改或删除旧版 1.x 的历史数据。
- **轻量模式**：在 **运行与诊断** 中开启后，新对话与日志仅暂存在内存，重启生效，适合不希望落盘历史的场景。

## 本地开发

需要已安装 Rust、Node.js（npm）与 Tauri 2 系统构建依赖：

```bash
npm --prefix apps/desktop install
make dev-desktop      # 启动本地开发桌面端
make check            # 运行代码检查与测试
make build-desktop    # 构建桌面安装包
```

## 致谢与原作者声明

- **原项目与原作者**：特别感谢 **[@leookun](https://github.com/leookun)** 创立并开源 **[leookun/cursor-byok](https://github.com/leookun/cursor-byok)**。本项目基于原仓库的核心思路与基础进行 2.0 演进与持续维护，坚持免费开源、非商业化，并保留随包附带插件的原作者署名（`Codex`、`Grok`：`@leookun`；`Google Antigravity`：`@masudranaxpert`）。
- **社区插件生态**：感谢 [magpie-community/plugins](https://github.com/magpie-community/plugins) 提供的社区插件生态支持。

## 反馈与许可证

欢迎通过 [GitHub Issues](https://github.com/chuzhongyun/crbyok/issues) 反馈问题或提交 Pull Request（反馈时请勿附带 API Key 等敏感信息）。

本项目采用 [MIT License](./LICENSE) 开源。
