# Flash Shot

<p align="center">
  <img src="resources/branding/logo-horizontal.svg" alt="Flash Shot" width="560">
</p>

**中文** | [English](README_EN.md)

Flash Shot 是一款使用 Rust 和 [GPUI](https://www.gpui.rs/) 构建的高性能原生截图与录屏工具。项目以 Snow Shot 已验证的实用工作流作为需求参考，但不继承其 Tauri、WebView、React 和定制 Excalidraw 架构。

Windows 与 macOS 是一级目标平台（macOS 仅面向 Apple Silicon/ARM64，不支持 Intel Mac），Linux 是后续目标平台。启动速度、截图延迟、混合 DPI 正确性、稳定性以及可预测的资源生命周期，都是产品验收要求，而不是后期优化项。

当前暂无商业化计划。如未来启动商业化，将采用基础版一次性买断、高级插件另行付费的模式。现有开源许可证不变。

## 当前状态

Flash Shot 的目标是 Windows、macOS 和后续 Linux 的原生桌面截图软件。当前主线已完成 Windows 原生截图、标注、滚动截图和基于 FFmpeg 的录屏工作流。工程骨架参考了 `synchub-desktop` 与 `hiposter` 中经过验证的精简入口、模块组织、Tokio 后台运行时和原生资源打包方式。生产界面直接使用原生 GPUI API，不直接调用 `gpui-component`。

当前 `gpui` 使用发布版 `gpui-kit 1.0.0`（默认后端为官方 GPUI / Platform 0.3.0），由 Kit 统一提供平台启动入口，不独立依赖旧 GPUI Pre Platform。版本配置见根目录 `Cargo.toml`；原生验收要求见 [GPUI Kit 1.0 升级合同](docs/57-gpui-kit-1-upgrade-contract.md)。

当前源码版本为 `0.2.1`；正式版本以 GitHub Releases 上的已发布记录为准。自 `v0.2.1` 以来的主线变更记入 [CHANGELOG](CHANGELOG.md) 的 Unreleased 段，不视为已发布内容。
Windows 与 macOS 是一级产品目标，Linux 是后续桌面目标。Windows 原生核心流程已在记录的范围内验收。macOS Apple Silicon 截图已有本地开发候选，验收范围见 [macOS 截图记录](docs/98-macos-window-workflow-acceptance.md)。B1～B11、Q1a/Q1b、GPUI Kit 1.0.0 和 S2a 已在记录的范围内验收，包含 B6b2 探测任务退出回收及 B7 终止状态恢复。S2b/S2c 部分验收，真实音频、默认音频录制路径和剩余失败矩阵尚未完成。见 [主线开发计划](docs/01-development-plan.md)。

macOS 候选支持菜单栏截图、标注、贴图、历史目录和本地文字识别。选择“焦点窗口”会直接采集目标窗口，在有尺寸限制的普通窗口中编辑。目标不可用时不会转为全屏截图。区域截图和全屏截图分别采集桌面中的区域或显示器。外部焦点窗口需要辅助功能和屏幕录制权限。当前尚未完成外部窗口交互、实体快捷键、多屏和 macOS 录屏验收。

当前已包含：

- Windows 虚拟桌面截图、物理像素坐标与混合 DPI 处理路径、窗口/控件识别、放大镜和键盘微调；真实多屏与 150%/200% 矩阵仍按 D1 验收；
- 延时截图、可选系统光标合成、复制、保存、贴图和截图历史；
- 原生矩形、椭圆、直线、箭头、画笔、文字、模糊、马赛克、高亮、水印和序号标注；
- 手动、辅助和滚动后自动捕获的长截图，二维码识别、可选本地 OCR 与 HTTPS 翻译及失败后原选区重试；
- 显示器、窗口和区域录制，以及音频输入发现/选择、暂停/恢复、进度与 Job Object 清理；
- 可重复性能/资源压力工具、结构化诊断和本地质量门禁。

录屏后端和单屏 100% 下显示器、窗口与区域的录屏 UI 生命周期验收已完成；音频输入发现与选择已实现，
音频轨道产物和输入失败恢复仍在后续验收；窗口录制在
移动、缩放、遮挡和最小化后的固定源边界与桌面合成像素语义也已通过 Release 原生探针。
生成 MP4 需要安装支持 `ddagrab` 或 `gdigrab` 的 FFmpeg；150%/200% 缩放仍保留在真实
环境矩阵中。

## 下载与安全提示

当前分发资产仅支持 Windows。预编译版本只通过 [GitHub Releases](https://github.com/bruceblink/flash-shot/releases) 发布。
当前 Windows 安装器和便携版默认采用明确记录的未签名分发策略，因此现有 GitHub Release 工作流不需要
配置 `WINDOWS_SIGNING_CERTIFICATE_BASE64` 或 `WINDOWS_SIGNING_CERTIFICATE_PASSWORD`。
Windows 可能显示 SmartScreen 或“未知发布者”警告；请只从上述页面下载，核对随附的 SHA-256
校验文件和发布清单，并仅在接受该风险后继续运行。SHA-256 校验不等于数字签名；采用签名发布时必须实际核验 Authenticode，不允许失败后静默降级。

正式发布遵循 [Release 规范](docs/release-policy.md)：先同步版本及文档，通过准确主线提交的 CI，再创建正式 Tag；验证 Draft Release 的实际产物、签名状态及安装/启动流程后公开，发布后重新下载核验。当前项目没有容器镜像发布，镜像检查为不适用。

## 运行

### macOS 本地构建

使用 Apple Silicon Mac、Python 3.11 或更高版本、完整 Xcode 和仓库固定的 Rust 1.100.1。用 `xcode-select -p` 确认当前开发目录，用 `xcodebuild -checkFirstLaunchStatus` 检查首次启动组件。单独验证或离线编译 Metal 着色器时，可用 `xcodebuild -downloadComponent MetalToolchain` 安装对应工具链。

在仓库根目录运行

```sh
python3 scripts/build-local-macos.py
```

脚本为构建进程显式选择 `xcrun --sdk macosx` 的 SDK，并设置 `SDKROOT`。它将应用、ZIP、校验值和构建记录写入 `dist`。未提交改动和重复构建会使用独立目录。应用采用本机临时签名，尚未公证。此候选仅供本地开发验收，当前正式分发仍仅支持 Windows。构建目标为 macOS 14.0，焦点窗口接口需要 14.2，自身窗口验收接口需要 14.4。实际最低版本仍待验证。

macOS 菜单栏的“贴出剪贴板图片”可固定当前图片。贴图和编辑器中的常用操作显示 Command 快捷键。启用鼠标穿透后，可在“设置 → 截图 → 恢复 Pin 输入”恢复输入。全局截图热键在截图设置中单独配置，可使用 Ctrl、Alt 或 Shift 组合。设置和图库窗口按需创建，已有目录可通过 Finder 打开。

本地 OCR 优先使用显式配置或找到的 Tesseract。未找到 Tesseract 时，macOS 使用 Apple Vision。可用 `FLASH_SHOT_TESSERACT` 指定程序，或用 `FLASH_SHOT_OCR_LANGUAGE` 选择语言。显式配置无效时会报告错误。

### Windows 本地运行

环境要求（Windows 本地构建从仓库根目录执行，先在同一 PowerShell 进程运行 . .\scripts\windows-build-environment.ps1，再运行 Initialize-FlashShotWindowsBuild）：

- 由 rust-toolchain.toml 固定的 Rust 1.100.1；
- Visual Studio 2022 MSVC 工具链与 Windows SDK；
- GPUI 在目标平台所需的原生构建环境。

```powershell
cargo run
```

workspace 根目录将 `crates/flash-shot-bin` 中的 `flash-shot` 包设为唯一默认成员，且只声明一个可运行程序入口，
因此无需指定 `--bin`。压力测试和原生验收程序
作为可选的 `dev-tools` 库模块保留，由 `scripts\run-dev-tool.ps1` 调度；它们不会成为发布包中的
额外 EXE，也不会改变普通 `cargo run` 的启动行为。

源码按职责拆成小型 workspace crate：`flash-shot-domain` 保存纯领域模型，`flash-shot-image` 保存不可变
截图帧与图像处理，`flash-shot-platform` 提供内部截图与显示公共契约、帧编排和物理像素拼接，`flash-shot-infra-windows` 负责显示器枚举、Windows 屏幕捕获、全局快捷键、托盘、剪贴板、自启动、目录打开、进程生命周期、窗口控制、光标定位和辅助滚轮输入，`flash-shot-app` 负责
应用用例、GPUI 和基础设施装配，`crates/flash-shot-bin` 是唯一启动入口。
除该入口外，其余 crate 都是库，不会被 `cargo run` 当作额外程序启动。

Windows 和 macOS 首次启动时会读取系统的首选 UI 语言。支持的简体中文区域会自动使用简体中文，其他语言使用英文。Linux 默认使用英文。之后在设置中手动切换的语言会保存为用户偏好，不会再被系统语言覆盖。

如果已有 `settings.json` 无法读取、内容损坏或来自更新版本，应用会先停止启动，并显示“重试/取消”提示。
此时不打开历史目录，也不覆盖原设置。请使用兼容版本、恢复有效设置或修复读取权限后重试；取消会退出。
首次运行没有设置文件时，应用仍使用默认值。

历史目录已经打开后，如果索引读取、写入或超限清理失败，应用也会显示“重试/取消”，不会静默切换历史目录。
首次索引提交失败时不删除截图；清理过程中删除失败的图片仍登记在索引中，可在解除占用或恢复权限后重试。
清理阶段可能已经删除部分超出保留数量的旧截图，提示会说明这一点。

应用启动后默认只驻留在通知区域，不显示常驻操作窗口。使用全局快捷键即可进入截图选区；只有在选区出现后才会显示标注和导出工具。悬停到窗口内容时默认命中最深控件，按 `Alt+W` 可在控件目标和顶层窗口目标之间切换。单击或右键点击托盘图标都会打开菜单，可开始自由区域截图、全屏截图、3/5/10 秒延时截图，或直接将全屏复制到剪贴板，也可开始或停止显示器录制；菜单还可切换截图是否包含鼠标指针、打开截图目录、本地图片、可编辑项目、历史记录和按需设置窗口，并在用户明确点击时检查更新。关闭设置窗口只会将其隐藏，应用会继续在后台运行。

`Capture preferences` 可为区域截图、全屏截图和焦点窗口截图分别配置全局快捷键。三个
动作使用一次原生注册，重复组合会被拒绝；将附加动作切换到 `Off` 可释放对应快捷键。

录屏依赖用户本机或随应用分发的 FFmpeg。默认视频保存到 `Videos\Flash Shot`，不可写时回退到 Flash Shot 的应用数据目录。可通过以下环境变量显式指定 FFmpeg、视频目录和可选音频源：

```powershell
$env:FLASH_SHOT_FFMPEG = "C:\\tools\\ffmpeg.exe"
$env:FLASH_SHOT_RECORDING_DIRECTORY = "D:\\Recordings\\Flash Shot"
$env:FLASH_SHOT_RECORDING_MICROPHONE = "Microphone (USB Audio Device)"
# 或者，仅在 FFmpeg 探测到 WASAPI 时：
$env:FLASH_SHOT_RECORDING_SYSTEM_AUDIO = "default"
```

`FLASH_SHOT_RECORDING_MICROPHONE` 与 `FLASH_SHOT_RECORDING_SYSTEM_AUDIO` 不能同时设置；未设置时录制无音频。

Record 页的 `Video folder` 会显示当前 MP4 目录，并提供选择、恢复默认、可写性检查和打开目录操作。用户选择会持久化；`FLASH_SHOT_RECORDING_DIRECTORY` 存在时仍作为管理员或便携环境的最高优先级覆盖。录制文件遇到相同毫秒时间戳会自动追加编号，FFmpeg 不会覆盖已有 MP4。

主窗口的 `Audio` 按钮会在用户点击后后台发现本机 FFmpeg 支持的输入，并轮换自动配置、关闭、DirectShow 麦克风以及可用的 WASAPI 系统声音。`auto` 保持上述环境变量兼容行为；选择 `off` 会明确禁用音频。

`Display` 按钮会按主显示器优先顺序轮换可录制显示器；显示器选择、音频选择都只在点击时查询系统，不影响应用启动。

快速保存默认写入 `Pictures\Flash Shot\FlashShot-<yyyyMMddHHmmss>-<UUIDv7>.png`。在 `Files` 中选择
`Choose folder` 可将快速保存与其受限历史记录一起切换到新目录；`File name` 可在安全
前缀间切换，生成的名称始终包含本地时间戳和 UUIDv7 以避免覆盖已有截图。

## 验证

```powershell
cargo fmt --all -- --check
cargo check --workspace --all-targets --all-features --locked
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo test --workspace --locked
cargo test --workspace --all-features --locked
```

Q1a 已完成验收：普通工作区测试与原生桌面测试隔离，已通过 Windows Session 0 非交互验证。普通测试不得启用桌面权限。仅在明确隔离的 Windows 交互环境中执行以下原生测试（会读取屏幕、注册热键、创建托盘通知）：

```powershell
.\scripts\test-native-desktop.ps1 -EvidenceRoot target\native-desktop-tests -AllowDesktopAccess
```

省略 -AllowDesktopAccess 会拒绝执行。CI 独立记录普通测试、未授权拒绝和原生测试结果。

当前待办、暂缓项和验收条件统一记录在
[主线开发计划](docs/01-development-plan.md)，历史运行结果见 [Windows 手工验收记录](docs/windows-manual-acceptance.md)。

连续截图资源与延迟门禁会真实捕获并编码虚拟桌面 100 次，输出机器可读 JSON；性能基线应使用 release 构建：

```powershell
.\scripts\run-dev-tool.ps1 -Release capture-stress --output target/capture-stress.json
```

开发时可使用较小轮数快速验证工具链：

```powershell
.\scripts\run-dev-tool.ps1 capture-stress --iterations 5
```

验证 Library 历史缩略图的有界资源流控时，使用 Release 构建展开 300 条隔离 fixture。报告会记录
默认 5 条预览、显式展开后的缓存/加载/失败/队列峰值、工作集与私有提交，以及 fixture 清理结果；解码并发上限为 2：

```powershell
.\scripts\run-dev-tool.ps1 -Release history-resource-acceptance --output-dir target\history-resource-acceptance\release-gate-current
```

需要覆盖损坏/缺失文件、预览重试和历史目录切换时，在同一 Release 会话追加故障场景：

```powershell
.\scripts\run-dev-tool.ps1 -Release history-resource-acceptance --exercise-failures `
  --output-dir target\history-resource-acceptance\release-fault
```

该场景会在报告中记录两个失败条目、恢复后的 300 条缓存、3 条新目录记录、故障截图和全部临时 history 根目录的清理结果。

验证缩略图加载期间关闭并重新打开 Library 窗口时的队列收敛和资源清理：

```powershell
.\scripts\run-dev-tool.ps1 -Release history-resource-acceptance --exercise-window-close `
  --output-dir target\history-resource-acceptance\release-window-close
```

该场景会在报告中记录窗口隐藏时的加载/排队状态、隐藏期间的收敛状态、重新打开后的缓存状态、恢复截图和临时 history 根目录清理结果。

验证截图标注的原生输入闭环时，使用隔离的标注回归场景。该场景从真实 Capture 开始，以鼠标拖选选区，
再通过原生键盘/鼠标输入依次提交 Text、Watermark、Line 和两个相反方向的 Arrow；每个步骤都会保存原生
截图，并在报告中记录标注类型、内容、物理坐标和像素指纹；报告同时保留源帧与导出帧指纹。最后用生产 `Shift+Enter` Quick Save 写入隔离
history，校验导出尺寸、导出像素已包含标注、临时文件清理和窗口/按键清理结果：

```powershell
.\scripts\run-dev-tool.ps1 -Release overlay-interaction-acceptance `
  --allow-input --capture-scenario annotation-regression `
  --output-dir target\overlay-interaction-acceptance\annotation-regression
```

该场景要求单显示器 100% DPI，并且必须使用可丢弃的桌面会话；它不读取或改写系统剪贴板。报告位于生成的
`session-<timestamp>-<pid>\report.json`，步骤截图位于同一会话的 `screenshots` 目录。未在真实 Windows
桌面执行的结果只能标记为待执行，不能用 Linux 单元测试替代原生输入证据。

验证录屏启动失败后的 Record 页恢复时，使用一次性故障注入场景。它打开真实 Record 页，触发一次录屏启动失败，
检查错误文案和生命周期已清理，再点击同一个主操作重试；随后执行暂停、继续、停止，并用 FFprobe 和解码帧校验
最终 H.264 MP4：

```powershell
.\scripts\run-dev-tool.ps1 -Release overlay-interaction-acceptance `
  --allow-input --capture-scenario recording-failure-retry `
  --output-dir target\overlay-interaction-acceptance\recording-failure-retry
```

该场景要求单显示器 100% DPI、可丢弃的交互式 Windows 桌面和可用 FFmpeg，不读取或改写系统剪贴板。报告会在
`recording_failure_retry` 中记录失败状态、清理结果、重试目标和目标边界；报告与步骤截图位于生成的
`session-<timestamp>-<pid>` 目录。区域录制和窗口录制仍分别使用 `--record-target area` 与
`--record-target window`，不会经过该故障注入场景。完整开发工具说明见
[开发工具说明](crates/flash-shot-app/src/dev_tools/README.md)。

使用固定 4K 场景测量 CPU 导出合成器。该指标衡量导出性能，不是 GPUI 交互帧门禁；
只有在建立具有代表性的 Release 基线后，才应显式设置上限：

```powershell
.\scripts\run-dev-tool.ps1 -Release annotation-stress --iterations 30
.\scripts\run-dev-tool.ps1 -Release annotation-stress --iterations 30 --max-p95-ms 80
```

在不打开截图或录屏会话的情况下，采集 Windows 手工验收记录所需的显示器几何、DPI 和
FFmpeg 能力快照：

```powershell
.\scripts\run-dev-tool.ps1 -Release windows-acceptance-probe --output target/windows-acceptance-environment.json
```

在单显示器交互桌面上，可运行隔离的三 Pin 生命周期门禁。它不会注册托盘或全局快捷键，
复制动作使用内存剪贴板，并将保存、报告和原生截图全部写入 `target`。门禁按实测原生边界
进行 DPI 感知排布，验证 Show all 保持当前焦点，并用全流程超时防止原生验收挂起：

```powershell
.\scripts\check-pin-lifecycle-acceptance.ps1
```

需要复核 Pin 的界面国际化和主题组合时，使用同一 Release 构建串行生成 English/简体中文与深色/浅色四个
隔离会话；每份 schema 5 报告会记录并校验实际 locale/theme：

```powershell
.\scripts\check-pin-lifecycle-matrix.ps1 -OutputDirectory target\pin-lifecycle-u4-release -TimeoutMilliseconds 30000 -SettleMilliseconds 700
```

需要持续观察同一组三个 Pin 时，可显式运行 60 秒 soak。它会轮流执行生产 Solo/Show all，
持续校验窗口注册表、不可变源帧、原生边界、前台焦点和 Capture preflight，并记录工作集与私有
提交量；该模式仍不注入全局输入或写入系统剪贴板：

```powershell
.\scripts\check-pin-lifecycle-acceptance.ps1 -SoakMilliseconds 60000 -TimeoutMilliseconds 90000 -SettleMilliseconds 500 -OutputDirectory target\pin-lifecycle-soak-60s
```

## 文档

- [CHANGELOG](CHANGELOG.md)
- [Release 规范](docs/release-policy.md)
- [B8 原生验收记录](docs/08-b8-native-acceptance-2026-12-13.md)
- [B9 原生验收记录](docs/09-b9-native-acceptance-2026-12-13.md)

- [产品需求](docs/requirements.md)
- [软件产品设计](docs/product-design.md)
- [开发设计思路](docs/architecture.md)
- [主线开发计划](docs/01-development-plan.md)
- [2026-12-11 代码审查报告](docs/04-code-review-2026-12-11.md)
- [2026-11-14 代码审查报告](docs/03-code-review-2026-11-14.md)
- [开发工具说明](crates/flash-shot-app/src/dev_tools/README.md)
- [Windows 手工验收记录](docs/windows-manual-acceptance.md)
- [Windows 分发与部署手册](docs/windows-distribution.md)
- [Linux 平台可行性验证](docs/linux-platform-validation.md)

## 许可证

GNU Affero General Public License v3.0 only (`AGPL-3.0-only`).
