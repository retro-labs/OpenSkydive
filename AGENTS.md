# OpenSkydive 项目约定

本文件适用于整个仓库。项目目标与当前支持范围见 `README.md`，会话行为与集成里程碑见 `docs/architecture.md`，构建命令以 `Makefile` 为准。

- `OpenSkydiveCore` 维护会话与协议，不引入 SwiftUI、AppKit 或客户端 SDK。Swift 进程适配放在 `OpenSkydiveAdapters`，外部协议和 DSH 插件放在 `Integrations/`，窗口及原生行为放在 `OpenSkydive`。
- 保持客户端和会话的显式绑定。停止或替换后的迟到结果不得修改当前状态。区分本地停止、远端取消、队列移除三种结果。
- 本地演示和默认测试应能离线执行，无需账号、录屏或辅助功能授权。新增真实接入时记录客户端版本和实测范围。
- 核心与适配器改动用 `make test` 验证。打包或跨模块改动用 `make check`。DSH 与进程通信改动另用 `make test-live` 联调。界面交互可用 `make run` 复核。
- 新增 Swift 源文件沿用 `GPL-3.0-only` SPDX 头。修改可用功能时同步 `README.md`、`README.en.md` 和 `CHANGELOG.md`。
