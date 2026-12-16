# 参与 OpenSkydive

欢迎用中文或英文提交问题、文档、测试和代码。开始前可以从[本地演示](README.md)和[架构与接入路线](docs/architecture.md)了解当前范围。

## 本地开发

1. 在自己的分支上完成一个可独立验证的变更。在终端运行 `make build`，或在 Windows 上运行 `cargo build -p openskydive`。
2. 修改 Rust 代码后运行 `make format` 和 `make test`。`make check` 执行与 GitHub Actions 相同的格式检查、测试和 macOS 应用打包流程。平台层的改动请注明在哪个系统上实测过。
3. 修改窗口或按键交互时，执行 `make run`，实测发送、替换、停止和重新发送。纯文档变更检查链接与示例即可。
4. 在 Pull Request 中描述用户可见的变化和验证方法。更新受影响的中英文 README、架构说明和 `CHANGELOG.md` 的 `Unreleased` 部分。

项目使用 Rust 1.90+、Tauri 2 和 Node.js 22+，不需要安装 npm 依赖。修改客户端协议后，用 `make test-live` 在临时 DSH 宿主中验证双会话。需要预先安装 `dsh`。支持范围见[验证记录](docs/verification.md)。

## 提交客户端适配器

- 提供客户端名称、版本、系统和复现步骤。明确测试了原有桌面对话、独立会话还是工具调用。
- 使用两个会话验证路由。分别说明本地停止、宿主取消和队列处理的实际结果。未测试的能力请标为待验证。
- 默认测试应能离线运行。真实客户端联调单独说明，示例使用虚构数据，清理日志中的令牌、个人路径和私有对话。
- 代码遵循项目的 `GPL-3.0-only` 许可。新增源文件沿用源码中的 SPDX 头。如引入第三方材料，请注明来源和许可。

行为规范见[社区行为准则](CODE_OF_CONDUCT.md)。安全问题请遵循[安全报告流程](SECURITY.md)。

## English quick guide

Issues and pull requests are welcome in English or Chinese. Run `make run` (or `cargo run -p openskydive` on Windows) to try the demo, and use `make check` for the same checks as CI. For documentation changes, check examples and links. Explain the change, how you tested it and any unverified behavior. Keep the two READMEs in sync for user-facing changes.

For new adapters, report the client version, session type, two-chat routing results and cancellation behavior. Keep default tests offline and redact private data. Contributions use `GPL-3.0-only`. Please read the [code of conduct](CODE_OF_CONDUCT.md) and [security policy](SECURITY.md).
