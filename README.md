# OpenSkydive

**简体中文** · [English](README.en.md) · [接入指南](docs/integrations.md) · [架构](docs/architecture.md) · [贡献指南](CONTRIBUTING.md)

在 macOS 上指向一个控件，用文字或听写告诉 Agent 你想做什么。你可以让它圈出位置，也可以逐步审核它建议的点击、文字输入和滚动。OpenSkydive 可以连接已有的 DeepSeek Harness 宿主会话、创建单独的 ACP 会话，或把桌面工具提供给支持 MCP 的客户端。

**0.2.1 开发版**。默认进入本地回显，截图、MCP 共享、输入操作均默认关闭。首次跑通建议用本地演示和隔离的 DSH 测试。客户端账号、系统授权与验证范围见[实测记录](docs/verification.md)。

## 快速开始

应用目标为 macOS 14+。源码构建使用带 Swift 6 的 Xcode 16 或更新版本。连接真实客户端和运行完整测试需要 Node.js 22+，免安装 npm 依赖。

```sh
make run
```

1. 在本地演示中输入「按成交额排序」，按 Return。3 秒内再提交「只看华东区」，只会回显第二句。按 Esc 可停止。
2. 把指针放到另一个应用的控件上，按 `⌃⌥P`。橙色圆圈标明取点位置，窗口显示绑定的控件或屏幕坐标。
3. 需要语音时按 `⌃⌥R`。再次按下结束听写，检查草稿再发送。可在右上角菜单选择普通话或英语。没有可用麦克风时，草稿仍可编辑。连接麦克风并在「系统设置 → 声音 → 输入」中选中它，再按 `⌃⌥R` 即可重试。
4. 点击「连接 Agent」，选择接入方式。开启「局部截图和文字识别」后，新取点可预览局部图像和 OCR。发送前检查「附带目标描述」和「含截图」。
5. 想让 Agent 操作时，取点后打开「单步操作」。只有点击「确认执行一次」才会发出这一步，随后需要重新取点。也可用「预览一步」直接试用。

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
| `make build` / `make app` | 构建调试程序或本地签名的 `.build/OpenSkydive.app` |
| `make test` | 默认离线测试，包括 Swift、Vision 和 Node.js 协议测试 |
| `make test-live` | 启动独立 DSH Web 宿主和离线模型，运行双会话与 MCP 联调，需要 `dsh` |
| `make dsh-web` | 启动本机 DSH Web 并临时加载插件，使用当前 DSH 配置 |
| `make mcp-config` | 输出指向本机 Node 和本仓库入口的 MCP 配置 |
| `make format` / `make check` | 格式化 Swift 或运行格式、语法、测试、打包、签名校验 |

[核心层](Sources/OpenSkydiveCore/)管理请求和桌面操作状态，[适配层](Sources/OpenSkydiveAdapters/)负责进程通信，[桌面应用](Sources/OpenSkydive/)提供交互与原生能力。[Integrations](Integrations/) 存放 DSH、ACP、WorkBuddy 和 MCP 的实现。

欢迎提交 Issue 和 Pull Request。请阅读[贡献指南](CONTRIBUTING.md)、[社区行为准则](CODE_OF_CONDUCT.md)、[安全策略](SECURITY.md)和[变更记录](CHANGELOG.md)。

OpenSkydive 采用 [GNU General Public License 第 3 版](LICENSE)，SPDX 标识为 `GPL-3.0-only`。
