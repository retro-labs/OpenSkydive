# Changelog

## [Unreleased]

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

- Swift 6 session core, adapter protocol, offline echo and local app packaging.
- Regression tests, GitHub Actions checks and community contribution guides.
