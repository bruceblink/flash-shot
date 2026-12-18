# CP1b-1a Apple Silicon 生产目标构建探针

CP1b-0 的宿主预检已经通过（PR #62，Actions 50233775529）。该报告记录 VirtualMac2,1、macOS 15.8.3、SDK 15.5、Rust 1.100.1、原生 arm64 Rust 程序执行成功；不是物理 Mac、生产应用或最低 OS 的验收。

## 当前装配审计

基准提交：435560306b86f3a804e66329baea3ae2179fa913。

- `crates/flash-shot-app/Cargo.toml` 的 Windows adapter 是无条件生产依赖；带 synthetic-audio-fixture 的开发依赖也未按平台隔离。不可仅移动 Cargo 依赖而不替换调用方。
- `crates/flash-shot-app/src/platform/capture.rs` 和 `display.rs` 已分离公共契约，但实际 SystemCaptureBackend/SystemDisplayProvider 仍来自 Windows adapter。非 Windows 捕获返回 Unsupported，不是 macOS 实现。托盘与窗口可见性模块也仍兼容导出 Windows adapter。
- `crates/flash-shot-bin/src/main.rs` 是唯一生产入口。其 build.rs 只在 Windows 宿主编译 Windows 资源，但 bin Cargo.toml 仍无条件声明 winres 构建依赖。
- `crates/flash-shot-app/src/single_instance.rs` 的非 Windows 实现直接返回成功，不具备实际单实例互斥。应用 lib.rs 的窗口装配含 Win32 handle 绑定逻辑。两者不能被当作 macOS 已验收能力。
- 现有 gpui-kit-spike 使用独立兼容性窗口入口，不代表生产应用启动。后续窗口探针应单独核验实际可见性、输入、关闭、重新打开及回收。

先获得准确的构建诊断，再按失败位置进行最小装配修复。不提前替换截图后端，不修改配置格式，不降低 Windows 门禁。

## 构建探针

在实际 Apple Silicon macOS 宿主、干净的已提交源码上：

```sh
python3 -m unittest discover -s .github/macos-host -p 'test_*.py' -v
python3 .github/macos-host/build_probe.py > /tmp/flash-shot-macos-build.json
```

探针复用 CP1b-0 宿主识别，使用锁定的 Cargo 依赖、生产 package/bin、默认 debug profile 和隔离目标目录。实际生成的 Mach-O 必须由 lipo 确认仅有 arm64，报告记录 SHA-256、字节数、宿主和提交/tree。编译失败、超时、缺少产物、旧产物或架构不符时退出非零，不输出通过报告。Cargo 日志保留在标准错误；临时构建目录不用于发行。探针不启动应用、不访问桌面、不申请权限。记录的是构建证据，不能代替实际窗口或正式 Release 验收。

独立模拟测试覆盖调用参数、失败/超时、缺失/旧产物、Intel/Universal Binary 拒绝、摘要以及未验证字段。现有宿主 CI 继续执行全部模拟测试与最小 Rust 宿主探针；实际生产构建由 Apple Silicon 宿主显式执行，避免把尚未定位的生产编译失败误报为宿主失败。

本切片仅交付可执行的构建诊断工具与装配审计；生产 Rust debug/ARM64 编译已通过，证据及后续窗口探针合同见 [CP1b-2a](88-cp1b-window-probe-contract.md)；最小系统版本、物理设备窗口输入/关闭/重新打开仍待验证，CP1b 不标记完成。

GitHub Actions 提供独立手动工作流 `macOS Apple Silicon production build probe`。仅在明确调度后运行，失败保持失败，成功才上传 `macos-arm64-production-build`；不改变 Windows 或宿主预检工作流的触发条件。
