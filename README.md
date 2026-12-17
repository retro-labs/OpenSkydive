<h1 align="center">
  <img src="docs/assets/openskydive.svg" width="100%" alt="OpenSkydive：OpenAI Skydive 的开源替代，用本地模型操控电脑的桌面 AI 助手">
</h1>

<p align="center">
  <strong>OpenAI Skydive 的开源替代：用本地模型操控电脑，无需 API Key。</strong><br>
  指向一个控件，说出你想做的事。每一步先预览、再确认，随时接管。
</p>

<p align="center">
  <a href="https://github.com/retro-labs/OpenSkydive/actions/workflows/ci.yml"><img src="https://github.com/retro-labs/OpenSkydive/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
  <a href="Cargo.toml"><img src="https://img.shields.io/badge/Rust-1.90%2B-c16e50?logo=rust&amp;logoColor=white" alt="Rust 1.90+"></a>
  <a href="app/src-tauri/Cargo.toml"><img src="https://img.shields.io/badge/Tauri-2-137e91?logo=tauri&amp;logoColor=24c8db" alt="Tauri 2"></a>
  <a href="Integrations/"><img src="https://img.shields.io/badge/Node.js-22%2B-358353?logo=nodedotjs&amp;logoColor=83d398" alt="Node.js 22+"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-GPL--3.0--only-375ab3" alt="GPL-3.0-only"></a>
</p>

<p align="center">
  <strong>简体中文</strong> · <a href="README.en.md">English</a>　｜　<a href="#快速开始">快速开始</a> · <a href="#与-openai-skydive-对比">对比 OpenAI Skydive</a> · <a href="docs/usage.md">使用指南</a> · <a href="docs/architecture.md">架构</a> · <a href="#常见问题">常见问题</a>
</p>

