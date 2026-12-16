# OpenSkydive 项目约定

本文件适用于整个仓库。项目目标与当前支持范围见 `README.md`，分层、会话行为与本机通信见 `docs/architecture.md`，构建命令以 `Makefile` 为准。

- `crates/core` 只放会话与审核状态，不做读写，不调系统接口。`crates/engine` 编排全部用例，只依赖 `core` 和 `crates/platform` 的接口。系统调用只出现在 `crates/platform-macos` 和 `crates/platform-windows`。窗口、快捷键与界面放在 `app/`，外部协议和 DSH 插件放在 `Integrations/`。
- 一项能力要么两个系统都实现，要么在 `platform` 接口处写明缺口，并在缺的一侧返回用户能看懂的失败。原生句柄不越过 `platform` 接口。
- 保持客户端和会话的显式绑定。停止或替换后的迟到结果不得修改当前状态。区分本地停止、远端取消、队列移除三种结果。
- 本地演示和默认测试应能离线执行，无需账号、录屏或辅助功能授权，桌面能力使用 `platform` 的 `fake` 替身。新增真实接入时记录客户端版本和实测范围。
- 改动桥接消息、动作意图或本机通道时，先改 `protocol/` 的模式与样例。Rust 和 Node.js 测试共用这批样例。
- 核心、引擎与连接器改动用 `make test` 验证。打包或跨模块改动用 `make check`。DSH 与进程通信改动另用 `make test-live` 联调。界面交互可用 `make run` 复核。
- 新增源文件沿用 `GPL-3.0-only` SPDX 头。修改可用功能时同步 `README.md`、`README.en.md` 和 `CHANGELOG.md`，按系统更新 `docs/verification.md`。
