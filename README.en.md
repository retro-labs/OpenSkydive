<h1 align="center">
  <img src="docs/assets/openskydive.svg" width="100%" alt="OpenSkydive: open-source alternative to OpenAI Skydive, a desktop AI assistant that controls your computer with a local model">
</h1>

<p align="center">
  <strong>The open-source OpenAI Skydive alternative. Control your computer with a local model, no API key required.</strong><br>
  Point at a control and say what you want to do. Preview and approve each step, and take over at any time.
</p>

<p align="center">
  <a href="https://github.com/retro-labs/OpenSkydive/actions/workflows/ci.yml"><img src="https://github.com/retro-labs/OpenSkydive/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
  <a href="Cargo.toml"><img src="https://img.shields.io/badge/Rust-1.90%2B-c16e50?logo=rust&amp;logoColor=white" alt="Rust 1.90+"></a>
  <a href="app/src-tauri/Cargo.toml"><img src="https://img.shields.io/badge/Tauri-2-137e91?logo=tauri&amp;logoColor=24c8db" alt="Tauri 2"></a>
  <a href="Integrations/"><img src="https://img.shields.io/badge/Node.js-22%2B-358353?logo=nodedotjs&amp;logoColor=83d398" alt="Node.js 22+"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-GPL--3.0--only-375ab3" alt="GPL-3.0-only"></a>
</p>

<p align="center">
  <a href="README.md">简体中文</a> · <strong>English</strong>　｜　<a href="#quick-start">Quick start</a> · <a href="#openskydive-vs-openai-skydive">vs. OpenAI Skydive</a> · <a href="docs/usage.en.md">User guide</a> · <a href="docs/architecture.md">Architecture</a> · <a href="#faq">FAQ</a>
</p>

