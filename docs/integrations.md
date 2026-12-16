# 客户端接入指南

## 在现有 DeepSeek Harness 对话中工作

在仓库根目录执行 `make dsh-web`。这会生成 `.build/openskydive.patch.yml`，把本地插件作为 `--patch` 加到本次 `dsh web` 启动参数中。它使用当前用户的 DSH 配置，不改写配置文件。打开两个对话，再运行 `make run`。选择「连接 Agent → DeepSeek Harness · 原会话 → 刷新」，按工作目录和会话 ID 选择一条。列表只包含该宿主中有活动 Agent 的会话。

- 空闲时发送首条消息。运行时输入补充并点「改口」，或点「排队」留给后续轮次。
- 点「停止」后，插件按本次请求 ID 查找 `nextStep` 和 `nextTurn`，只删除属于本次运行的待处理项。宿主接收取消与撤销已经发出的操作是两件事。
- 在原窗口另发一条用户消息时，插件停止跟随，避免把别人的下一条回复当成本次结果。新会话或重启后的宿主需要重新绑定。

已运行的独立桌面应用需要在**同一个宿主**加载插件。支持本地插件包的配置可选择仓库内的 [Integrations/dsh](../Integrations/dsh/) 目录，重启该宿主后刷新。已验证的是 DSH Web 宿主和 `--patch` 途径。单独运行 `make dsh-web` 不会把插件装进另一个已运行的桌面进程。

无需模型账号的验证命令为 `make test-live`。它创建临时配置和两个合成会话，用离线提供方回答，结束后删除临时数据。不要把测试用的 `fixtures/dsh-host.mjs` 安装到日常配置中。

## ACP 独立会话

在终端安装并登录所选客户端，确保启动 OpenSkydive 的环境能找到下面的命令。若从 Finder 启动时找不到自定义路径，可在终端从项目目录执行 `target/release/bundle/macos/OpenSkydive.app/Contents/MacOS/OpenSkydive` 以继承当前 PATH。Windows 上通过 npm 安装的命令行客户端是 `.cmd` 脚本，连接器经由 `cmd.exe` 启动它们。

| 客户端 | 启动命令 | 隔离探测命令 |
| --- | --- | --- |
| DeepSeek Harness | `dsh --profile acp` | `node Tests/Integration/probe.mjs dsh` |
| TRAE | `traecli acp serve` | `node Tests/Integration/probe.mjs trae` |
| Qoder | `qoder --acp` | `node Tests/Integration/probe.mjs qoder` |

选择「连接 Agent」，选择相应的 ACP 项，选择工作目录，点击「连接」。应用发送 `initialize` 和 `session/new`，同一次连接内的后续请求复用同一个会话 ID。图片只有在宿主声明支持图片且用户选中「含截图」时才会发送。收到需要客户端审批的请求时，当前版本回复取消。需要交互式工具审批的任务建议在宿主原窗口完成。

隔离探测使用空白临时 HOME，不发送模型任务。TRAE 或 Qoder 返回 `-32000` 时，表示探测环境缺少登录态。正常连接使用当前用户环境。参考 [ACP 协议](https://agentclientprotocol.com/protocol/prompt-turn)、[TRAE CLI](https://docs.trae.cn/cli_agent-client-protocol.md) 和 [Qoder ACP](https://docs.qoder.com/cli/acp)。

## 让 WorkBuddy、TRAE、Qoder 或其他桌面客户端调用 MCP

1. 在应用右上角菜单选择「复制 MCP 配置」，或从项目根目录执行 `make mcp-config`。前者指向应用包中的脚本，后者指向源码目录。移动应用或源码后需要重新生成。
2. 在 WorkBuddy 的 MCP 设置、TRAE 的 MCP 服务或 Qoder 的连接器中新增本地 stdio 服务。支持 JSON 的客户端可合并输出的 `mcpServers.openskydive` 项。分项表单使用 `command` 作为命令、`args` 作为参数。不要覆盖已有服务。
3. 回到 OpenSkydive，取点并点击「共享给 MCP」。默认共享目标描述和已有的 OCR。勾选「含截图」后才会附加局部 JPEG。共享限定为第一个成功读取的本机 MCP 进程，最长 90 秒。
4. 在原聊天里输入「调用 openskydive_context，按返回的目标 ID 用 openskydive_highlight 圈出指针位置」。在需要操作时，先开启「单步操作」，让宿主调用 `openskydive_propose`。切回 OpenSkydive 核对目标和动作，选择确认或拒绝。
5. 点击「撤销 MCP 共享」或按全局停止快捷键。停止后同一目标 ID 的新调用应被拒绝。

| 工具 | 参数 | 结果 |
| --- | --- | --- |
| `openskydive_context` | `{}` | 用户共享的目标 ID、局部尺寸、指针位置、文字和可选 JPEG |
| `openskydive_highlight` | `target`、可选 `label` 和成对的 `x`、`y` | 显示 4 秒标注。坐标相对区域左上角，范围 0 到 1，省略时标注原指针位置 |
| `openskydive_propose` | `target`、`action`，输入动作还需 `text` | 提交 `click`、`type`、`scrollUp` 或 `scrollDown`，只返回待审状态 |

MCP 仅提供桌面工具。宿主独立的任务、队列和执行器不受此接口控制。参考 [MCP 工具协议](https://modelcontextprotocol.io/specification/2025-11-25/server/tools)、[WorkBuddy MCP](https://www.workbuddy.cn/docs/workbuddy/From-Beginner-to-Expert-Guide/Function-Description/MCP-Guide) 和 [Qoder 连接器](https://docs.qoder.com/qoder/connectors)。

## WorkBuddy 本地助理渠道

保持 PC 助理在线，按 [WorkBuddy OpenAPI](https://open.workbuddy.cn/docs/openapi) 准备具有 `user.localassistant.readable` 和 `user.localassistant.invokable` 的访问令牌。在「连接 Agent → WorkBuddy · 本地助理」中输入令牌。连接器调用远程 OpenAPI 查询在线状态，发送文字，按 `message_id` 读取后续回复。令牌只用于当前连接，不写入项目或配置文件。

该接口面向账号的本地助理渠道，无法在这里选择某一个桌面聊天。遇到并行用户消息时会停止自动归属回复。停止按钮终止本地请求与轮询，已提交的任务可能仍在 WorkBuddy 运行。
