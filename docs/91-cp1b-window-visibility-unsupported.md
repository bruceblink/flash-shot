# CP1b 非 Windows 窗口控制错误契约

## 目的与范围

基线 `691a08bda3908cea1593155d415db230bccbff38`。在 `crates/flash-shot-infra-windows/src/window_visibility.rs`，非 Windows 的原生窗口控制桩曾返回成功，甚至合成 (0, 0) 的原生窗口中心，无法区分未实现与实际执行成功。

非 Windows 平台的十个原生操作统一返回 `std::io::ErrorKind::Unsupported`，包括可见性、合成器同步、层级、中心、透明度和鼠标穿透。保持公共签名、Windows 实现、纯 Pin 缩放及中心计算、依赖与锁文件不变。现有产品调用方从 GPUI 原生句柄匹配 Win32 获取 HWND；没有把 AppKit 句柄传入此边界。不新增原生权限请求，不把此错误契约视为 macOS 窗口实现。

## 提交前证据

Linux Sprite，Rust 1.100.1，独立克隆：

- 新回归测试先在旧实现执行，因预期 Unsupported 却获得 Ok 而失败。
- 修复后直接 rustc 编译同一模块的 5 项测试全部通过。新测试对 0、42 和 -1 三种占位句柄覆盖公开窗口控制入口与合成器同步，并验证窗口中心不得伪造。
- `cargo test --locked -p flash-shot-infra-windows --all-features window_visibility::tests`：5 项通过。
- `cargo test --locked -p flash-shot-infra-windows --all-features`：76 项通过，0 失败；非 Windows 编译仍有未使用 Windows 专用代码的警告，未在本切片扩大改动。
- `cargo fmt --all -- --check`、`git diff --check` 通过；Cargo.lock 未变化。

下一步复验 Windows MSVC 与 Apple Silicon 生产构建。未读取桌面或真实窗口，CP1b 仍 BLOCKED 于实际 Mac 操作员交互；不提前标记 CP1b/CP1c 完成。