**OpenSkydive is an open-source alternative to [OpenAI Skydive](https://openai.com/index/meet-skydive/)**: a desktop AI assistant (computer use agent) that understands spoken or typed requests, reads the screen and native controls, and clicks or checks boxes for you. Its vision model, MiniCPM-o 4.5, runs on your machine through llama.cpp's `llama-server`. You do not need an OpenAI, Gemini or any other cloud API key, and your screen never leaves your computer.

## Why OpenSkydive

- **Local model, no API key.** Many open-source computer use agents still ask for an OpenAI or Gemini API key. OpenSkydive answers screen questions and plans actions with a local [MiniCPM-o 4.5 GGUF model](#local-model-setup). The model process listens only on `127.0.0.1` and works offline.
- **Private by default.** In local mode, screenshots, audio and inference stay on your machine. Screen capture, MCP sharing and desktop input start disabled. Cloud voice services are opt-in.
- **Approve every step, take over any time.** OpenSkydive highlights the target control and waits for approval. After each click it reads the native state and stops if it cannot verify the change. Press `Esc` or start speaking to interrupt.
- **Open and auditable.** GPL-3.0 licensed, built on a Rust engine and a Tauri 2 desktop app. The code and the [test results](#verification) are public and reproducible.

## OpenSkydive vs. OpenAI Skydive

| | OpenAI Skydive | OpenSkydive |
| --- | --- | --- |
| Source code | Closed | Open source (GPL-3.0) |
| Where the model runs | OpenAI cloud | Your machine: MiniCPM-o 4.5 on `llama-server` |
| Account and API key | Paid ChatGPT plan | None in local mode |
| Screen and voice data | Streamed to OpenAI | Stays on your machine in local mode |
| Platforms | ChatGPT desktop app for Mac | macOS 14+; partial Windows 10+ |
| How actions run | Real-time, autonomous | Preview, then approve; optional time-limited grants |
| Connects to other agents | — | DeepSeek Harness, ACP, MCP, WorkBuddy |

OpenAI Skydive details come from the [OpenAI announcement](https://openai.com/index/meet-skydive/), the [Help Center](https://help.openai.com/en/articles/20001745-using-skydive-on-your-mac) and [TechCrunch](https://techcrunch.com/2026/12/14/openais-skydive-offers-high-speed-voice-controlled-computer-use/). OpenSkydive currently covers a narrower set of tasks; see [What it can do](#what-it-can-do).

## What it can do

> **Say one sentence. It finishes the task on your computer in several steps and shows you each step first.**
>
> Say a window has a list of region checkboxes, and you ask: “Check South China, East China and Southwest China, in that order.”
>
> 1. The local model reads the screen and lists a plan: South China first, then East China, then Southwest China.
> 2. Once you approve, it starts clicking and skips boxes that are already checked.
> 3. After each click, it checks that the box is really checked. If not, it stops instead of clicking on.
>
> This is a [macOS test case](Tests/Integration/fixtures/desktop-eval.mjs) that runs fully offline.

- **See the screen and act with a local model.** On macOS, [MiniCPM-o](docs/usage.en.md#local-vision) answers questions about your screen. Enable actions to plan up to eight checkbox selections. Approve each step or grant up to three additional selections for a limited time.
- **Control windows without a model.** [Local controls](docs/usage.en.md#local-controls) inspect one window through the accessibility API, with no screenshots and no model. On macOS you can issue Mandarin voice commands and correct yourself mid-sentence.
- **Connect the agent you already use.** Attach to a [DeepSeek Harness](Integrations/dsh/) conversation to steer or queue work. Start a separate session over [ACP](Integrations/acp.mjs), share a selected target over [MCP](Integrations/mcp.mjs), or exchange text through [WorkBuddy](Integrations/workbuddy.mjs). [How stopping works](docs/usage.en.md#connections)
- **Talk while sharing.** On macOS, [Comni](docs/usage.en.md#video-duplex) supports local voice conversations without desktop tools. You can also opt in to [Gemini Live or OpenAI Realtime](docs/usage.en.md#live-voice), which sends microphone audio and the display under the pointer to the selected service. Both cloud connectors are optional and have only been tested with local protocol stubs.

## Quick start

**0.3.0 development build** · Start on macOS 14+ with Rust 1.90+ and the [Tauri CLI 2](https://v2.tauri.app/reference/cli/). Connectors and the full test suite also need Node.js 22+. No `npm install` is needed. The UI is in Simplified Chinese.

```sh
git clone https://github.com/retro-labs/OpenSkydive.git
cd OpenSkydive
cargo install tauri-cli --version "^2" --locked
make run
```

**Try local echo.** Submit “Sort by sales” and then “East China only” within three seconds. Only the second request comes back. Press `Esc` to stop. The demo needs no account, model or desktop permissions.

**Try a real control.** Point at another window and press `Control+Option+K` to read its controls. Enter `点击保存` (click Save) for a button labeled 保存 and press Return to preview the target. Only manual approval executes the action. macOS requires Accessibility permission. `Control+Option+.` stops local work and revokes sharing. [All shortcuts](docs/usage.en.md#shortcuts)

**Windows 10+** users can run `cargo run -p openskydive` from the repository root. Use `Ctrl+Alt` for shortcuts. The Windows target type-checks but has not been tested on an interactive desktop. Dictation and local vision actions are unavailable. [Platform differences](docs/architecture.md#两个系统的差异)

## Local model setup

The local vision assistant uses MiniCPM-o 4.5 Q4_K_M with an F16 vision projector (GGUF), served by llama.cpp's `llama-server`. OpenSkydive does not download models. Install them yourself and place them at the default paths, or set these environment variables when you launch the app:

| Variable | Default path |
| --- | --- |
| `OSD_LLAMA_SERVER` | `/Applications/Ollama.app/Contents/Resources/llama-server` |
| `OSD_MINICPM_GGUF` | `~/Models/MiniCPM-o-4_5-gguf/MiniCPM-o-4_5-Q4_K_M.gguf` |
| `OSD_MINICPM_VISION` | `~/Models/MiniCPM-o-4_5-gguf/vision/MiniCPM-o-4_5-vision-F16.gguf` |

Each session starts its own `llama-server` on a random `127.0.0.1` port and shuts it down when the session ends. Screen Recording permission is required, and checkbox actions also need Accessibility permission. [Test setup and known limitations](docs/verification.md#本机视觉助手与跨应用实测)

## Verification

December 17, 2026 · Apple Silicon · 32 GiB · macOS 27.0.1 · MiniCPM-o 4.5 Q4_K_M

| Reproduce | Last recorded run |
| --- | --- |
| `make check` | **156** Rust and **94** Node.js tests passed. Eight opt-in Rust tests were skipped. App packaging and signature verification passed. |
| `make test-live` | Two isolated conversations on a real DSH host with an offline model. Cancellation removed two queued messages and left none pending. |
| `make eval-local` | **8/8** tasks and **3/3** interruption cases passed. Median task time **3.09 s**, P95 **5.25 s**. |
| `make eval-apps` | A script read test data through Finder and Numbers. The local model selected `WEST` in a Chrome form with one approval. The command picks a random direction by default. |

The local evaluation covered seven form tasks and one screen question. A script supplied approvals and simulated speech interruptions. Timing started at the first ready frame and excluded model startup. The cross-app script handled navigation. See [setup, model paths and limitations](docs/verification.md#本机视觉助手与跨应用实测).

## Tech stack

| Technology | What it does |
| --- | --- |
| **Rust 2024 · Tokio** | The [core](crates/core/) tracks sessions, approvals and selection plans. The [engine](crates/engine/) processes events in order and discards late results from stopped or replaced requests. |
| **Tauri 2 · JavaScript** | The [desktop app](app/) provides global shortcuts, transparent overlays and action previews. The [UI](app/ui/) loads static files directly, with no frontend build step. |
| **Native desktop APIs** | [macOS](crates/platform-macos/) uses Accessibility, ScreenCaptureKit, Vision and Speech. [Windows](crates/platform-windows/) uses UI Automation, GDI and Windows OCR. Native handles stay inside the [platform layer](crates/platform/). |
| **MiniCPM-o 4.5 · llama.cpp** | The [local vision connector](Integrations/minicpm.mjs) starts a dedicated `llama-server` on loopback for each session. Screen Q&A and checkbox planning work offline. |
| **Node.js · JSON Schema** | [Connectors](Integrations/) exchange newline-delimited JSON with Rust through a [process bridge](crates/bridge/). Both test suites use the same [protocol fixtures](protocol/samples.json) for session binding, action requests and results. |

## FAQ

**Is OpenSkydive an official OpenAI project?**
No. OpenSkydive is an independent open-source project with no affiliation with OpenAI. It targets the same use case as OpenAI Skydive.

**Do I need an OpenAI or Gemini API key?**
No. Local controls and the local vision assistant run entirely on your machine without an account or API key. You only need credentials if you opt in to Gemini Live or OpenAI Realtime voice.

**Are my screenshots uploaded to the cloud?**
Not in local mode. MiniCPM-o runs on a local `llama-server` bound to loopback. Screen capture, MCP sharing and desktop input start disabled.

**Does OpenSkydive work on Windows?**
Partially. Windows 10+ runs the app and local controls with `Ctrl+Alt` shortcuts. The Windows target type-checks but has not been tested on an interactive desktop. Dictation and local vision actions are unavailable.

**Can I use a different local model?**
The vision connector has been tested with MiniCPM-o 4.5 GGUF. You can point the environment variables at other model and `llama-server` paths, but other models are untested.

**How is OpenSkydive different from OpenAI Skydive?**
OpenAI Skydive is a closed cloud service that requires a paid ChatGPT plan and streams your screen and voice to OpenAI. OpenSkydive is open source, runs a local model without an API key, and asks for approval before each action. It currently handles a narrower set of tasks. [Full comparison](#openskydive-vs-openai-skydive)

## Contributing

Run `make test` offline without desktop permissions. For new connectors, start with the [protocol schema](protocol/openskydive.schema.json) and [shared fixtures](protocol/samples.json). Issues and pull requests are welcome in English or Chinese.

[Contributing guide](CONTRIBUTING.md) · [Build and evaluation](docs/usage.en.md#build-and-evaluation) · [Changelog](CHANGELOG.md) · [Code of conduct](CODE_OF_CONDUCT.md) · [Security](SECURITY.md) · [GPL-3.0-only](LICENSE)

<sub>OpenSkydive is not affiliated with or endorsed by OpenAI. OpenAI, ChatGPT and Skydive are product names or trademarks of OpenAI.</sub>
