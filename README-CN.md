<div align="center">

# CR BYOK 2.0

**为编程助手接入自己的模型**

在本机配置一次 API 密钥，为 **Cursor / Grok Build**、**Codex** 和 **Claude Code** 分别选择模型。

macOS · Windows · Linux　｜　源码公开 · 个人使用免费

[官网](https://crbyok.cznova.com/) · [下载桌面端](https://crbyok.cznova.com/download.html) · [桌面预览](#桌面预览) · [快速开始](#快速开始) · [提交问题](https://github.com/chuzhongyun/crbyok/issues) · [English](./README.md)

[![Release](https://img.shields.io/github/v/release/chuzhongyun/crbyok?style=flat-square)](https://github.com/chuzhongyun/crbyok/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/chuzhongyun/crbyok/total?style=flat-square)](https://github.com/chuzhongyun/crbyok/releases)
[![License](https://img.shields.io/badge/license-CR%20BYOK%20Community%201.0-blue?style=flat-square)](./LICENSE)
[![Platforms](https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-lightgrey?style=flat-square)](https://github.com/chuzhongyun/crbyok/releases/latest)

</div>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="./images/overview-dark-zh.png">
  <img src="./images/overview-zh.png" alt="CR BYOK 数据概览，显示调用次数、Token 用量和过去一年的活跃日历" width="100%">
</picture>

数据概览 · 示例数据　[浅色原图](./images/overview-zh.png) · [深色原图](./images/overview-dark-zh.png)

CR BYOK 是一款本地桌面应用，基于 [@leookun](https://github.com/leookun) 的 [cursor-byok](https://github.com/leookun/cursor-byok) 继续开发。你可以照常在编辑器或终端里提问，CR BYOK 在本机接收请求，按配置转发到 OpenAI、Anthropic、Google Gemini、兼容中转或插件提供的模型服务。

> [!IMPORTANT]
> 模型服务商可能按用量收费，测试连通性也可能产生费用。CR BYOK 是独立项目，与 Cursor / Grok Build、OpenAI 和 Anthropic 官方无关联，亦未获得其认可。

## 快速开始

1. **选择编程工具。** [下载并安装 CR BYOK](#下载安装)，在首次引导中选择客户端、确认磁盘配额。使用 Cursor 时还可以设置 TAB 补全。
2. **添加供应商和模型。** 在「供应商与模型」中填写[协议类型](#协议选择参考)、接口地址和 API 密钥，或导入本机 Magpie 配置。启用模型，勾选可以使用它的客户端。
3. **开启接管并验证。** 进入对应客户端页面，确认配置并开启接管。Codex 和 Claude Code 可直接测试连通性。Cursor 首次接管需要先信任本地 CA 证书。

> [!TIP]
> 首次配置或升级 Cursor 后，请完全退出再重新打开 Cursor，新建对话并手动选择已配置的模型。**Auto** 仍使用官方模型。

## 支持的工具

各客户端的接管开关互相独立。关闭某个开关时，CR BYOK 会还原该客户端原有的配置。

| 工具 | 支持范围 | 接入方式 | 可单独配置 |
| --- | --- | --- | --- |
| **Cursor / Grok Build** | macOS、Windows、Linux 桌面端 | 本地 HTTPS 代理和本地证书 | 自动更新、TAB 补全、Commit 模型、会话备份 |
| **Codex** | CLI、App、IDE 扩展 | `~/.codex/config.toml` | 默认模型、推理强度（`low` 到 `max`）、模型列表同步 |
| **Claude Code** | CLI、Desktop、IDE 扩展 | `~/.claude/settings.json` | 默认模型、Opus / Sonnet / Haiku 映射、长上下文、跳过官方登录引导 |

Cursor / Grok Build 的[兼容性参考范围](./protocols/cursor/compatibility.json)为 **`3.27.0` – `3.34.19`**。其他版本可在「接管与诊断」中运行自检，确认本机功能是否可用。

## 桌面预览

以下截图均使用示例数据，点击图片可查看原图。桌面端支持简体中文、英文和葡萄牙语，可跟随系统切换深浅主题。

### 排查调用失败

先按状态和模型缩小范围，再按客户端筛选已加载的记录。下图选中了一次 HTTP 429 请求，宽窗口右侧直接显示限流原因。还可以查看请求、响应流和 Cursor 追踪。

| 调用记录 | 调用详情 |
| :---: | :---: |
| ![按客户端、状态和模型筛选调用记录](./images/calls-zh.png) | ![选中 HTTP 429 请求后，右侧展示来源及错误信息](./images/call-details-zh.png) |

### 为不同客户端分配模型

按客户端筛选供应商，查看启用状态和模型数量。在编辑页左侧切换供应商，右侧选择客户端和模型。可以批量测试连通性，也可以单独限制某个模型的可用范围。

| 供应商与模型 | 模型配置 |
| :---: | :---: |
| ![按客户端筛选的供应商列表](./images/providers-zh.png) | ![为 Anthropic 模型配置可用客户端](./images/provider-editor-zh.png) |

### 检查客户端设置

**Cursor / Grok Build** 的诊断页会显示版本、可用模型和证书状态。遇到连接问题时可直接运行自检。

![Cursor 接管与诊断页面](./images/harness-cursor-zh.png)

**Codex** 可调整默认模型和推理强度，展开接入信息可查看配置文件位置和本地网关地址。**Claude Code** 的 Opus、Sonnet、Haiku 可分别指定模型，也可跟随默认模型。

| Codex | Claude Code |
| :---: | :---: |
| ![设置 Codex 默认模型和推理强度](./images/harness-codex-zh.png) | ![为 Claude Code 分配不同模型](./images/harness-claude-code-zh.png) |

### 管理插件和手机配对

- **插件市场**支持按来源或安装状态查找插件，也可以从 npm、GitHub、本机目录或 ZIP 包安装。
- **手机远控**从电脑端发起配对。核对安全码，选择允许远控的客户端。要停止共享，可在电脑端撤销该设备的权限。

| 插件市场 | 手机远控 |
| :---: | :---: |
| ![浏览并安装模型供应商插件](./images/plugin-marketplace-zh.png) | ![桌面端的配对入口和远控权限开关](./images/remote-zh.png) |

### 隐私与本地数据

API 密钥保存在本机，调用模型时用于向所选服务商认证。开启出站脱敏后，CR BYOK 会在发送前替换请求正文中识别出的密钥、私钥、数据库连接地址和自定义敏感词，并在回复中自动还原。打开脱敏审计后，可在调用详情中核对命中类型、处理次数和还原结果。

| 隐私脱敏 | 脱敏审计 |
| :---: | :---: |
| ![设置敏感信息类型、自定义词和处理规则](./images/redaction-settings-zh.png) | ![单次调用的脱敏命中和还原结果](./images/redaction-audit-zh.png) |

<details>
<summary>更多设置与高级用法</summary>

- **外部 API** 可为本机脚本和其他工具提供 OpenAI / Anthropic 兼容接口，复用已配置的供应商。
- **默认请求头** 提供 Claude Code 与 Codex 动态预设，可填入系统和会话信息。供应商自定义请求头优先。
- **供应商与插件** 支持自定义图标、按模型调整推理参数、查看多账号额度和设置账号打码方式。
- **隐私脱敏** 可选用本地 AstrLink Guard 模型辅助识别敏感信息。

</details>

## 下载安装

桌面测试版 **`v2.0.9-beta.1`**

当前公开版本：**`v2.0.8`**（也可前往 [GitHub Releases](https://github.com/chuzhongyun/crbyok/releases/latest) 查看全部文件与 [`SHA256SUMS.txt`](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.8/SHA256SUMS.txt) 校验和）。

| 平台 | 架构 / 发行版 | 安装包 | 下载链接 |
| --- | --- | --- | --- |
| **macOS** | Apple Silicon（M1/M2/M3/M4） | 磁盘映像（`.dmg`） | [crbyok-2.0.8-macos-arm64.dmg](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.8/crbyok-2.0.8-macos-arm64.dmg) |
| **macOS** | Intel（x64） | 磁盘映像（`.dmg`） | [crbyok-2.0.8-macos-amd64.dmg](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.8/crbyok-2.0.8-macos-amd64.dmg) |
| **Windows** | x64（推荐） | 安装向导（`.exe`） | [CR.BYOK_2.0.8_x64-setup.exe](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.8/CR.BYOK_2.0.8_x64-setup.exe) |
| **Windows** | x64（便携版） | 免安装压缩包（`.zip`） | [crbyok-2.0.8-windows-amd64.zip](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.8/crbyok-2.0.8-windows-amd64.zip) |
| **Linux** | x64 通用 | `.AppImage` | [CR.BYOK_2.0.8_amd64.AppImage](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.8/CR.BYOK_2.0.8_amd64.AppImage) |
| **Linux** | Debian / Ubuntu（x64） | `.deb` | [CR.BYOK_2.0.8_amd64.deb](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.8/CR.BYOK_2.0.8_amd64.deb) |
| **Linux** | Fedora / RHEL（x64） | `.rpm` | [CR.BYOK-2.0.8-1.x86_64.rpm](https://github.com/chuzhongyun/crbyok/releases/download/v2.0.8/CR.BYOK-2.0.8-1.x86_64.rpm) |

> macOS 打开 `.dmg` 后将 `CR BYOK.app` 拖入「应用程序」目录即可运行（[GitHub Releases](https://github.com/chuzhongyun/crbyok/releases/latest) 同时提供 `.tar.gz` 压缩包）。

## 协议选择参考

![新建供应商与原生协议及多客户端分发配置](./images/provider-create-zh.png)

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

- **本机优先与隐私保护**：桌面端在本机管理模型配置、会话历史和加密凭据。模型请求会发往你选择的服务商，可在发出前启用**隐私脱敏**。
- **各客户端接管互不干扰**：**Cursor**、**Codex**、**Claude Code** 接管开关彼此独立，关闭接管时自动还原各自原有的本地配置。
- **Cursor 自动更新控制**：可在 **Cursor → 接管与诊断** 中独立一键开关 Cursor 自动更新，不随代理接管状态重置。
- **独立目录互不干扰**：2.0 使用独立的应用数据目录，不会读取、修改或删除旧版 1.x 的历史数据。
- **轻量模式**在重启后生效。新对话和调用记录只存内存，桌面启动日志仍按天写入本机，最多保留 15 个文件。
- **诊断日志**位于「设置 → 高级 → 运行模式与诊断」。可在本机导出运行状态和筛选后的启动日志。原始日志可能含私人信息，请勿公开分享。上传前请核对文件清单和处理后的备注，勿填写密钥或对话内容。macOS 和 Windows 可选附带最近 7 天内可识别的 CR BYOK 故障摘要，原始报告留在本机。只有确认后才发送至 `crbyok.cznova.com` 排障，服务按网络地址限流，报告保留 14 天并定时清理。反馈问题时提供返回的 8 位诊断码即可。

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

上游原项目 `leookun/cursor-byok` 的原始 MIT 许可与随包内置插件署名完整保留于 [NOTICE](./NOTICE)；通过插件市场安装的第三方插件各自遵循其原始许可证。
