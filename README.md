# OpenSkydive

**简体中文** · [English](README.en.md) · [接入指南](docs/integrations.md) · [架构](docs/architecture.md) · [贡献指南](CONTRIBUTING.md)

在 macOS 或 Windows 上指向一个控件，用文字或听写告诉 Agent 你想做什么。你可以让它圈出位置，也可以逐步审核它建议的点击、文字输入和滚动。OpenSkydive 可以连接已有的 DeepSeek Harness 宿主会话、创建单独的 ACP 会话，或把桌面工具提供给支持 MCP 的客户端。

**0.3.0 开发版**。默认进入本地回显，截图、MCP 共享、输入操作均默认关闭。首次跑通建议用本地演示和隔离的 DSH 测试。客户端账号、系统授权与验证范围见[实测记录](docs/verification.md)。

**Windows 版尚未在真机上运行过。** 代码已通过 Windows 目标的类型检查，取点、操作、截图和文字识别的实际行为待验证，听写暂不支持。

## 快速开始

应用目标为 macOS 14+ 和 Windows 10 及以上。源码构建需要 Rust 1.90+ 和 [Tauri CLI](https://v2.tauri.app/reference/cli/) 2（`cargo install tauri-cli --version "^2" --locked`）。连接真实客户端和运行完整测试需要 Node.js 22+，免安装 npm 依赖。

```sh
make run                          # macOS：打包并打开应用
cargo run -p openskydive          # Windows，或在 macOS 上不打包直接运行
```

macOS 上的听写和系统授权需要打包后的应用。Windows 快捷键把下文的 `⌃⌥` 换成 `Ctrl+Alt`。

1. 在本地演示中输入「按成交额排序」，按 Return。3 秒内再提交「只看华东区」，只会回显第二句。按 Esc 可停止。
2. 把指针放到另一个应用的控件上，按 `⌃⌥P`。橙色圆圈标明取点位置，窗口显示绑定的控件或屏幕坐标。
3. 需要语音时按 `⌃⌥R`。再次按下结束听写，检查草稿再发送。可在右上角菜单选择普通话或英语。没有可用麦克风时，草稿仍可编辑。连接麦克风并在「系统设置 → 声音 → 输入」中选中它，再按 `⌃⌥R` 即可重试。
4. 点击「连接 Agent」，选择接入方式。开启「局部截图和文字识别」后，新取点可预览局部图像和 OCR。发送前检查「附带目标描述」和「含截图」。
5. 想边说边操作时点「实时语音」（仅 macOS）。麦克风保持开启。把指针放在要滚动的窗口上说「向下滚动」，页面会一直滚到你说「停」。「快一点」「慢一点」调速，「往上翻一点」「往下翻一页」滚一小段，「不对」或「不要向下」这类否定会取消。话没说完就开始动，一有人声会先停住，等听清再继续。滚动需要辅助功能权限，不需要先取点。没有东西在滚动时，说「停」停止当前请求。说「发送」提交草稿，其他内容进入草稿。
6. 实时语音默认只用本机口令，不联网。想让它听懂口令以外的话、看着屏幕回答，可在「设置 → 实时语音引擎」里选 Gemini Live 或 OpenAI Realtime 并填入自己的 API 密钥。选定后「实时语音」按钮会写明服务名，开启期间麦克风的声音和指针所在显示器的画面持续发送给该服务，窗口底部有红字提示，结束实时语音即停止发送。它可以滚动、在屏幕上圈出位置、把任务交给已连接的 Agent。勾选允许后还能提出点击和输入，每一步仍要你确认。密钥只保留到退出应用。这条路径还没有连过真实服务，见[验证记录](docs/verification.md)。
7. 想让 Agent 操作时，取点后打开「单步操作」。只有点击「确认执行一次」才会发出这一步，随后需要重新取点。也可用「预览一步」直接试用。

### 本机视频双工（macOS）

在顶部选择「视频双工」。需要 Node.js 22+ 和已部署的 Comni（MiniCPM-o 4.5，网关仅监听 `127.0.0.1:8006`）。应用不附带模型。若服务未运行，「启动 Comni」会在终端打开 `~/.comni/local/start.command`，请仅在信任该脚本时使用。也可以自行启动服务并点刷新。加载期间可切回「桌面助手」，模型就绪后不会自动采集。

点击「开始共享」，允许屏幕录制和麦克风。**指针所在的整个显示器**（不含本应用）和麦克风声音会持续送给本机服务，移动到另一台显示器会更换共享内容。建议戴耳机。可问「这页是什么颜色？」并在它回答时继续说话。预览是模型收到的间隔画面，不是视频播放器。模型不能操作电脑或调用 Agent。点击「结束共享」或按 `⌃⌥.` 停止；原实时语音设置保留，Comni 服务不会随通话退出。

语音由系统音频设备播放。默认先缓冲约 400 毫秒，按返回节奏在 200–1200 毫秒之间调整。你开口打断时，已排队的回答会停播，屏幕和麦克风保持开启。人声检测依赖音量，外放或环境噪声可能误触发，建议戴耳机。若语音持续生成得比播放慢，缓冲无法消除所有停顿。诊断方法见[运行架构](docs/architecture.md#本机视频双工可选)。

| 快捷键 | 功能 |
| --- | --- |
| `⌃⌥Space` | 显示或隐藏悬浮窗 |
| `⌃⌥P` | 固定当前指针目标并标注，90 秒后失效 |
| `⌃⌥R` | 开始或停止本机听写 |
| `⌃⌥.` | 全局停止，撤销共享与待执行动作，向支持的客户端请求取消 |
| `Esc` | 在主窗口中停止 |

## 连接方式

| 入口 | 作用 | 停止语义 |
| --- | --- | --- |
| DeepSeek Harness · 原会话 | 通过本机宿主插件绑定活动会话，支持执行中改口和排队 | 单独移除本应用的待处理消息，报告宿主是否接受取消 |
| DeepSeek Harness、TRAE、Qoder · ACP | 使用本机 CLI 在指定工作目录创建独立会话，按能力传图 | 发送 `session/cancel`，超时后断开并提示重新连接 |
| WorkBuddy · 本地助理 | 通过 WorkBuddy OpenAPI 向本地助理发送文字，按消息 ID 查询后续回复 | 停止本地等待，外部任务可能继续 |
| MCP 桌面工具 | 在宿主聊天里读取主动共享的目标、标注或提出一步操作 | 立即撤销共享和本地待审操作，宿主自己的工具独立运行 |

TRAE、Qoder 和 WorkBuddy 桌面端均可按[接入指南](docs/integrations.md)配置 stdio MCP。在 Agent 账号上实际运行前，请查阅[已验证和待验证项目](docs/verification.md)。

## 开发与维护

| 命令 | 用途 |
| --- | --- |
| `make build` / `make app` | 构建调试程序或本地签名的 `target/release/bundle/macos/OpenSkydive.app` |
| `make test` | 默认离线测试，包括 Rust 核心与引擎、Vision 和 Node.js 协议测试 |
| `make test-live` | 启动独立 DSH Web 宿主和离线模型，运行双会话联调，需要 `dsh` |
| `make dsh-web` | 启动本机 DSH Web 并临时加载插件，使用当前 DSH 配置 |
| `make mcp-config` | 输出指向本机 Node 和本仓库入口的 MCP 配置 |
| `make format` / `make check` | 格式化 Rust 或运行格式、静态检查、测试、打包、签名校验 |

Windows 安装包用 `cargo tauri build --bundles nsis` 在 `app/` 目录生成。

[core](crates/core/) 管理请求和桌面操作状态，[engine](crates/engine/) 编排全部用例，[platform](crates/platform/) 定义系统能力，由 [platform-macos](crates/platform-macos/) 和 [platform-windows](crates/platform-windows/) 实现。[app](app/) 提供窗口与界面，[Integrations](Integrations/) 存放 DSH、ACP、WorkBuddy 和 MCP 的实现，[protocol](protocol/) 固定它们之间的消息格式。

欢迎提交 Issue 和 Pull Request。请阅读[贡献指南](CONTRIBUTING.md)、[社区行为准则](CODE_OF_CONDUCT.md)、[安全策略](SECURITY.md)和[变更记录](CHANGELOG.md)。

OpenSkydive 采用 [GNU General Public License 第 3 版](LICENSE)，SPDX 标识为 `GPL-3.0-only`。
