<h1 align="center">
  <img src="docs/assets/openskydive.svg" width="100%" alt="OpenSkydive">
</h1>

<p align="center">
  <strong>指向一个控件，说出你想做的事。</strong><br>
  OpenSkydive 是一款开源桌面 AI 助手。用本机模型或已有的 Agent 操作窗口，逐步确认，随时接管。
</p>

<p align="center">
  <a href="https://github.com/retro-labs/OpenSkydive/actions/workflows/ci.yml"><img src="https://github.com/retro-labs/OpenSkydive/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
  <a href="Cargo.toml"><img src="https://img.shields.io/badge/Rust-1.90%2B-c16e50?logo=rust&amp;logoColor=white" alt="Rust 1.90+"></a>
  <a href="app/src-tauri/Cargo.toml"><img src="https://img.shields.io/badge/Tauri-2-137e91?logo=tauri&amp;logoColor=24c8db" alt="Tauri 2"></a>
  <a href="Integrations/"><img src="https://img.shields.io/badge/Node.js-22%2B-358353?logo=nodedotjs&amp;logoColor=83d398" alt="Node.js 22+"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-GPL--3.0--only-375ab3" alt="GPL-3.0-only"></a>
</p>

<p align="center">
  <strong>简体中文</strong> · <a href="README.en.md">English</a>　｜　<a href="#快速开始">快速开始</a> · <a href="docs/usage.md">使用指南</a> · <a href="docs/architecture.md">架构</a> · <a href="docs/integrations.md">接入指南</a> · <a href="#实测记录">实测记录</a>
</p>

> **「依次勾选华南、华东、西南，顺序不能改变。」**
>
> 在这项 [macOS 实测](Tests/Integration/fixtures/desktop-eval.mjs)中，本机 MiniCPM-o 读屏并提出计划，Rust 引擎核对名称和顺序。你确认后，助手跳过已选项，每次点击后都读取控件状态。界面更新慢时，它只重读，不重复点击，核验失败就停下。

## 核心技术栈

| 技术 | 在 OpenSkydive 中的职责 |
| --- | --- |
| **Rust 2024 · Tokio** | [核心状态机](crates/core/)管理会话、操作授权和选择计划。[引擎](crates/engine/)按顺序处理事件，丢弃已停止或已替换请求的迟到结果。 |
| **Tauri 2 · JavaScript** | [桌面应用](app/)提供全局快捷键、透明标注层和操作预览。[界面](app/ui/)直接加载静态文件，无需前端打包。 |
| **原生桌面 API** | [macOS](crates/platform-macos/) 使用 Accessibility、ScreenCaptureKit、Vision 和 Speech。[Windows](crates/platform-windows/) 使用 UI Automation、GDI 和 Windows OCR。原生句柄留在[平台层](crates/platform/)。 |
| **MiniCPM-o 4.5 · GGUF** | [本机视觉连接器](Integrations/minicpm.mjs)为每次会话启动独立的 `llama-server`，只监听本机回环地址。屏幕问答和勾选规划可离线运行。 |
| **Node.js · JSON Schema** | [连接器](Integrations/)通过[进程桥](crates/bridge/)与 Rust 逐行交换 JSON。两侧测试共用[协议样例](protocol/samples.json)，覆盖会话绑定、桌面意图与回执。 |

## 快速开始

**0.3.0 开发版** · 建议从 macOS 14+ 开始。需要 Rust 1.90+ 和 [Tauri CLI 2](https://v2.tauri.app/reference/cli/)。使用连接器或运行完整测试还需要 Node.js 22+，无需 `npm install`。

```sh
git clone https://github.com/retro-labs/OpenSkydive.git
cd OpenSkydive
cargo install tauri-cli --version "^2" --locked
make run
```

**先试本地回显。** 输入「按成交额排序」，按回车，3 秒内再提交「只看华东区」。只会回显第二句。按 `Esc` 停止。演示无需账号、模型或系统授权，截图、MCP 共享和桌面输入默认关闭。

**再试一个真实控件。** 把指针移到另一个窗口，按 `⌃⌥K` 读取控件。输入 `点击保存`，按回车预览，检查高亮目标。只有手动确认才会执行。macOS 需要辅助功能权限。`⌃⌥.` 可全局停止并撤销共享。[查看快捷键](docs/usage.md#快捷键)

**Windows 10+** 可在仓库根目录运行 `cargo run -p openskydive`，快捷键使用 `Ctrl+Alt`。Windows 目标已通过类型检查，尚未在真实桌面验证，听写和本机视觉操作暂不可用。[平台差异](docs/architecture.md#两个系统的差异)

## 选择工作方式

- **只在本机操作**　[本机操控](docs/usage.md#本机操控)直接读取窗口控件，不需要截图或模型。macOS 支持普通话指令，例如「点击保存，不对，点击取消」。
- **让模型看屏幕**　macOS 可用 [MiniCPM-o](docs/usage.md#本机视觉助手)回答问题，开启操作后可规划最多 8 个复选框。默认逐步确认，也可限时允许再选最多 3 项。模型需[另行安装](docs/verification.md#本机视觉助手与跨应用实测)。
- **接入已有工作流**　[DeepSeek Harness](Integrations/dsh/) 可绑定原会话，支持改口和排队。[ACP](Integrations/acp.mjs) 创建独立会话，[MCP](Integrations/mcp.mjs) 只共享你选定的目标。[WorkBuddy](Integrations/workbuddy.mjs) 通过本地助理渠道收发文字。[各连接方式如何停止](docs/usage.md#连接方式)
- **边看边说**　macOS 的 [Comni 视频双工](docs/usage.md#视频双工)支持本机语音对话，无法操作桌面。选择并开启 [Gemini Live 或 OpenAI Realtime](docs/usage.md#实时语音) 后，麦克风和指针所在显示器的画面会发往所选服务。两条云端连接目前仅用本地协议替身验证。

## 实测记录

2026 年 12 月 17 日 · Apple Silicon · 32 GiB · macOS 27.0.1 · MiniCPM-o 4.5 Q4_K_M

| 复现命令 | 最近一次记录的结果 |
| --- | --- |
| `make check` | **156** 项 Rust 测试、**94** 项 Node.js 测试通过。另有 8 项需额外环境，默认跳过。应用通过打包和签名校验。 |
| `make test-live` | 真实 DSH 宿主搭配离线模型，两个会话互不串话。取消时移除 2 条待处理消息，剩余 0 条。 |
| `make eval-local` | **8/8** 项任务、**3/3** 项中断通过。任务耗时中位数 **3.09 秒**，P95 **5.25 秒**。 |
| `make eval-apps` | 脚本通过 Finder 和 Numbers 读取测试数据。本机模型在 Chrome 表单中选中对应的 `WEST`，共确认 1 次。默认复现时方向随机。 |

本机评测包含 7 项表单任务和 1 项读屏问答，脚本模拟确认与人声打断。计时从首帧就绪开始，不含模型冷启动。跨应用导航由脚本完成。查看[测试条件、模型路径与已知限制](docs/verification.md#本机视觉助手与跨应用实测)。

## 参与开发

用 `make test` 运行离线测试，无需桌面权限。添加连接器时，从[协议定义](protocol/openskydive.schema.json)和[共享样例](protocol/samples.json)开始。欢迎用中文或英文提交 Issue 和 Pull Request。

[贡献指南](CONTRIBUTING.md) · [构建与评测](docs/usage.md#构建与评测) · [变更记录](CHANGELOG.md) · [行为准则](CODE_OF_CONDUCT.md) · [安全策略](SECURITY.md) · [GPL-3.0-only](LICENSE)