**OpenSkydive 是 [OpenAI Skydive](https://openai.com/index/meet-skydive/) 的开源替代品**，一款开源的桌面 AI 助手（Computer Use Agent）。它用语音或文字理解你的指令，读取屏幕和窗口控件，再替你点击、勾选。视觉模型 MiniCPM-o 4.5 通过 llama.cpp 的 `llama-server` 在本机运行，不需要 OpenAI、Gemini 或其他云端 API Key，屏幕画面不离开你的电脑。

## 为什么选择 OpenSkydive

- **本地模型，无需 API Key。** 许多同类开源项目仍要填写 OpenAI 或 Gemini 的 API Key。OpenSkydive 的读屏问答和操作规划由本机 [MiniCPM-o 4.5（GGUF）](#本地模型配置)完成，模型进程只监听 `127.0.0.1`，可离线运行。
- **隐私优先。** 本机模式下，截图、语音和模型推理都留在本机。截图、MCP 共享和桌面输入默认关闭，云端语音须手动选择并开启。
- **每步可确认，随时可接管。** 执行前高亮目标控件并等待确认。每次点击后读取控件的真实状态，核验失败即停下。按 `Esc` 或开口说话即可打断。
- **开源可审计。** 采用 GPL-3.0 许可，Rust 引擎与 Tauri 2 桌面应用，代码和[实测记录](#实测记录)全部公开、可复现。

## 与 OpenAI Skydive 对比

| | OpenAI Skydive | OpenSkydive |
| --- | --- | --- |
| 源代码 | 闭源 | 开源（GPL-3.0） |
| 模型运行位置 | OpenAI 云端 | 本机 MiniCPM-o 4.5，经 `llama-server` 运行 |
| 账号与 API Key | 需要 ChatGPT 付费账号 | 本机模式无需账号和 API Key |
| 屏幕与语音数据 | 实时发往 OpenAI | 本机模式不离开电脑 |
| 系统支持 | ChatGPT Mac 桌面应用 | macOS 14+；Windows 10+ 部分可用 |
| 执行方式 | 实时自动执行 | 先预览、后确认，可限时批量授权 |
| 接入其他 Agent | — | DeepSeek Harness、ACP、MCP、WorkBuddy |

OpenAI Skydive 的信息来自 [OpenAI 发布页](https://openai.com/index/meet-skydive/)、[帮助中心](https://help.openai.com/en/articles/20001745-using-skydive-on-your-mac)与 [TechCrunch 报道](https://techcrunch.com/2026/12/14/openais-skydive-offers-high-speed-voice-controlled-computer-use/)。OpenSkydive 当前能力范围更窄，见[能做什么](#能做什么)。

## 能做什么

> **说一句话，它在你的电脑上分几步做完，每一步都先给你看。**
>
> 例如窗口里有一列地区复选框，你说「依次勾选华南、华东、西南」：
>
> 1. 本地模型读取屏幕，列出计划：先勾华南，再勾华东，最后勾西南。
> 2. 你确认后它开始点击，已经勾上的会跳过。
> 3. 每点一下，都检查那个框是否真的勾上了。没勾上就停下，不会继续乱点。
>
> 这是 macOS 上的[实测用例](Tests/Integration/fixtures/desktop-eval.mjs)，全程不联网。

- **用本地模型看屏幕、做操作。** macOS 上可用 [MiniCPM-o](docs/usage.md#本机视觉助手) 回答屏幕上的问题。开启操作后，可规划最多 8 个复选框，默认逐步确认，也可限时允许再选最多 3 项。
- **不用模型，直接操控窗口。** [本机操控](docs/usage.md#本机操控)通过系统辅助功能读取控件，不截图、不调模型。macOS 支持普通话语音指令，例如「点击保存，不对，点击取消」。
- **接入你已有的 AI Agent。** [DeepSeek Harness](Integrations/dsh/) 可绑定原会话，支持改口和排队。[ACP](Integrations/acp.mjs) 创建独立会话，[MCP](Integrations/mcp.mjs) 只共享你选定的目标，[WorkBuddy](Integrations/workbuddy.mjs) 通过本地助理渠道收发文字。[各连接方式如何停止](docs/usage.md#连接方式)
- **边看边说。** macOS 的 [Comni 视频双工](docs/usage.md#视频双工)支持本机语音对话，但不能操作桌面。也可选用 [Gemini Live 或 OpenAI Realtime](docs/usage.md#实时语音)，开启后麦克风和指针所在显示器的画面会发往所选服务。这两条云端连接可选，目前仅用本地协议替身验证。

## 快速开始

**0.3.0 开发版** · 建议从 macOS 14+ 开始。需要 Rust 1.90+ 和 [Tauri CLI 2](https://v2.tauri.app/reference/cli/)。使用连接器或运行完整测试还需要 Node.js 22+，无需 `npm install`。

```sh
git clone https://github.com/retro-labs/OpenSkydive.git
cd OpenSkydive
cargo install tauri-cli --version "^2" --locked
make run
```

**先试本地回显。** 输入「按成交额排序」，按回车，3 秒内再提交「只看华东区」。只会回显第二句。按 `Esc` 停止。演示无需账号、模型或系统授权。

**再试一个真实控件。** 把指针移到另一个窗口，按 `⌃⌥K` 读取控件。输入 `点击保存`，按回车预览，检查高亮目标。只有手动确认才会执行。macOS 需要辅助功能权限。`⌃⌥.` 可全局停止并撤销共享。[查看快捷键](docs/usage.md#快捷键)

**Windows 10+** 可在仓库根目录运行 `cargo run -p openskydive`，快捷键使用 `Ctrl+Alt`。Windows 目标已通过类型检查，尚未在真实桌面验证，听写和本机视觉操作暂不可用。[平台差异](docs/architecture.md#两个系统的差异)

## 本地模型配置

本机视觉助手使用 MiniCPM-o 4.5 Q4_K_M 与 F16 视觉投影（GGUF 格式），由 llama.cpp 的 `llama-server` 运行。程序不会自动下载模型，请自行安装后放到默认路径，或在启动应用时用环境变量指定：

| 环境变量 | 默认路径 |
| --- | --- |
| `OSD_LLAMA_SERVER` | `/Applications/Ollama.app/Contents/Resources/llama-server` |
| `OSD_MINICPM_GGUF` | `~/Models/MiniCPM-o-4_5-gguf/MiniCPM-o-4_5-Q4_K_M.gguf` |
| `OSD_MINICPM_VISION` | `~/Models/MiniCPM-o-4_5-gguf/vision/MiniCPM-o-4_5-vision-F16.gguf` |

每次会话启动独立的 `llama-server`，只监听 `127.0.0.1` 随机端口，会话结束后关闭。还需要屏幕录制权限，勾选操作需要辅助功能权限。[测试环境与已知限制](docs/verification.md#本机视觉助手与跨应用实测)

## 实测记录

2026 年 12 月 17 日 · Apple Silicon · 32 GiB · macOS 27.0.1 · MiniCPM-o 4.5 Q4_K_M

| 复现命令 | 最近一次记录的结果 |
| --- | --- |
| `make check` | **156** 项 Rust 测试、**94** 项 Node.js 测试通过。另有 8 项需额外环境，默认跳过。应用通过打包和签名校验。 |
| `make test-live` | 真实 DSH 宿主搭配离线模型，两个会话互不串话。取消时移除 2 条待处理消息，剩余 0 条。 |
| `make eval-local` | **8/8** 项任务、**3/3** 项中断通过。任务耗时中位数 **3.09 秒**，P95 **5.25 秒**。 |
| `make eval-apps` | 脚本通过 Finder 和 Numbers 读取测试数据。本机模型在 Chrome 表单中选中对应的 `WEST`，共确认 1 次。默认复现时方向随机。 |

本机评测包含 7 项表单任务和 1 项读屏问答，脚本模拟确认与人声打断。计时从首帧就绪开始，不含模型冷启动。跨应用导航由脚本完成。查看[测试条件、模型路径与已知限制](docs/verification.md#本机视觉助手与跨应用实测)。

## 技术栈

| 技术 | 在 OpenSkydive 中的职责 |
| --- | --- |
| **Rust 2024 · Tokio** | [核心状态机](crates/core/)管理会话、操作授权和选择计划。[引擎](crates/engine/)按顺序处理事件，丢弃已停止或已替换请求的迟到结果。 |
| **Tauri 2 · JavaScript** | [桌面应用](app/)提供全局快捷键、透明标注层和操作预览。[界面](app/ui/)直接加载静态文件，无需前端打包。 |
| **原生桌面 API** | [macOS](crates/platform-macos/) 使用 Accessibility、ScreenCaptureKit、Vision 和 Speech。[Windows](crates/platform-windows/) 使用 UI Automation、GDI 和 Windows OCR。原生句柄留在[平台层](crates/platform/)。 |
| **MiniCPM-o 4.5 · llama.cpp** | [本机视觉连接器](Integrations/minicpm.mjs)为每次会话启动独立的 `llama-server`，只监听本机回环地址。屏幕问答和勾选规划可离线运行。 |
| **Node.js · JSON Schema** | [连接器](Integrations/)通过[进程桥](crates/bridge/)与 Rust 逐行交换 JSON。两侧测试共用[协议样例](protocol/samples.json)，覆盖会话绑定、桌面意图与回执。 |

## 常见问题

**OpenSkydive 是 OpenAI 官方项目吗？**
不是。OpenSkydive 是独立的开源社区项目，与 OpenAI 没有关联，只是在功能定位上对标 OpenAI Skydive。

**使用 OpenSkydive 需要 OpenAI 或 Gemini 的 API Key 吗？**
不需要。本机操控和本机视觉助手都在本地运行，不需要任何账号或 API Key。只有你主动选择 Gemini Live 或 OpenAI Realtime 实时语音时，才需要对应服务的凭据。

**我的屏幕截图会上传到云端吗？**
本机模式不会。MiniCPM-o 运行在本机 `llama-server` 上，只监听回环地址。截图、MCP 共享和桌面输入默认关闭。

**OpenSkydive 支持 Windows 吗？**
部分支持。Windows 10+ 可以运行应用和本机操控，快捷键用 `Ctrl+Alt`。Windows 目标已通过类型检查，尚未在真实桌面验证，听写和本机视觉操作暂不可用。

**可以换成其他本地模型吗？**
当前视觉连接器针对 MiniCPM-o 4.5 GGUF 实测。模型与 `llama-server` 的路径可以用环境变量替换，其他模型尚未验证。

**OpenSkydive 和 OpenAI Skydive 有什么区别？**
OpenAI Skydive 是闭源的云端服务，需要 ChatGPT 付费账号，屏幕和语音会实时发给 OpenAI。OpenSkydive 开源、用本地模型、无需 API Key，每步执行前都要你确认，目前能力范围比 Skydive 窄。[完整对比](#与-openai-skydive-对比)

## 参与开发

用 `make test` 运行离线测试，无需桌面权限。添加连接器时，从[协议定义](protocol/openskydive.schema.json)和[共享样例](protocol/samples.json)开始。欢迎用中文或英文提交 Issue 和 Pull Request。

[贡献指南](CONTRIBUTING.md) · [构建与评测](docs/usage.md#构建与评测) · [变更记录](CHANGELOG.md) · [行为准则](CODE_OF_CONDUCT.md) · [安全策略](SECURITY.md) · [GPL-3.0-only](LICENSE)

<sub>OpenSkydive 与 OpenAI 无关联，也未获其认可。OpenAI、ChatGPT 和 Skydive 是 OpenAI 的产品名称或商标。</sub>
