# CP1b Apple Silicon Mach-O 部署版本与链接依赖证据

## 隔离 GPUI 窗口探针构建验收

主线提交 1822138021652feedc67c81f5949839aed5a6712（tree 1ba09430a93a9d7c4628418d0fe4b7aa3b36b601）通过 [原生 ARM64 窗口探针构建 CI](https://github.com/bruceblink/flash-shot/actions/runs/50241689570) 和 [宿主预检 CI](https://github.com/bruceblink/flash-shot/actions/runs/50241689628)。

- 28 项模拟回归全部通过；debug 构建 3 分 38 秒。
- VirtualMac2,1，macOS 15.8.3，SDK 15.5，Mach-O 仅 arm64。
- 二进制 121394408 字节，SHA-256：f186ff377478bb32330a7e45d15a3067b3d8d521bc2e92528161040d510ba0ec。
- [构建证据产物 17202905363](https://github.com/bruceblink/flash-shot/actions/runs/50241689570/artifacts/17202905363)（保留 7 天）。
- evidence_kind=build_only；desktop_access、app_window_verified、same_process_reopen_verified 均为 false。物理 Mac 的真实交互仍未完成。

## 部署元数据合同

`.github/macos-host/macho_metadata.py` 直接读取已生成的 Mach-O 的 64 位小端头部及有限长度的 load commands。不执行程序，不读取桌面或采集屏幕，不需要额外第三方库。生产构建探针和隔离窗口构建探针均在 lipo 原生架构检查之后调用，并将结果写入 `macho_metadata`。

- 确认 ARM64、MH_EXECUTE、非 fat 格式及 load commands 的大小、对齐、边界与数量。
- 区分 `LC_BUILD_VERSION`（只接受 macOS platform）与旧式 `LC_VERSION_MIN_MACOSX`；要求恰好一个有效声明，输出链接器声明的 minimum_os 和 sdk。
- 枚举直接动态依赖 install name、类型（required、weak、reexport、upward、lazy）及 LC_RPATH；记录 CPU subtype。该清单不是传递依赖解析或运行时解析结果。
- 拒绝缺失、重复或非 macOS 部署声明、不合法版本、非 ARM64 架构、截断文件、越界命令或无效字符串偏移。不输出通过证据。

链接器最低系统版本是候选值，不等于产品实际最低支持版本。弱链接、运行时 API、动态依赖、应用包以及真实低版本系统执行都可能要求更高版本。因此 minimum_os_verified 保持 false；不得从结果直接更新 README 或发行最低版本承诺。

实际构建通过现有 macOS 生产构建手动工作流和窗口构建自动工作流进行核验。独立模拟测试包含现代/旧式版本、动态链接与 rpath，以及上述拒绝条件。没有改变现有生产应用、Windows CI、macOS 窗口交互和 CP1b 完成门禁。

## 真实构建元数据验收（2026-12-18）

主线提交 `a00477a9b49d6661724c5b6afb99566545b3d4c5`（tree `dbd71b8488e1dd0eac3542ffa69675208e0964d9`）的 [宿主预检](https://github.com/bruceblink/flash-shot/actions/runs/50246821372)、[独立窗口构建](https://github.com/bruceblink/flash-shot/actions/runs/50246821215) 和 [生产构建](https://github.com/bruceblink/flash-shot/actions/runs/50246963948) 均成功。两个构建各通过 42 项模拟测试，二进制均为薄 ARM64 Mach-O，LC_BUILD_VERSION macOS，minimum_os=11.0.0，sdk=15.5.0，21 项直接 required 动态依赖一致，rpaths=[]。VirtualMac2,1 使用 macOS 15.8.3；不代表最低系统实际运行通过。

- 生产 debug：100297928 字节，编译 4 分 16 秒，SHA-256 `14371586e50d4878b4487bb07ddbce800d1a3a10bb3ccde9a3c9d163a5710edd`；[证据 17203329311](https://github.com/bruceblink/flash-shot/actions/runs/50246963948/artifacts/17203329311)。
- 窗口 debug：121394408 字节，编译 3 分 03 秒，SHA-256 `c3bf36eeb92864bafabae0f0886d1e5fba90e2b3db4e73a75cb90a869dba89b3`；[证据 17204910821](https://github.com/bruceblink/flash-shot/actions/runs/50246821215/artifacts/17204910821)。

保持 minimum_os_verified=false、app_window_verified=false，实际物理 Mac 交互门禁不变。
