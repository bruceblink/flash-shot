# CP1b-0 Apple Silicon 宿主预检合同

本切片只验证 macOS 原生宿主与最小 Rust 可执行程序工具链，不修改应用启动、捕获、设置、录屏或 Windows 门禁。GitHub Actions 使用固定 `macos-15` ARM64 宿主标签；不建立 Intel Mac 或 Universal Binary 任务。

- `.github/macos-host/probe.py` 要求 Darwin、原生 arm64 进程、ARM64 硬件能力、Rust host 为 `aarch64-apple-darwin`，Rust release 与仓库 `rust-toolchain.toml` 一致；采集系统版本、硬件型号、Xcode 与 SDK、Cargo、Git commit/tree。
- 编译并执行临时 Rust 程序，核对其实际目标架构与操作系统，自动回收临时文件。失败退出非零，不输出通过结论。
- 独立 CI 仅对自身文件与工具链变化运行，保留 Windows 工作流不变。通过产物 `macos-arm64-host-preflight` 留存证据。包含九项可在任意宿主运行的模拟命令回归。
- 本地命令：`python3 -m unittest discover -s .github/macos-host -p 'test_*.py' -v`；真实 Apple Silicon 宿主执行 `python3 .github/macos-host/probe.py`。
- 不访问桌面、不请求屏幕录制、辅助功能或录音权限。不宣称实际应用、GPUI 窗口、输入、关闭、重新打开、跨屏或最低 OS 版本已验证。托管虚拟机证据不代替物理设备的 UI 验收。后续 CP1b-1 负责生产目标构建与窗口启动路径。

合并前要求独立原生宿主 CI 成功且日志中原生 Rust 探针通过；本合同不预先标记 CP1b 为完成。
