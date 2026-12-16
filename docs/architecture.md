# OpenSkydive 运行架构

```text
SwiftUI 悬浮窗 ── Workspace ── AgentSession / DesktopGate
                    │
                    ├─ 本机听写、ScreenCaptureKit、Vision、AppKit、Accessibility
                    │
                    └─ Bridge（独立子进程，逐行 JSON）
                         ├─ DSH 插件  ── Unix socket ── 活动宿主会话
                         ├─ ACP 客户端 ── stdio ── dsh / traecli / qoder
                         ├─ WorkBuddy ── HTTPS ── 本地助理消息渠道
                         └─ 桌面请求  ←── Unix socket ←── MCP stdio 服务 ←── 宿主
```

[核心层](../Sources/OpenSkydiveCore/)只依赖 Foundation。`AgentSession` 管理一次活动请求，`DesktopGate` 管理一次取点和一次待审操作。两者由主线程上的 [Workspace](../Sources/OpenSkydive/Workspace.swift) 协调。原生权限与实际输入保留在应用进程。跨进程通信由 [Bridge](../Sources/OpenSkydiveAdapters/Bridge.swift) 和 [Node.js 连接器](../Integrations/bridge.mjs) 处理，每条管道独立读写。

## 会话与停止

- 听写按次检查默认麦克风，授权后再确认设备仍可用。[音频启动模块](../Sources/OpenSkydiveAudio/Microphone.m)检查硬件输入的采样率和声道数，在 Objective-C 内处理 `AVFAudio` 启动异常。仅启动成功的引擎交给 Swift 管理，启动失败时清理已安装的音频回调并保留草稿。
- `clientID` 和 `sessionID` 共同标识对话。远程连接另有随机绑定 ID，重连后旧绑定无法发送。每条本地请求有独立 UUID，只有当前请求可以更新界面。
- 离线回显可用第二次提交替换第一次。DSH 插件按 `host`、`sessionId` 和本次运行的请求 ID 处理 `steer`、`queue` 和取消，不依据当前前台窗口路由。队列清理由宿主的 `updateQueue` 完成，`cancel` 的接受回执不代表已撤销已完成的动作。
- ACP 同时只允许一轮。仅拼接当前会话的文本块。收到 `session/cancel` 对应的 `cancelled` 才显示已确认。3 秒没有收到确认会关闭子进程，用户需要重新连接。
- WorkBuddy 查询到新用户消息时停止自动关联。停止会中止本地 HTTP 请求和后续轮询。
- 本地停止优先失效请求、听写、延时取点、标注、待审操作与共享通道，再等待宿主结果。晚到的结果不能重新发起操作。

## 取点与动作

全局快捷键在唤起窗口前保存 Core Graphics 坐标、显示器、窗口和可用的辅助功能控件。开启局部捕获后，按显示器逻辑坐标裁取指针附近最多 520 × 300 点的区域。ScreenCaptureKit 排除本应用，Vision 在本机识别 JPEG。目标 90 秒后失效。截图与 OCR 保存在内存中，传给外部 Agent 后由对方管理。

标注使用左上角为原点的归一化坐标。`DesktopIntent` 仅允许 `highlight` 改变标注位置。其他动作必须使用原始控件。应用在本地确认时先消费待审动作，再重新检查目标的窗口 ID、控件身份、边界、描述与密码框属性。任一项不符即停止。点击使用 `AXPress`，文字插入使用 `AXSelectedText`，滚动使用可访问的垂直滚动条。无障碍树没有暴露这些能力的窗口可能拒绝操作。

Agent 可以在回复末尾单独输出一行 JSON，例如 `{"target":"当前目标 ID","action":"highlight","label":"排序入口"}`。只处理附带了同一目标的本轮结果。也可以从 MCP 调用相同的标注和审核机制。

## 本机通信

插件与 MCP 服务使用当前用户的 `~/Library/Application Support/OpenSkydive` 目录，权限为 `0700`。需要自定义位置时，所有参与进程必须使用同一个 `OPENSKYDIVE_DIR`，socket 完整路径不超过 103 字节。应用在用户共享目标后才开始接受桌面连接，当前授权只绑定第一个读取目标的通道。撤销共享、重新取点、切换会话、停止或成功消费动作会使旧授权失效。这个目录以本机用户为信任边界。

更多信息见[接入方式](integrations.md)和[验证记录](verification.md)。
