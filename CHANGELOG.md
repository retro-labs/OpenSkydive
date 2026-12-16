# Changelog

## [Unreleased]

### Changed

- The app is rebuilt as a Rust engine with a Tauri 2 window so one code base serves macOS and Windows. The macOS app keeps the 0.2.1 features and shortcuts and is now built with `make app` into `target/release/bundle/macos`.
- Local plugin and MCP connections authenticate with a per-host token from the private directory. A host plugin or MCP entry from 0.2.x cannot reach a 0.3 app, so reload the plugin and copy the MCP configuration again.

### Added

- Windows build with pointer targeting, reviewed actions, capture and OCR. It has not run on a real machine yet, and dictation is not available there.
- Connectors, the host plugin and the MCP server run on Windows over named pipes, with their files in `%LOCALAPPDATA%\OpenSkydive`.
- `protocol/` documents the bridge messages, desktop intents and the local channel with shared samples.

### Fixed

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
