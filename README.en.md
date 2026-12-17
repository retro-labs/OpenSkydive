<h1 align="center">
  <img src="docs/assets/openskydive.svg" width="100%" alt="OpenSkydive">
</h1>

<p align="center">
  <strong>Point at a control. Say what you want to do.</strong><br>
  An open-source desktop assistant for local models and connected agents.<br>
  Review each action and take over at any time.
</p>

<p align="center">
  <a href="https://github.com/retro-labs/OpenSkydive/actions/workflows/ci.yml"><img src="https://github.com/retro-labs/OpenSkydive/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
  <a href="Cargo.toml"><img src="https://img.shields.io/badge/Rust-1.90%2B-c16e50?logo=rust&amp;logoColor=white" alt="Rust 1.90+"></a>
  <a href="app/src-tauri/Cargo.toml"><img src="https://img.shields.io/badge/Tauri-2-137e91?logo=tauri&amp;logoColor=24c8db" alt="Tauri 2"></a>
  <a href="Integrations/"><img src="https://img.shields.io/badge/Node.js-22%2B-358353?logo=nodedotjs&amp;logoColor=83d398" alt="Node.js 22+"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-GPL--3.0--only-375ab3" alt="GPL-3.0-only"></a>
</p>

<p align="center">
  <a href="README.md">简体中文</a> · <strong>English</strong>　｜　<a href="#quick-start">Quick start</a> · <a href="docs/usage.en.md">User guide</a> · <a href="docs/architecture.md">Architecture</a> · <a href="docs/integrations.md">Integrations</a> · <a href="#verification">Verification</a>
</p>

> **“Select South China, East China and Southwest China, in that order.”**
>
> In this [macOS test case](Tests/Integration/fixtures/desktop-eval.mjs), MiniCPM-o reads the screen and proposes a plan. Rust checks the names and order against your request. Once you approve, OpenSkydive skips checked boxes and reads the native state after each click. If the UI lags, it retries the read and stops if it cannot verify the change.

## Core stack

| Technology | What it does |
| --- | --- |
| **Rust 2024 · Tokio** | The [core](crates/core/) tracks sessions, approvals and selection plans. The [engine](crates/engine/) processes events in order and discards late results from stopped or replaced requests. |
| **Tauri 2 · JavaScript** | The [desktop app](app/) provides global shortcuts, transparent overlays and action previews. The [UI](app/ui/) loads static files directly, with no frontend build step. |
| **Native desktop APIs** | [macOS](crates/platform-macos/) uses Accessibility, ScreenCaptureKit, Vision and Speech. [Windows](crates/platform-windows/) uses UI Automation, GDI and Windows OCR. Native handles stay inside the [platform layer](crates/platform/). |
| **MiniCPM-o 4.5 · GGUF** | The [local vision connector](Integrations/minicpm.mjs) starts a dedicated `llama-server` on loopback for each session. Screen Q&A and checkbox planning work offline. |
| **Node.js · JSON Schema** | [Connectors](Integrations/) exchange newline-delimited JSON with Rust through a [process bridge](crates/bridge/). Both test suites use the same [protocol fixtures](protocol/samples.json) for session binding, action requests and results. |

## Quick start

**0.3.0 development build** · Start on macOS 14+ with Rust 1.90+ and the [Tauri CLI 2](https://v2.tauri.app/reference/cli/). Connectors and the full test suite also need Node.js 22+. No `npm install` is needed. The UI is in Simplified Chinese.

```sh
git clone https://github.com/retro-labs/OpenSkydive.git
cd OpenSkydive
cargo install tauri-cli --version "^2" --locked
make run
```

**Try local echo.** Submit “Sort by sales” and then “East China only” within three seconds. Only the second request comes back. Press `Esc` to stop. The demo needs no account, model or desktop permissions. Screen capture, MCP sharing and desktop input start disabled.

**Try a real control.** Point at another window and press `Control+Option+K` to read its controls. Enter `点击保存` (click Save) for a button labeled 保存 and press Return to preview the target. Only manual approval executes the action. macOS requires Accessibility permission. `Control+Option+.` stops local work and revokes sharing. [All shortcuts](docs/usage.en.md#shortcuts)

**Windows 10+** users can run `cargo run -p openskydive` from the repository root. Use `Ctrl+Alt` for shortcuts. The Windows target type-checks but has not been tested on an interactive desktop. Dictation and local vision actions are unavailable. [Platform differences](docs/architecture.md#两个系统的差异)

## Choose a workflow

- **Work locally.** Use [local controls](docs/usage.en.md#local-controls) to inspect one window without screenshots or a model. On macOS you can issue Mandarin commands and correct yourself mid-sentence.
- **Ask about your screen.** On macOS, [MiniCPM-o](docs/usage.en.md#local-vision) answers questions. Enable actions to plan up to eight checkbox selections. Approve each step or grant up to three additional selections for a limited time. [Install the model separately](docs/verification.md#本机视觉助手与跨应用实测).
- **Connect your agent.** Attach to a [DeepSeek Harness](Integrations/dsh/) conversation to steer or queue work. Start a separate session over [ACP](Integrations/acp.mjs), share a selected target over [MCP](Integrations/mcp.mjs), or exchange text through [WorkBuddy](Integrations/workbuddy.mjs). [How stopping works](docs/usage.en.md#connections)
- **Talk while sharing.** On macOS, [Comni](docs/usage.en.md#video-duplex) supports local voice conversations without desktop tools. Starting a [Gemini Live or OpenAI Realtime](docs/usage.en.md#live-voice) session sends microphone audio and the display under the pointer to the selected service. Both cloud connectors have only been tested with local protocol stubs.

## Verification

December 17, 2026 · Apple Silicon · 32 GiB · macOS 27.0.1 · MiniCPM-o 4.5 Q4_K_M

| Reproduce | Last recorded run |
| --- | --- |
| `make check` | **156** Rust and **94** Node.js tests passed. Eight opt-in Rust tests were skipped. App packaging and signature verification passed. |
| `make test-live` | Two isolated conversations on a real DSH host with an offline model. Cancellation removed two queued messages and left none pending. |
| `make eval-local` | **8/8** tasks and **3/3** interruption cases passed. Median task time **3.09 s**, P95 **5.25 s**. |
| `make eval-apps` | A script read test data through Finder and Numbers. The local model selected `WEST` in a Chrome form with one approval. The command picks a random direction by default. |

The local evaluation covered seven form tasks and one screen question. A script supplied approvals and simulated speech interruptions. Timing started at the first ready frame and excluded model startup. The cross-app script handled navigation. See [setup, model paths and limitations](docs/verification.md#本机视觉助手与跨应用实测).

## Contributing

Run `make test` offline without desktop permissions. For new connectors, start with the [protocol schema](protocol/openskydive.schema.json) and [shared fixtures](protocol/samples.json). Issues and pull requests are welcome in English or Chinese.

[Contributing guide](CONTRIBUTING.md) · [Build and evaluation](docs/usage.en.md#build-and-evaluation) · [Changelog](CHANGELOG.md) · [Code of conduct](CODE_OF_CONDUCT.md) · [Security](SECURITY.md) · [GPL-3.0-only](LICENSE)
