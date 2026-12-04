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

当前适配的 Grok Build / Cursor 版本范围：**`3.27.0` – `3.32.25`**。

> [!IMPORTANT]
> crbyok 免费且开源，但你连接的模型服务商可能会按用量收费。本项目为独立开源项目，与 Grok Build / Cursor 官方无关联，亦未获得其认可。

## 2.0 核心亮点与功能

- **按供应商与插件统一管理模型**：同一供应商只需填写一次地址与 API Key，即可自动拉取模型目录并分组勾选启用；支持同时搜索普通供应商与插件模型、按插件 Provider 分组展示与一键批量连通性测试（**测试全部 / 取消全部测试**）、自定义供应商图标（品牌标、Emoji、本地图片或自动识别站点图标），以及单模型显示名、上下文窗口与推理强度微调。
- **原生多协议支持**：原生适配 **OpenAI（Responses / Chat Completions）**、**Anthropic（Messages）** 与 **Google Gemini**，完整支持工具调用、思考/推理配置及各类兼容中转服务。
- **更省心的安装与安全体验**：本地证书支持系统弹窗一键安装信任；密钥统一加密保管在本地，避免系统钥匙串反复弹窗；开启或关闭接管时会自动提示重启客户端，关闭接管会完整还原原有设置。
- **开放的插件市场与账号隐私打码**：保留的随包附带插件支持按需安装与自由卸载；内置社区插件市场、自定义远程源、版本更新检测以及带实时进度条的一键安装/更新，覆盖浏览器登录、验证码、表单与 API Key 等多种授权方式；内置**插件账号显示三选一**（**部分打码 / 全部显示 / 完全打码**），截图或录屏时保护账号隐私且不影响套餐、状态与额度显示。
- **灵活的 TAB 补全模式**：首次启动与系统设置默认推荐 **官方直连**，同时也提供内置多节点公益服务与自定义服务地址，随时按需切换。
- **可视化统计、分层自检与存储管理**：内置调用统计、Token/缓存分析图表与调用明细路由区分（`BYOK` / `插件`），支持按模型精确筛选（含已停用或已卸载的历史插件模型）；支持覆盖本地证书、代理、供应商模型、插件模型及思考/推理模型的一键自检与脱敏诊断导出；提供独立存储管理页，支持磁盘配额、自动清理、置顶对话保护、Markdown 导出以及涵盖供应商与插件配置的不含密钥便携归档迁移。
- **清爽的桌面交互**：重新整理的三段式侧边栏、深浅主题自适应、应用更新实时下载进度条、开机静默启动与 macOS Dock 栏显示开关，以及清晰隔离的重要公告与推广卡片。

## 下载安装

当前最新版本：**`v2.0.0`**（也可前往 [GitHub Releases](https://github.com/chuzhongyun/crbyok/releases/latest) 查看全部文件与 [`SHA256SUMS.txt`](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.0/SHA256SUMS.txt) 校验和）。

| 平台 | 架构 / 发行版 | 安装包 | 下载链接 |
| --- | --- | --- | --- |
| **macOS** | Apple Silicon（M1/M2/M3/M4） | `.tar.gz` | [crbyok-2.0.0-macos-arm64.tar.gz](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.0/crbyok-2.0.0-macos-arm64.tar.gz) |
| **macOS** | Intel（x64） | `.tar.gz` | [crbyok-2.0.0-macos-amd64.tar.gz](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.0/crbyok-2.0.0-macos-amd64.tar.gz) |
| **Windows** | x64（推荐） | 安装向导（`.exe`） | [CR.BYOK_2.0.0_x64-setup.exe](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.0/CR.BYOK_2.0.0_x64-setup.exe) |
| **Windows** | x64（便携版） | 免安装压缩包（`.zip`） | [crbyok-2.0.0-windows-amd64.zip](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.0/crbyok-2.0.0-windows-amd64.zip) |
| **Linux** | x64 通用 | `.AppImage` | [CR.BYOK_2.0.0_amd64.AppImage](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.0/CR.BYOK_2.0.0_amd64.AppImage) |
| **Linux** | Debian / Ubuntu（x64） | `.deb` | [CR.BYOK_2.0.0_amd64.deb](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.0/CR.BYOK_2.0.0_amd64.deb) |
| **Linux** | Fedora / RHEL（x64） | `.rpm` | [CR.BYOK-2.0.0-1.x86_64.rpm](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.0/CR.BYOK-2.0.0-1.x86_64.rpm) |

> macOS 下载后解压并将 `CR BYOK.app` 移至「应用程序」目录即可运行。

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
- **插件账号打码**：默认开启**部分打码**，可在 **系统设置 → 应用设置** 或插件的 **账号管理** 弹窗中一键切换为 **全部显示** 或 **完全打码**（模糊圆点）。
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
