# 贡献指南

感谢愿意改进 RoomCrate Server！本文说明本地开发、代码约定与提交 Pull Request 的流程。

## 开始之前

- 先阅读 [后端设计](docs/backend-design.md) 与 [API 契约](docs/api-contract.md)，了解服务范围、错误模型与兼容性约定。
- 小改动可以直接提交 Pull Request；涉及 API 契约、配置结构或安全边界的改动，建议先开 Issue 讨论。
- 安全问题请按 [安全策略](SECURITY.md) 私密报告，不要公开提交 Issue。

## 开发环境

需要 Linux 环境与 Rust stable 工具链（版本由 `rust-toolchain.toml` 固定）。构建、配置与启动方式见 [README 的快速开始](README.md#快速开始)。

```bash
cargo build --release
cargo test --all-targets --locked
```

需要容器构建时可以本地执行 `docker build -t roomcrate:local .`。

## 提交前检查

```bash
cargo fmt --all -- --check
cargo clippy --all-targets --all-features --locked -- -D warnings
cargo test --all-targets --locked
```

CI 还会执行 release 构建、依赖安全审计与容器镜像构建检查。涉及 Docker 的改动请确认 `Dockerfile` 与 `compose.yaml.example` 仍然一致。

## 代码约定

- 使用 Rust edition 2024，crate 已设置 `unsafe_code = "forbid"`；保持 Clippy 零警告。
- 保持 `#![forbid(unsafe_code)]` 与现有模块边界，不引入不必要的前端框架式抽象或新的运行时依赖。
- 可观察行为以 [API 契约](docs/api-contract.md) 为准；修改 API、配置字段、错误码或限制时同步更新契约、[后端设计](docs/backend-design.md) 与 README。
- 日志与错误信息不得包含邀请码、管理 token、文本、文件名或文件内容。
- 配置解析保持严格：未知键、零值与非法值必须阻止启动；新增配置项需同步示例配置与 README。
- 标识符、注释与 Git 提交使用英文；文档与讨论可使用中文。
- 测试应覆盖正常路径、错误映射与边界条件；涉及文件、socket 或进程的测试使用临时目录，不依赖宿主机路径、真实凭据或外部网络。

## 提交与分支

- 使用 Conventional Commits，例如 `feat: ...`、`fix: ...`、`docs: ...`、`test: ...`、`chore: ...`。
- 一个 Pull Request 聚焦一个主题，避免混入无关格式化或重构。
- 行为变化同步更新 README 与文档；涉及对外接口时说明兼容性与迁移方式。

## Pull Request

- 说明变更动机、实现方式与验证结果。
- 关联相关 Issue，并确认检查清单中的项目。
- 等待 CI 通过后再合并。
