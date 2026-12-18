# CP1b Windows 宿主资源构建依赖隔离

## 范围

`crates/flash-shot-bin/Cargo.toml` 将 `winres` 从无条件 build-dependencies 移入 `target.'cfg(windows)'.build-dependencies`。Cargo 的 target-specific build-dependencies 按构建脚本宿主平台选择；与现有 `build.rs` 的 `#[cfg(target_os = "windows")]` 一致。保持 Windows 图标资源编译逻辑、唯一生产入口、Cargo.lock、产品功能与 Windows 验收门禁不变。非 Windows 宿主不再解析/构建此直接 build-dependency 的激活图。不是 Windows adapter 完整隔离，也不新增 Windows 交叉构建支持。

## 提交前验证（Linux Rust 1.100.1）

基准 `a00477a9b49d6661724c5b6afb99566545b3d4c5`。使用独立干净克隆进行修改前后比较：

- `cargo metadata --locked --no-deps --format-version 1`：winres 的 kind 仍为 build，target 从 null 改为 cfg(windows)。
- `cargo tree --locked --target aarch64-apple-darwin -p flash-shot -e normal,build`：修改前存在 winres v0.1.12，修改后消失。
- `cargo tree --locked --target x86_64-pc-windows-msvc -p flash-shot -e normal,build`：Linux 宿主修改后同样不激活 winres；这是 host cfg 语义的预期表现，不是 Windows 原生构建证据。
- `rustc +1.100.1 --edition 2024 crates/flash-shot-bin/build.rs` 编译并运行 Linux 宿主空路径成功。
- `cargo fmt --all -- --check` 和 `git diff --check` 成功；Cargo.lock 无变化。

Windows 原生 MSVC CI 以及 Apple Silicon 生产构建需对准确新提交复验，不能用 Linux 依赖图代替。物理 Mac 窗口验收和最低系统版本仍待验证。
