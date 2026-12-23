## 变更内容

<!-- 简要说明改了什么，以及为什么。 -->

## 关联 Issue

<!-- Closes #123；没有可写“无”。 -->

## 检查清单

- [ ] `cargo fmt --all -- --check`、`cargo clippy --all-targets --all-features --locked -- -D warnings` 与 `cargo test --all-targets --locked` 通过
- [ ] 行为变化包含相应测试（单元 / 集成 / 进程级）
- [ ] 已同步更新 [API 契约](docs/api-contract.md)、[后端设计](docs/backend-design.md) 或 README（如适用）
- [ ] 日志与错误信息不包含邀请码、token、文本、文件名或文件内容
- [ ] Docker 相关改动已同步 `Dockerfile` 与 `compose.yaml.example`

## 备注

<!-- 兼容性、部署或迁移注意事项。 -->
