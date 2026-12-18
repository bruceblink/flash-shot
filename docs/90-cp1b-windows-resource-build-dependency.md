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

## 原生复验（2026-12-18）

准确提交 `691a08bda3908cea1593155d415db230bccbff38` 已进入 main，以下运行均成功：

- [Windows MSVC CI](https://github.com/bruceblink/flash-shot/actions/runs/50248457870)：原生回归、发布脚本检查通过；11 项隔离桌面测试的无授权拒绝及授权夹具通过。分支专用 FFmpeg/PCM 实验按既有触发条件跳过，不属于本次依赖变更验收。
- [Apple Silicon 生产构建](https://github.com/bruceblink/flash-shot/actions/runs/50248675005)：ARM64 debug 构建成功，编译 2m56s，产物 100297928 bytes，SHA-256 `2ab81544f435b5579e9f25942f7b14cff2de232a5d7f8dd73aed053dc24931f4`。日志未出现 winres 编译；Mach-O 声明最低 macOS 11.0.0，未验证该版本运行。

本依赖隔离切片已验收。未执行物理 Mac 窗口交互，CP1b 总体仍未完成。
