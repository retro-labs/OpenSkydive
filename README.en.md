# OpenSkydive

[简体中文](README.md) · **English** · [Integrations](docs/integrations.md) · [Architecture](docs/architecture.md) · [Verification](docs/verification.md)

Point at a control on macOS or Windows, type or dictate a request, and ask your agent to mark the screen or suggest a single action. Review each click, text insertion or scroll before it runs. OpenSkydive can attach to an existing DeepSeek Harness host conversation, start a separate ACP session or serve desktop tools to MCP clients.

**0.3.0 development build.** The default local echo needs no account. Screen capture, MCP sharing and desktop input start disabled. The UI is in Simplified Chinese.

**The Windows build has not run on a real machine yet.** It type-checks for the Windows target. Targeting, actions, capture and OCR are unverified there, and dictation is not supported.

## Try it

The app targets macOS 14+ and Windows 10 or later. Build with Rust 1.90+ and the [Tauri CLI](https://v2.tauri.app/reference/cli/) 2 (`cargo install tauri-cli --version "^2" --locked`). External clients and the full test suite use Node.js 22+ with no npm dependencies.

```sh
make run                          # macOS: bundle and open the app
cargo run -p openskydive          # Windows, or macOS without bundling
```

Dictation and system permissions on macOS need the bundled app. On Windows the shortcuts below use `Ctrl+Alt` in place of `Control+Option`.

1. Submit text and replace it within three seconds in the offline echo demo. Press Esc to stop.
2. Hover over a control in another app and press `Control+Option+P` to mark the target. The snapshot expires after 90 seconds. Optional local OCR uses the area around the pointer. Use the settings menu for screen capture and Accessibility permissions.
3. Toggle on-device dictation with `Control+Option+R`, review the draft and press Return. The menu offers Mandarin and English. If no microphone is available, keep typing or connect one, select it in System Settings → Sound → Input and retry the shortcut.
4. Choose 实时语音 (Live voice, macOS only) to keep the microphone open. Hover over the window to scroll and say 向下滚动: it scrolls until you say 停. 快一点 and 慢一点 change the pace, 往上翻一点 or `scroll down a page` moves a fixed distance, and 不对 or 不要… cancels. Scrolling starts before the sentence ends, and any voice holds it until the words are clear. It needs the Accessibility permission and no picked target. With nothing scrolling, 停 stops the running request. 发送 submits the draft, and other words go to the draft.
5. Live voice stays on this machine by default. To let it understand more than the fixed commands and answer about what is on screen, open 设置 → 实时语音引擎 (Settings → Live voice engine), choose Gemini Live or OpenAI Realtime and enter your own API key. The live voice button then names the service. While the session is on, the microphone and pictures of the display under the pointer go to that service, a red note at the bottom of the window says so, and ending the session stops it. The model can scroll, mark a place on screen and hand a task to the connected agent. If you allow it, it can also propose a click or typing, with individual review by default. The key is kept until the app quits. This path has not been run against a real service yet, see the [verification matrix](docs/verification.md).
6. Choose 连接 Agent (Connect Agent). Review the target description and optional image before sending. In single-step mode, a proposal requires one local confirmation. Each execution consumes the target.
7. `Control+Option+Space` toggles the floating window. `Control+Option+.` stops local work, revokes sharing and requests remote cancellation where available.

## Local MiniCPM-o assistant on macOS

Choose **MiniCPM-o · 本机视觉** in Settings → 实时语音引擎. Enable checkbox proposals if needed. Start the live session, point at a window and ask about the screen or type a request such as `依次勾选华南、华东、西南`. Typed requests stay bound to this local session even if it ends while you are sending. Replies are text. The separate Comni mode still handles voice playback.

Check the window and the ordered list before granting any input. A plan contains up to eight distinct, readable checkboxes. Already checked items are skipped. A recommendation must match accessible static text in that window. Each step is verified against the native state before the next one starts.

Requires Node.js 22+, Screen Recording, and a separate [local model installation](docs/verification.md#本机视觉助手与跨应用实测). Selection also needs Accessibility. If on-device speech recognition is unavailable, type instead. The connector launches its own offline `llama-server` on a random loopback port and closes it on hangup.

## Multi-step live assistance on macOS

Enable click and typing proposals in Settings → Live voice engine. Try asking the model to filter a table to South China and sort by sales in descending order. By default you confirm each step in the window. After execution, the model receives a result and a refreshed picture when available. An accepted action still needs its effect checked. Speaking up or switching displays invalidates a pending proposal. An input already handed to the system cannot be undone.

- **Control sharing** is off by default. Enabling it sends the names, roles, positions and supported actions of up to 48 actionable controls in the window under the pointer. This requires Screen Recording and Accessibility. Field values are excluded from the control list but can be visible in screenshots.
- **Limited selection** is available when the model proposes a checkbox or radio button by ID and the window has other eligible choices. You may approve the first click and up to three additional distinct choices in that window for up to 60 seconds. Regular buttons and typing still need individual approval. Speech, a manual click, scrolling or a keystroke ends the grant.
- **我来接管 (Take over)** pauses new model actions and delegations. The call, screen sharing and an existing Agent task continue. 恢复单步 returns to individual approval after a fresh observation. Global stop also ends the call and requests cancellation of current work.
- **Background delegation** lets one bound Agent work while the live model continues using desktop tools. Only status is shared by default. You can opt in to sending the first 500 characters of a successful reply. Replies to manual submissions and earlier calls are excluded.

ScreenCaptureKit supplies changed frames at up to 4 fps with a single pending frame. Snapshots take over if the stream fails. Actions always get a fresh capture. The panel shows frames sent, duplicates skipped and local P95 timings for capture and execution with refresh over the last 64 samples. These timings exclude user review and cloud inference.

## Local controls without an agent

Point at another app's window and press `Control+Option+K` (`Ctrl+Alt+K` on Windows), or open 本机操控 and choose 3 秒后读取 to move there within three seconds. On macOS, grant Accessibility first. Finish any active task or voice session first. Entering this mode clears the assistant's picked target and MCP share. No screenshots, microphone, model or agent connection are needed; control labels and commands stay local.

- Search by label, role (`按钮` for buttons), or original snapshot number (`#3`). Try `点击保存` (click Save), `输入 #3 北京` (insert 北京 into field 3), `向下滚动` (scroll down) or `上滚 #1` (scroll up in area 1). Read-only rows can only be highlighted.
- Use the arrow keys or select a row to resolve matches. The blue outline and virtual pointer leave the real cursor alone. 跟随指针 tracks the pointer over matching controls; press the pick shortcut to pin one. The action buttons fill in a command for that row.
- Return previews. Check the window, action and text, then choose 确认执行一次 or press `Ctrl+Return` in the command field. Esc clears the snapshot and revokes pending actions. It cannot undo input already dispatched to the OS.
- `输入` inserts text. On macOS it will not overwrite an unfocused field that only supports whole-value writes. To edit existing text, use `把城市输入框改成上海` (replace the City field) or `清空城市输入框` (clear it). `删除北京` clears a field only when its entire value is 北京. Check the target before confirming replacement or clearing.
- Read again after any UI change, after 90 seconds or after one confirmed action. 部分 means only a partial tree was available. Move the panel away from the control if necessary. An accepted action is not proof of the intended effect.

### Voice controls (macOS, Mandarin)

If 语音操控 is disabled, point at the target window and press `Control+Option+K`, or click 3 秒后读取 and move the pointer there. **Once the control list appears**, click 语音操控 or press `Control+Option+R`. Pressing it early shows a reminder, not a queued microphone request. Allow Microphone and Speech Recognition. This uses only on-device Mandarin recognition, regardless of the assistant's dictation language or realtime service. If unavailable, use the keyboard.

- Say `点击保存按钮` (click Save). The pointer previews while you speak. When several controls match, say `第二个` (second match), or `点击三号` (snapshot number 3). `点这个` refers to the selected control. Correct yourself with `点击保存，不对，点击取消`.
- `输入北京` previews insertion. Before confirming, `改成南京` and `追加南站` revise the proposed insertion. After reading again, `改成南京` or `把输入框的内容改成南京` previews replacing the entire field. Further speech revokes an outstanding review; only manual confirmation can execute it. Conversation stays out of the assistant draft.
- `滚动窗口` previews a downward scroll; `把窗口往上滚一点` previews scrolling up. Confirm once or explicitly allow continuous scrolling in that one area for up to 15 seconds. A voice pauses it. Say `继续`, `快一点`, `慢一点` or `向上滚动` to resume, change pace or reverse. `停` ends scrolling or withdraws a preview. Use `Control+Option+.` or Esc to stop without waiting for recognition.
- Toggle the microphone off with the same shortcut. Editing the command, confirming a single action, ending a run, reading again, snapshot expiry or exiting local controls also ends voice control.

## Local video duplex (macOS)

Open 视频双工. This requires Node.js 22+ and a separate Comni installation (MiniCPM-o 4.5, gateway bound to `127.0.0.1:8006`). If offline, 启动 Comni opens `~/.comni/local/start.command` in Terminal; only do this if you trust that script. Alternatively start the service yourself and refresh. Loading never starts capture.

Choose 开始共享 and grant Screen Recording and Microphone access. The microphone and **the entire display under the pointer**, excluding OpenSkydive, go to the local model. Moving between displays changes the shared display. Use headphones. You can talk over the spoken reply; the preview shows sampled frames. This model has no desktop or Agent tools. 结束共享 or `Control+Option+.` ends the call without stopping the separate Comni service or replacing your live voice settings.

Speech plays through the default native output with an initial 400 ms buffer, adapting between 200 and 1200 ms. Speaking interrupts queued speech without ending capture. Voice detection uses loudness: use headphones to avoid triggering it with the model's own voice. Sustained slower-than-real-time generation can still cause gaps.

## Connections

| Connection | Behavior |
| --- | --- |
| DeepSeek Harness host plugin | Run `make dsh-web`, open an existing conversation, then refresh and choose it by ID. Supports steering, queueing and scoped queue cleanup. |
| DeepSeek Harness, TRAE, Qoder | Sign in to the corresponding CLI and select a workspace. ACP starts an independent conversation. Cancellation waits for the agent's response. |
| WorkBuddy | Supply a scoped access token to check availability, post text and read subsequent replies through the local assistant channel. Stop ends polling only. |
| MCP | Run `make mcp-config` or copy the app's settings snippet into a stdio MCP host. Pick and share one target. The first reader can request context, annotations and proposals. The user confirms each action in the app. |

The [verification matrix](docs/verification.md) distinguishes live protocol tests, simulated model replies, vendor sign-in requirements and macOS permissions. Access to a CLI does not imply access to an existing GUI conversation.

## Development

- `make build` compiles the debug executable. `make app` creates the locally signed `target/release/bundle/macos/OpenSkydive.app`. On Windows, run `cargo tauri build --bundles nsis` in `app/`.
- `make test` runs offline Rust and Node tests. `make test-live` runs a real isolated DSH host with a synthetic model and two conversations.
- On macOS, `make eval-video` checks an in-memory display frame. `make eval-local` exercises the production local provider against an AppKit window. `make eval-apps` uses a disposable CSV and a fresh Chrome profile to exercise Finder, Numbers and Chrome. See [verification](docs/verification.md) for permissions and measured scope.
- On macOS, `make eval-desktop` runs a scripted baseline against a disposable AppKit window. `make eval-model` uses a local MiniCPM-o 4.5 model to plan selections from the window image and available controls. Both require Swift, Accessibility and Screen Recording for the terminal. Only the fixture is captured. Reviews and audio are simulated. Keep the window visible. Use `EVAL_ROUNDS=3` to repeat the scenarios. JSON reports go to `target/evaluation/`. See the [setup and measurement details](docs/verification.md#原生窗口与本地模型评测).
- `make format` formats Rust. `make check` validates sources, tests and the app signature.
- [core](crates/core/) and [engine](crates/engine/) hold the product logic, [platform](crates/platform/) defines what each system must provide, [app](app/) is the window, and [protocol](protocol/) fixes the messages exchanged with [Integrations](Integrations/).

See the [contributing guide](CONTRIBUTING.md), [code of conduct](CODE_OF_CONDUCT.md), [security policy](SECURITY.md) and [changelog](CHANGELOG.md).

OpenSkydive is licensed under the [GNU General Public License, version 3 only](LICENSE) (`GPL-3.0-only`).
