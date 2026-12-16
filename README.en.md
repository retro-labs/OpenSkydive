# OpenSkydive

[简体中文](README.md) · **English** · [Integrations](docs/integrations.md) · [Architecture](docs/architecture.md) · [Verification](docs/verification.md)

Point at a control on your Mac, type or dictate a request, and ask your agent to mark the screen or suggest a single action. Review each click, text insertion or scroll before it runs. OpenSkydive can attach to an existing DeepSeek Harness host conversation, start a separate ACP session or serve desktop tools to MCP clients.

**0.2.1 development build.** The default local echo needs no account. Screen capture, MCP sharing and desktop input start disabled. The UI is in Simplified Chinese.

## Try it

The app targets macOS 14+. Build with Xcode 16 or later and Swift 6. External clients and the full test suite use Node.js 22+ with no npm dependencies.

```sh
make run
```

1. Submit text and replace it within three seconds in the offline echo demo. Press Esc to stop.
2. Hover over a control in another app and press `Control+Option+P` to mark the target. The snapshot expires after 90 seconds. Optional local OCR uses the area around the pointer. Use the settings menu for screen capture and Accessibility permissions.
3. Toggle on-device dictation with `Control+Option+R`, review the draft and press Return. The menu offers Mandarin and English. If no microphone is available, keep typing or connect one, select it in System Settings → Sound → Input and retry the shortcut.
4. Choose 连接 Agent (Connect Agent). Review the target description and optional image before sending. In single-step mode, a proposal requires one local confirmation. Each execution consumes the target.
5. `Control+Option+Space` toggles the floating window. `Control+Option+.` stops local work, revokes sharing and requests remote cancellation where available.

## Connections

| Connection | Behavior |
| --- | --- |
| DeepSeek Harness host plugin | Run `make dsh-web`, open an existing conversation, then refresh and choose it by ID. Supports steering, queueing and scoped queue cleanup. |
| DeepSeek Harness, TRAE, Qoder | Sign in to the corresponding CLI and select a workspace. ACP starts an independent conversation. Cancellation waits for the agent's response. |
| WorkBuddy | Supply a scoped access token to check availability, post text and read subsequent replies through the local assistant channel. Stop ends polling only. |
| MCP | Run `make mcp-config` or copy the app's settings snippet into a stdio MCP host. Pick and share one target. The first reader can request context, annotations and proposals. The user confirms each action in the app. |

The [verification matrix](docs/verification.md) distinguishes live protocol tests, simulated model replies, vendor sign-in requirements and macOS permissions. Access to a CLI does not imply access to an existing GUI conversation.

## Development

- `make build` compiles the debug executable. `make app` creates the locally signed `.build/OpenSkydive.app`.
- `make test` runs offline Swift and Node tests. `make test-live` runs a real isolated DSH host with a synthetic model, two conversations and an MCP round trip.
- `make format` formats Swift. `make check` validates sources, tests and the app signature.

See the [contributing guide](CONTRIBUTING.md), [code of conduct](CODE_OF_CONDUCT.md), [security policy](SECURITY.md) and [changelog](CHANGELOG.md).

OpenSkydive is licensed under the [GNU General Public License, version 3 only](LICENSE) (`GPL-3.0-only`).
