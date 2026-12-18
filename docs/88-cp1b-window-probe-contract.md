# CP1b-2a Apple Silicon GPUI 窗口探针合同

## 生产构建验收记录

CP1b-1b 已通过限定范围的原生生产构建验收：

- 主线提交：a7a7d7aaffc9fc9605fd5145733cf9f496842e04。
- Git tree：f10c694b228accf5e90a41cf9393cd929a501d03。
- [Actions 50235388098](https://github.com/bruceblink/flash-shot/actions/runs/50235388098)，job 154935054357，16 项模拟测试及原生构建通过。
- 宿主 VirtualMac2,1，macOS 15.8.3，SDK 15.5；Rust 1.100.1，aarch64-apple-darwin。
- debug profile，编译 3 分 57 秒；Mach-O 仅 ARM64，100297928 字节。
- 二进制 SHA-256：20c14baad41c5ff22722c13472ff51430af79cd41ff29f41fdc432dfe1d64f92。
- [构建证据产物 17199402161](https://github.com/bruceblink/flash-shot/actions/runs/50235388098/artifacts/17199402161)，保留期 7 天。

未启动生产应用；不证明实际物理 Mac、窗口可见、输入或最低系统版本。现有非 Windows adapter 回退不能作为 macOS 已支持的产品能力。

## 隔离窗口探针

复用现有 `flash-shot-gpui-kit-spike` package/bin，不引入新的生产入口、不修改 GPUI 或其组件版本、不使用 Flash Shot 生产配置、截图/录屏、全局热键或系统剪贴板。使用锁定的 Cargo 依赖构建目标 aarch64-apple-darwin，校验二进制架构、摘要及字节数。

自动 CI 仅构建，不打开窗口，不申请屏幕录制、辅助功能或录音权限。默认本地命令同样只构建：

```sh
python3 .github/macos-host/window_probe.py
```

物理 Apple Silicon Mac 的操作员可在交互终端明确授权执行：

```sh
python3 .github/macos-host/window_probe.py --allow-desktop-access
```

探针启动独立兼容性窗口，操作员观察实际可见性、初始计数 0、鼠标点击后计数 1、弹出层内容以及窗口关闭。关闭窗口后如进程仍运行，使用 Command-Q 或 Dock 的退出操作正常退出。输入 yes 表示真实观察，不允许以脚本自动回答代替。重复启动独立进程并执行同一流程。每次操作员观察限制 120 秒，退出等待 20 秒；拒绝、超时、异常退出均失败并回收所属进程组。临时构建目录由探针管理。输出报告明确标记操作员观察证据与纯构建证据；已知 VirtualMac 或非交互终端不执行交互模式。

此切片只验证独立 GPUI Kit 探针的构建与两次进程级启动/退出的验收工具。未执行物理 Mac 交互前不得宣称实际窗口验收通过；即使操作员见证两次启动，same_process_reopen_verified、production_app_launched、app_window_verified 和 minimum_os_verified 仍为 false。后续需要独立验证同进程内的窗口关闭/重新打开、焦点、键盘输入、资源回收与生产组合根。不得把兼容性窗口证据冒充生产应用验收。
