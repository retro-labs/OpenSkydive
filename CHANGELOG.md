# Changelog

## [Unreleased]

### Changed

- On macOS, 本机操控 shows the voice button disabled until a window exposes controls. Pressing Control+Option+R too early now shows the next step beside the read button.
- Local video duplex now plays through the default native audio device. Brief bursts are buffered rather than skipped. Speaking cuts queued speech without ending the call; headphones help avoid false interruptions.
- The floating panel uses the system Liquid Glass window material on recent Macs, with separate desktop assistant and video duplex controls.

- The app is rebuilt as a Rust engine with a Tauri 2 window so one code base serves macOS and Windows. The macOS app keeps the 0.2.1 features and shortcuts and is now built with `make app` into `target/release/bundle/macos`.
- Local plugin and MCP connections authenticate with a per-host token from the private directory. A host plugin or MCP entry from 0.2.x cannot reach a 0.3 app, so reload the plugin and copy the MCP configuration again.

### Added

- An optional local MiniCPM-o screen assistant on macOS, with typed tasks, on-device transcription and a session-owned offline model process.
- Ordered checkbox plans with independent evidence checks, visible progress, bounded review grants and native state verification. Speaking or taking over stops subsequent steps.
- Event-driven macOS display capture using ScreenCaptureKit, with snapshot fallback and a fresh capture after each action.
- Opt-in `eval-local`, `eval-video` and `eval-apps` targets. The cross-window evaluation uses a temporary Finder directory, a Numbers spreadsheet and an isolated Chrome profile.

- Opt-in macOS desktop evaluation with a disposable AppKit window and either a reference script or local visual model. JSON reports compare actual clicks, final state, approvals, interruption latency, CPU time and sampled memory usage.
- Optional live control sharing on macOS sends bounded changes to the actionable controls in the window under the pointer. Selection proposals can use native control IDs. Users can authorize up to three more distinct selections for 60 seconds and take over without closing the call.
- Live models can run one background Agent task, query or await its result, and steer or queue work in a bound DSH session. The live panel reports local P95 timing and frame counts. Display changes and manual input wake idle capture. Slow control scans and congested real-time transports have bounded budgets.

- Live models on macOS can request a fresh desktop picture and use its reference for pointing and single-step proposals. A reviewed click or text insertion returns its native outcome and a fresh picture when available. Speech, display changes and stale confirmations invalidate pending steps.
- A live model receives the outcome of its own delegated Agent task. Sending up to 500 characters of a successful reply is opt-in. Manual submissions and replies from previous calls stay outside this channel.

- Local controls (本机操控): read the window under the pointer with Control+Option+K (Ctrl+Alt+K on Windows), search its accessible controls, preview a target with a virtual pointer and review one click, insertion or scroll without connecting an agent. Windows behavior still needs device verification.
- Optional on-device Mandarin voice controls for a window on macOS. Preview as you speak, correct text, pick a match by position and confirm manually. Continuous scrolling needs separate approval for one area, pauses on voice and ends within 15 seconds.
- Local controls understand window scrolling requests such as 滚动窗口 (down) and 把窗口往上滚一点. Replace or clear an existing field with a separate review; 删除北京 only clears the exact value 北京. Ordinary insertion still never implies a whole-field overwrite.
- Optional local screen and voice conversations on macOS with a separately installed Comni (MiniCPM-o 4.5). Check readiness, start sharing explicitly, preview the display and hear answers while speaking. This mode cannot operate the desktop.
- Live voice session on macOS: the microphone stays open, 发送 submits the draft, and other words collect in the draft. Saying 停 stops the scrolling, or the current request when nothing scrolls.
- Voice scrolling: saying 向下滚动 scrolls the window under the pointer until 停, starting while the sentence is still being spoken. 快一点 and 慢一点 change the pace, 一点 and 一页 scroll a fixed distance, any voice holds the scrolling at once, and a correction or a negation cancels it. It needs the Accessibility permission and no picked target. Its delay with a real microphone has not been measured yet.
- Optional realtime model for the live voice session on macOS: choose Gemini Live or OpenAI Realtime in 设置 → 实时语音引擎 and enter your own API key. While the session is on, the microphone and pictures of the display go to that service, and the model can scroll, mark a place on screen, hand a task to the connected agent and, if allowed, propose a click or typing for you to confirm. Live voice stays offline unless a service is chosen. It has not been run against a real service yet.
- Windows build with pointer targeting, reviewed actions, capture and OCR. It has not run on a real machine yet, and dictation is not available there.
- Connectors, the host plugin and the MCP server run on Windows over named pipes, with their files in `%LOCALAPPDATA%\OpenSkydive`.
- `protocol/` documents the bridge messages, desktop intents and the local channel with shared samples.

### Fixed

- On macOS, an unfocused single-line input no longer disappears from voice and text matches just because it only supports whole-field edits. These edits require a confirmed empty field.
- macOS app 0.2.1 checks the hardware input before starting dictation and handles audio setup failures without losing the draft. Retry after connecting a microphone.
- The floating window labels the dictation button directly and avoids the SwiftUI hover tooltips involved in the crash.
- The reply view fits the available window height so the first line stays visible in the compact window.

### Added

- Floating macOS window, global shortcuts, Mandarin and English on-device dictation, pointer targeting, optional ScreenCaptureKit crops and Vision OCR.
- Timed annotations and single-use review for Accessibility press, text insertion and vertical scrolling.
- DeepSeek Harness host plugin for explicit session selection, steering, queueing and scoped cleanup.
- Independent ACP conversations for DeepSeek Harness, TRAE and Qoder, a WorkBuddy local-assistant connector and stdio MCP tools.
- Isolated live-host tests and an [integration verification matrix](docs/verification.md).

### Foundations

- Session core, adapter protocol, offline echo and local app packaging.
- Regression tests, GitHub Actions checks and community contribution guides.
