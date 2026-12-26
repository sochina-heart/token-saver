# 开发

```bash
cargo fmt --all -- --check
cargo clippy --all-targets
cargo test --all-targets
cargo build --release --locked
```

已实现、但还没写进测试代码的用例如有需要记在 `docs/testing/`；清单全部完成后删除对应文件与空目录。

---

返回 [文档索引](../README.md) · [项目 README](../../README.md)
