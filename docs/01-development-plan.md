# 主线开发计划

更新日期：2027-01-02。源码版本：`0.2.1`（根目录 Cargo.toml）。
本文件是 Flash Shot 唯一维护的开发目标、任务顺序、阻塞和验收条件。产品需求、[软件产品设计](product-design.md)、架构、验收报告和发布规范各自保留其职责。
本次调整前的完整历史计划保存在 [固定基线 fd1f90a9341dd66658ed28f2e958695214077a34](https://github.com/bruceblink/flash-shot/blob/fd1f90a9341dd66658ed28f2e958695214077a34/docs/01-development-plan.md)；
历史验收报告及原验收工件引用全部保留，不迁移或覆盖证据。

## 1. 产品目标与支持边界

Flash Shot 是基于 Rust 和 GPUI Kit 的跨平台原生桌面截图软件，录屏、标注、固定贴图、识别和历史记录为配套能力。
Windows 和 macOS 是一级目标平台，Linux 是后续目标平台。现有 Windows 实现是迁移与回归基线，不再作为产品平台上限。
不承诺所有平台采用相同系统 API 或同时实现全部可选能力。平台差异要通过能力状态、权限提示和降级策略明确呈现。

- Windows：保持现有生产能力及验收门禁，完成录屏音频和显示环境收敛。
- macOS：进入主线优先研发范围；先实现截图核心闭环，再逐步补齐高级能力。仅支持 Apple Silicon（ARM64）；不开发、构建、测试或发行 Intel Mac/x86_64 macOS 及 Universal Binary。最低 macOS 版本和发行方式待实测和确认。
- Linux：完成平台边界后分别推进 Wayland 与 X11，不承诺以 X11 兼容层绕过 Wayland 授权。
- 浏览器、移动端和通用协作白板不纳入当前桌面产品路线。

Snow Apps 仅作为用户场景和边界案例参考，固定提交为 `850d27c113b2f81b43950b839b6180af50e82d13`，见 [参考基线](snow-apps-baseline.md)。
不复制专有界面、内部架构或资产，不引入 Tauri、WebView 或 React；保留 Flash Shot 自身的 UI 设计和数据契约。
使用现有 Rust 1.100.1 和 GPUI Kit 1.0.0，升级单独验收。

## 2. 现状与证据

状态：已验收（明确范围的实际证据并已合并）、部分完成（代码或部分证据）、候选待开发、阻塞（缺环境/设备）、暂缓。
普通测试、交叉编译、原生自动化、真实桌面和真实设备验收分别记录，不互相替代。

- S1 截图及标注主流程：Windows 单屏 100%/96 DPI 已具备 Capture、Copy、Save、Pin、Cancel、设置、Library、OCR/二维码及全局快捷键证据。
  见 [Windows 手工验收记录](windows-manual-acceptance.md)。未覆盖所有 DPI、多显示器、平台和当前版本全量复验。
- B1/B2/B3/B8/B9/B10 数据保护：设置及历史启动保护、可编辑项目双文件恢复、最终路径覆盖授权、历史索引保护及独占暂存写入已验收。
  见 [B10](05-b10-native-acceptance-2026-12-12.md)、[B3](06-b3-native-acceptance-2026-12-12.md)、[B8](08-b8-native-acceptance-2026-12-13.md)、[B9](09-b9-native-acceptance-2026-12-13.md)。
  普通 I/O 恢复不等于进程崩溃期间多文件事务或跨进程写锁。
- B4/B11 滚动拼接：唯一可信偏移、精确像素、后台匹配、旧结果拒绝、预算和协作取消已验收。
  见 [B4](12-b4-native-acceptance-2026-12-13.md)、[B11a](13-b11a-native-acceptance-2026-12-13.md)、[B11b](14-b11b-native-acceptance-2026-12-13.md)。
  固定预算保留：单帧 64 MiB、累计输入 256 MiB、128 帧、输出 128 MiB、宽高 16384 像素、单对/完整重扫 8/16 GiB 计费比较工作量。非进程 RSS 硬上限，真实匹配中点击取消的时序仍需对应证据。
- B5/B6/B7：OCR/FFmpeg 双管道及取消、正常录屏完成凭据、退出协调、探测回收、六种退出场景和终止事件恢复均已验收合并。
  见 [B5-OCR](15-b5-ocr-native-acceptance-2026-12-13.md)、[B5-Probe](16-b5-probe-native-acceptance-2026-12-14.md)、
  [B6a](17-b6a-native-acceptance-2026-12-14.md)、[B6b1](18-b6b1-native-acceptance-2026-12-14.md)、
  [B6b2 清理重试](24-b6b2-probe-cleanup-retry-acceptance-2026-12-14.md)、[B7](25-b7-terminal-recovery-acceptance-2026-12-14.md)。
  未知所有权、异常 unwind、永久未确认资源仍安全阻塞，不能伪造清理或承诺任意异常可恢复。
- Q1a/Q1b：普通测试与 11 项授权桌面测试隔离，固定工具链、Windows MSVC、CI/Release 门禁及 CI 减少重复已验收。
  见 [Q1a](10-q1a-native-acceptance-2026-12-13.md)、[Q1b](11-q1b-native-acceptance-2026-12-13.md)。
- GPUI Kit 1.0.0：PR #42 已验收 Rebase 合并，默认官方 GPUI/Platform 0.3.0。见 [验收记录](58-gpui-kit-1-native-acceptance-2026-12-16.md)。
- S2a：录屏音源独立增益、快捷调整、失败恢复及重启持久化已验收。见 [重启回读](30-s2a-restart-acceptance-2026-12-15.md)。
- S2b：无音频 Display/Window/Region 已验收；原生 Windows PCM/命名管道、FFmpeg 合成 H.264/AAC、时间轴观测及 EOF 停止策略已验收。
  真实设备、增益作用、音画同步、带音频暂停恢复及默认 Record 路径仍未验收。见 [无音频矩阵](31-s2b-silent-matrix-acceptance-2026-12-15.md)、
  [设备预检](32-s2b-audio-preflight-acceptance-2026-12-15.md)、[原生端点](36-s2b-core-audio-inventory-acceptance-2026-12-15.md)、
  [合成媒体](56-s2b-native-audio-media-acceptance-2026-12-16.md)、[时间轴](64-s2b-encoded-stream-timing-acceptance-2026-12-16.md)、
  [EOF 停止](74-s2b-native-recording-eof-stop-acceptance-2026-12-17.md)。
- S2c：读取失败、不可用端点、Start 失败、已有目标保护及 FFmpeg 创建失败已验收。见 [读取失败](76-s2c-native-audio-read-failure-retry-acceptance-2026-12-17.md)、
  [不可用端点](78-s2c-unavailable-endpoint-startup-retry-acceptance-2026-12-17.md)、[Start 失败](80-s2c-native-audio-start-failure-retry-acceptance-2026-12-17.md)、
  [已有目标保护](81-s2c-native-audio-start-failure-existing-destination-acceptance-2026-12-17.md)、[FFmpeg 创建失败](82-s2c-ffmpeg-spawn-failure-acceptance-2026-12-17.md)。
  [PR #59](https://github.com/bruceblink/flash-shot/pull/59) 已通过 [Windows CI](https://github.com/bruceblink/flash-shot/actions/runs/50192616010) 并 Rebase 合并为 `3bb9406b5c85eff236fa3d11684ccd58b70750aa`；合并树与候选树一致。见 [提前退出合同](83-s2c-ffmpeg-early-exit-contract.md)。实际 FFmpeg 四种提前退出、合成输入重试、已有目标保护及并发启动诊断属于本次验收范围。原生证据工件已上传，本次仅独立核对其元数据。真实音频设备仍未验收，不得据此关闭 S2c。
- macOS 已实现 Apple Silicon 截图后端、菜单栏、贴图、剪贴板及本地 OCR 的部分能力。候选 `43bc048a9eb3868d46dd3c1b7c4dfb8d6b7f07ec` 已完成本机单窗口和离屏检查。真实外部窗口、权限和交互仍需单独验收。见 [macOS 窗口工作流验收记录](98-macos-window-workflow-acceptance.md)。
- Linux 可复用纯领域和图像能力，原生捕获后端仍待开发和验收。

## 3. 可直接执行的开发计划

本次规划以主线 `268f46ec32fced0a9b162ea0c7cc559432a4e0ef` 为代码基线。现有 Windows 证据保持有效范围；功能状态由第 2 节、实际验收报告及下面的清单维护，不以计划中的目标代替实施。
[软件产品设计](product-design.md) 定义 FS- 前缀的用户路径和体验，[开发设计思路](architecture.md) 定义平台契约。任务标识为可追溯切片 ID；保留原 B/S/Q/D、CP1–CP4 历史编号。本次调整阶段 2 为截图效率功能、阶段 3 为录屏，先交付截图，不再让高级音频阻塞主线；原 S2b/S2c 记录不重编号。

### 3.1 里程碑及依赖

- M0（阶段 0）：当前 Windows 回归证据收尾，冻结已验收范围。准备 CP1。
- M1（阶段 1）：双平台核心截图。CP1a→CP1b→CP2a→CP2b→CP2c→CP2d→CP3a；CP1c 并入 CP2b 前。CP3b/CP3c 无硬性相互依赖。通过相关 D1/Q2 和 REL1–REL3 后可独立交付已验收的 Windows/macOS 核心范围；不宣称全部功能等价。
- M2（阶段 2）：双平台截图效率完整版（S3/S4、CP3）。从相应平台能力完成后按功能接续，不重复既有 Windows 实现。
- M3（阶段 3）：双平台录屏完整版（S2b/S2c）。无音频先验收，真实设备路径独立推进；缺设备标 BLOCKED，不阻止 M1/M2。
- M4（阶段 4）：持续质量收敛与 Linux（D1/Q2/CP4）。D1/Q2 从第一个平台切片开始，发布前完成当次功能范围的对应质量门禁，不把基本正确性延到最后。Linux 独立立项和发布，Windows/macOS 不依赖 Linux。
- M5（阶段 5）：按实际范围执行正式发布（REL）。M1、M2、M3、M4 都可触发 REL 准备，但必须通过相应门禁；不设未确认的日期或版本。

每项任务只有通过本任务验收条件才标 [x]，缺环境明确记录 BLOCKED、未达到保留 [ ]。先完成最小可验证切片再开始下一切片。既有原生证据不得被普通测试或新截图替代。以下路径指当前源码入口或明确标记的新增候选。

### 阶段 0：当前 Windows 回归收尾（S2c）

- [x] S2c-59：PR #59 的真实 FFmpeg 提前退出四种合成场景及 Windows 门禁通过并 Rebase 合并；候选树与合并树一致。真实设备不在验收范围。
- [x] S2c-R：已完成现有准备、创建、立即退出、Start、活动读取、停止、取消和未确认清理的证据归档，见 [风险矩阵归档](84-s2c-risk-closure-2026-12-18.md)。真实设备、默认 Record 及未覆盖取消/清理时序留阶段 3；S2b/S2c 仍为部分验收。不重复拆分等价合成故障。

阶段 0 只做一次去重及风险收尾。无物理设备不阻塞独立 CP1a。

### 阶段 1：Windows/macOS 原生截图共同基础（CP1–CP3）

#### CP1：平台边界和原生构建（P0）

- [x] CP1a：审计并提取截图/显示接口的最小公共边界。起点：`crates/flash-shot-app/src/platform/{mod,capture,display}.rs`、`crates/flash-shot-infra-windows/src/{capture,display}.rs`、两 crate Cargo.toml。复用已有 `CaptureBackend`/`DisplayProvider`，保留兼容导出及 Windows 原实现，针对调用方建立产品内部访问路径，新增 mock 验证帧校验、边界、排序、错误与取消；无真实桌面的测试不得读取屏幕。交付：依赖图、依赖/类型清单、实现最小 patch、纯测试和 Windows 原生回归。禁止同时改录屏或改设置格式。门槛：现有 Windows 捕获、Copy/Save/Cancel 与负坐标测试通过；macOS 构建所需未移除的 Windows 依赖记录为后续项。
- [ ] CP1b：macOS 宿主构建与启动。核查 `crates/flash-shot-app/Cargo.toml` 的无条件 Windows 依赖及开发依赖、`crates/flash-shot-bin/src/main.rs` 和 app `src/lib.rs` 组合根、资源和 Win32 句柄调用；按目标平台装配，保留一套二进制入口。使用实际 Apple Silicon Mac（aarch64-apple-darwin）记录芯片、OS/SDK、系统依赖和 Rust 工具链，设置最低系统版本候选；不建立 Intel Mac 构建或验收矩阵。新增/扩展受控宿主 CI 及最小 GPUI 窗口探针，编译、启动、实际可见/获得输入、关闭、重新打开和资源回收；无采集授权不访问桌面。不能用交叉编译或创建了窗口句柄代替可见验收。无 Mac 环境标 BLOCKED，可先完成独立纯逻辑测试，不宣称 CP1b 已完成。
  本机完整 Xcode 和 Metal 工具链已配置。ARM64 优化构建、后台启动、单实例和重启已有本机证据。设置窗口按首次请求创建，隐藏窗口复用和退出已核验。实际前台输入、设置操作及最低系统版本仍需验收。见 [98 验收记录](98-macos-window-workflow-acceptance.md)。
- [ ] CP1c：能力/权限与窗口基础。起点：`crates/flash-shot-app/src/platform/{shortcut,tray,window_visibility,window_inspector,directory}.rs`、`src/app/workflow/windowing.rs`、`src/lib.rs`。候选仅按需增加内部能力状态/adapter；显式区分 unsupported、权限、暂时失败，普通启动不索取录屏、OCR 或辅助输入权限；验证拒绝、取消、重新检查、窗口实际可见、焦点和关闭。视具体实现选择最小 macOS 应用身份/临时 .app 测试夹具；不提前冻结签名/发行策略。FS-DESK-01。

#### CP2：macOS 核心截图（P0）

- [ ] CP2a：显示映射及原生帧。起点：CP1a 的显示/捕获契约与 `flash-shot-image`、`flash-shot-domain`；在 macOS 目标 adapter 上试验候选 ScreenCaptureKit。先单一目标屏幕全屏捕获，验证行 stride、BGRA/颜色、物理尺寸、坐标方向、Retina、捕获失败和权限撤销；使用已知颜色/网格夹具与独立 PNG 解码，记录显示设备和像素摘要。复杂跨屏留 D1，不能静默错拼。依赖 CP1a/CP1b。
  已实现单屏适配和隔离验收程序，4 项无桌面测试通过。用户授权后，隔离应用取得 3456×2234 像素、2× 缩放的截图，浮动网格 16 个采样点全部通过。隔离产品入口的区域选择、保存和图片复制已通过 950×720 像素样本核验。权限撤销和重试、正式菜单栏截图入口、智能窗口、文本复制及剪贴板读取仍待验证。代码提交 `b817bc9ab4c37cba07bad4f6395993ed854e8ec2` 的 Windows 原生 MSVC、导出回归及安装/脚本检查通过。两个音频实验条件跳过，见 [95 验收记录](95-cp2a-macos-single-display-capture.md)。
- [ ] CP2b：区域选择和覆盖层。起点：`crates/flash-shot-app/src/app/{overlay,overlay_selection,overlay_input,overlay_layout}.rs`、`src/app/workflow/capture.rs`。统一设计的选择/微调，底图先捕获再显示覆盖层，窗口/键盘焦点及用户取消后重试；物理坐标和原生鼠标键盘进入同一领域逻辑。覆盖实际 Retina 单屏、边缘、已关闭/不可见窗口、权限拒绝以及重复触发。CP1c/CP2a 通过后执行。
- [ ] CP2c：Copy/Save/标注。起点：`src/platform/clipboard.rs`、`src/app/capture_core.rs`、`src/app/workflow/{annotation,exporting,file_io}.rs` 与现有图像合成器。候选 NSPasteboard；复用已有 clipboard gate、可逆导出和覆盖保护，独立消费者实际粘贴、PNG 像素/尺寸、文字/箭头/模糊等核心标注、撤销重做、失败保留、Cancel 不提交、保存重试。FS-CAP-01/02/03；Windows 同路径回归。依赖 CP2b。
- [ ] CP2d：桌面入口、全局快捷键、窗口捕获。起点：`src/platform/{shortcut,tray,window_inspector,cursor}.rs`、`src/lib.rs`、现有 settings。建立菜单栏/快捷键注册和冲突恢复，窗口选择与原生权限分开；验证区域/全屏/窗口（系统支持时）、单实例、退出注销、重新启动。控件识别候选 Accessibility；按需授权且不支持时手动区域回退。若底层目标暂不可用，明确范围及原因，未验收入口不宣称可用。FS-DESK-01/FS-CAP-03。依赖 CP2b/CP2c。
  macOS 焦点窗口使用独立窗口捕获。目标身份或尺寸不匹配时返回错误，不回退桌面截图。自建本进程窗口的 480×320 像素样本通过 16 点核验。菜单栏 10 项操作及中英文标题已离屏核验。外部焦点窗口、权限撤销与重试、实体快捷键触发和多屏仍待验收。见 [98 验收记录](98-macos-window-workflow-acceptance.md)。

#### CP3：共同截图核心及功能对齐（P0/P1）

- [ ] CP3a：Pin 核心闭环。起点：`src/app/pinned.rs`、`src/app/workflow/pinning.rs`、`src/platform/window_visibility.rs`。在 macOS 实现贴图窗口，实际窗口层级、焦点、移动/缩放、合成图 Copy/Save、三个 Pin、退出回收。Windows 现有 pin-lifecycle 证据回归。FS-PIN-01；依赖 CP2c。
  macOS 贴图已支持置顶、缩放、透明度、鼠标穿透和恢复输入。隐藏 NSWindow 属性及最小尺寸检查通过。实际拖动、多贴图焦点、前台复制保存和退出回收仍需验收。
- [ ] CP3b：截图常用动作和设置对齐。现有全屏、延时、快速保存、光标、目录菜单、语言主题、快捷键配置与重启持久化按平台复用；增加延时取消、路径不可写、权限、文件名、设置损坏/升级、输入文字焦点回归。起点：`src/app/workflow/{settings,capture,exporting}.rs`、`src/settings.rs`、bin startup。验收：Windows/macOS 原生流程无路径串用，旧配置不静默覆盖。
  macOS 已接入 Finder 目录请求、系统首选语言和按需创建设置窗口。目录路径、隐藏窗口生命周期及隔离配置重启已通过本地检查。真实 Finder 和前台设置操作仍未复验。
- [ ] CP3c：前置发布资格。执行 M1 所涉 FS-CAP-01/02/03、FS-DESK-01、FS-PIN-01，至少覆盖目标平台用户声明的核心功能，明确未覆盖 Pin/窗口等能力；完成相关 D1/Q2 核心质量矩阵和 REL1–REL3。真实 Mac 与 Windows 结果分别记录；普通宿主 CI/截图不能证明全平台原生验收。无发行条件不阻塞后续独立开发。

#### 历史执行记录

CP1a 已通过 Windows 原生回归。CP1b 的宿主、ARM64 构建和 Mach-O 元数据已有记录。隔离 GPUI 探针已在本机观察到按钮计数变化及关闭后进程存活。用户亲自确认单色菜单栏候选的图标显示、Dock 无图标、设置打开和关闭后重开、退出正常。代码提交 `9691c86b1dcb818322ff415d9f08a8824d18eaba` 包含 Mac 快捷键、窗口识别和显示坐标适配。本机格式和严格 Clippy 通过，工作区测试 913 项通过、1 项忽略。[Windows CI](https://github.com/bruceblink/flash-shot/actions/runs/51894683381) 的原生 MSVC、导出回归和脚本检查通过，条件性实验步骤跳过。详见 [97 验收记录](97-macos-window-capture-acceptance.md)。

隔离应用授权后通过单屏 Retina 网格采样，16/16 点通过。隔离产品入口的区域选择、保存和图片复制已通过样本核验。用户确认前台窗口选区覆盖网格，产品快捷键注册成功。窗口截图输出像素、实体快捷键触发产品截图、正式菜单栏截图入口、智能窗口、文本复制、剪贴板读取、权限撤销后的重试和双屏实机仍待验收。Mac 快捷键诊断包已验证物理按键事件、重复注册冲突和注销后重新注册，见 [96 验收记录](96-macos-global-shortcut-acceptance.md)。实际最低系统版本及生产窗口资源回收仍待验证。详见 [Mac 菜单栏与窗口验收记录](94-cp1b-macos-status-acceptance.md) 和 [单屏截图验收记录](95-cp2a-macos-single-display-capture.md)。CP1b、CP1c、CP2a 保持未完成。

#### 历史样本：macOS 单窗口与离屏工作流

候选 `43bc048a9eb3868d46dd3c1b7c4dfb8d6b7f07ec` 在 macOS 27.2.1 的 Apple Silicon 主机通过本地严格检查。全功能全目标测试 973 项通过、0 项失败、1 项忽略。独立窗口样本通过 16 点核验。裁剪、标注、PNG 回读和图库重开通过离屏检查。独立命名剪贴板的中文文本和 PNG 读写、TIFF 读取通过检查。系统通用剪贴板未测试。交付包空闲常驻内存 10 次采样最高 74.875 MiB。完整条件见 [98 验收记录](98-macos-window-workflow-acceptance.md)。

#### 当前进度：M1 截图，尚未达到发布条件

阶段 0 和 CP1a 已完成。CP1b、CP1c、CP2a 部分完成。CP2b–CP2d 和 CP3 的已有样本仅覆盖各自记录的场景，不据此关闭任务。

- [PR #63–#68 的变更](https://github.com/bruceblink/flash-shot/compare/9b9aa31...4efc976)：修正小数坐标取整，补充 Retina 空隙预算、布局变化拒收、行跨度和 PNG 解码检查。复制帧前重新检查权限。
- [PR #69](https://github.com/bruceblink/flash-shot/pull/69) 区分用户拒绝与应用缺少授权声明。[PR #70](https://github.com/bruceblink/flash-shot/pull/70) 在取得显示器列表后复查权限。[PR #71](https://github.com/bruceblink/flash-shot/pull/71) 标记等待超时，迟到的回调检测到过期后停止处理。这些测试使用受控输入，不证明系统实际撤权或所有并发时序。
- [PR #72](https://github.com/bruceblink/flash-shot/pull/72)：显示器和窗口共用预乘 BGRA 还原逻辑。两行合成图像每行 12 字节，独立解码 PNG 后末像素为 RGBA（32、64、128、128）。[主线 Windows CI](https://github.com/bruceblink/flash-shot/actions/runs/53234418633) 通过，不代表在 macOS 采集了真实图像。

#### 接下来按以下顺序验收

1. CP1b：先在后台核对应用包的部署目标和构建记录。最低可用系统版本仍需在对应系统启动验证。经授权再检查正式窗口输入、关闭、重开和退出回收。
2. CP1c、CP2a：先用无桌面测试检查失败后的新请求不接收上一请求的迟到结果。已有等价覆盖时直接复用。实机另测同一应用拒绝、授权、撤权、恢复后重试；拒绝时不得交付旧帧，恢复后应输出新网格并通过独立解码。没有授权时保留待验收状态，不读取屏幕或系统剪贴板。
3. 前置条件通过后按 CP2b → CP2c → CP2d → CP3a 推进。正式入口与隔离样本分开记录。双屏与混合缩放归 D1，真实音频设备归阶段 3，不作为单屏截图的前置条件。发布前另核对 CP3c、D1、Q2 与 REL 要求。

### 阶段 2：双平台截图效率完整版（S3、S4、CP3）

- [ ] S4-L1：Library 日期筛选与稳定分页。起点：`src/history.rs`、`src/app/history_search.rs`、Library 视图及现有 history-resource-acceptance。明确排序和分页一致性、筛选重置、缺失/损坏条目与限量缓存；300 条已有资源夹具复用、反复开关与清理，跨平台适用。FS-LIB-01。
- [ ] S4-L2：可编辑会话恢复与本地图片。沿用 B3/B8/B10 数据保护与现有版本化项目格式，验证源帧及标注数据、打开/再编辑/另存、旧格式读取、损坏或覆盖拒绝，保持用户文件原样且不重复历史操作。FS-LIB-01；不预先引入数据库或在线同步。
- [ ] S4-P1：Pin 原图/合成图 Copy、Save As 与识别结果可见操作。起点：`src/app/pinned.rs`、`src/app/workflow/{pinning,recognition,exporting}.rs`。验证独立帧与合成帧、重复保存、焦点和持久化范围。FS-PIN-01。
- [ ] S4-O1：二维码逐码交互和本地 OCR。起点：`src/ocr.rs`、`src/translation.rs`、`src/app/workflow/recognition.rs` 及 `flash-shot-image`。在 Mac 与 Win 证明本地依赖、语言、缺失模型、取消和重试；单独选择链接并确认后打开，不能自动访问；可选翻译验证明确选择和脱敏。FS-OCR-01。
  macOS 未显式配置且未发现 Tesseract 时使用 Apple Vision。英文、简体中文、两种混合语言顺序和空白图的离屏检查通过。无效图片、语言和显式 Tesseract 路径已测试。真实选区识别、链接确认、翻译与前台重试仍待验收。
- [ ] S3-M1：macOS 手动/辅助长截图。复用 B4/B11 匹配与拼接；起点：`src/scroll.rs`、`src/app/{scroll_control,workflow/scrolling}.rs` 和平台 scroll/capture。已知彩色/稀疏像素样本、真实滚动后的完整像素、取消/暂停，未授权输入保留手动。Windows 已有手动/辅助和单次滚轮后自动采集不重复开发。
- [ ] S3-A1：连续自动滚动。明确平台输入权限、目标生命周期、滚动节奏、停止/暂停/用户干预。保持相同匹配、帧/内存及计算预算，失败时保留已提交完整内容，回退手动模式；使用原生窗口测试。FS-SCR-01；依赖相应平台 S3-M1 或已有证据。
- [ ] S3-A2：实时拼接缩略图和裁剪预览。后台有界计算、代次失效、UI 可交互、结果与完整导出一致；覆盖噪声、歧义、超预算、取消。水平滚动、分组等仍是候选，评估收益后单独排期。
- [ ] S4-Q：效率完整范围回归。按 M2 实际声明执行 FS-PIN/FS-LIB/FS-OCR/FS-SCR 全路径，重用原生/资源夹具及中英文、两种主题、输入焦点，相关 Q2/D1 通过。只交付已通过的功能。

Library 和 OCR 与连续滚动无硬性依赖，可因设备条件调整单切片顺序。截图效率功能不依赖录屏音频。

### 阶段 3：两平台录屏与音频产品闭环（S2b/S2c）

- [ ] S2b-W1：Windows 真实麦克风与系统声音。先执行 [实际音频操作者验收](33-s2b-operator-audio-acceptance.md)，记录设备/源/时钟/实际音轨，验证实际音量增益和独立完整解码；缺物理设备保持 BLOCKED。保留原生 PCM 显式授权、零增益与 EOF 停止语义，未经独立验收不得替换。
- [ ] S2b-W2：Windows 默认 Record 产品路径。起点：`src/recording/native_audio.rs`、`src/app/workflow/recording.rs`、Windows audio_endpoint/audio_session。依赖 W1 实际媒体证据；通过 UI 选择源、显示器/窗口/区域、无音频/实际可用音源、暂停恢复、停止、重试与输出/终态。FS-REC-01/02。已有无音频矩阵不重写，仅回归。
- [ ] S2c-W3：物理设备断开、源变化及真实失败恢复。真实录制中移除/关闭许可、暂停时停止、窗口消失等适用状态，验证错误、清理、输出保护、健康重试。补尚未证明的风险；不得以合成失败替代物理设备证明。
- [ ] S2b-M1：macOS 无音频三目标录屏，依赖 CP2 原生捕获及 CP1c 权限。试验候选捕获 API 与 FFmpeg/原生编码，明确时间戳、帧缓冲预算、编码器来源、音轨缺失、权限取消；实际 H.264 MP4 完整解码、Pause/Resume/Stop、目标文件保护、子进程与窗口清理。FS-REC-01。
- [ ] S2b-M2：macOS 麦克风/系统声音及默认 Record，依赖 M1；先实际证明 OS、设备及授权能力，再接入录屏。明确系统声音不支持条件，独立音源、真实增益、音画同步、暂停恢复、停止、设备失效、健康重试。双音源混合在明确需求和实测后另立切片。
- [ ] S2-Q：两平台分别核验实际适用三种录制目标、无音频/可用音源、完整解码、实测时间轴/增益、暂停连续性、已有文件、异常与重试，确认用户入口真实行为。容差、测试样本和设备先记录在本切片合同；沿用已有已验收合同的数值，不事后放松门限。禁止将部分通过标作整个 S2c 完成。

S2b-W1/W2/W3 与 S2b-M1/M2 可按独立环境顺序开发。物理音频阻塞不阻断截图版本；录屏未验收能力不能宣称平台对等。

### 阶段 4：质量收敛与 Linux 支持（D1、Q2、CP4）

- [ ] D1-W：真实 Windows 150%/200%、负坐标双屏和混合缩放测试。覆盖选择/微调、标注、Copy/Save/Pin、长截图、录屏及设置窗口中当次发布声明的功能；实际像素、物理边界、焦点、窗口清理。单屏 100% 不替代。
- [ ] D1-M：Mac Retina、多屏混合缩放、负坐标/坐标方向、窗口跨屏，使用 OS 实际显示与像素映射的已知网格夹具。若跨屏无法证明物理像素契约，保持功能限制并记录已支持范围，不放松核心目标。
- [ ] Q2-P：双平台性能与资源。使用同源码 Release 构建及设备/系统记录：热快捷键 p95 ≤100 ms、冷启动 p95 ≤500 ms、Copy p95 ≤250 ms、4K 标注帧时间 p95 ≤16.7 ms、未加载可选 OCR 空闲工作集 ≤80 MiB、空闲 CPU 接近 0%、连续 100 次无无界增长。复用 `capture-stress`、`annotation-stress`、`history-resource-acceptance` 及相应原生工具；CPU 合成器不是 GPUI 交互门禁。每项先固定样本、测量起止、设备和失败处理，报告原始或可复算数据；不同平台单独验收。
- [ ] Q2-U：原生 UI/生命周期。English/简体中文、浅色/深色、420×420、520×640、980×760、键盘焦点、缩放、窗口可见和关闭再开；真实操作与静态 UI 渲染分开。执行取消、过期任务、资源释放或安全阻塞，权限及外部进程只在授权夹具运行。
- [ ] CP4a：Linux 宿主前置条件；先跑现有 [Linux 可行性验证](linux-platform-validation.md)，固定工具链及代表性 GNOME/KDE/X11 环境（实际可测试范围记录）。普通构建通过不证明显示服务器/权限适配。
- [ ] CP4b：Linux X11 原生截图核心。选择合适接口，完成捕获、显示映射、窗口、剪贴板、快捷键、授权、取消、清理和同等核心 FS-CAP/FS-DESK 路径。
- [ ] CP4c：Linux Wayland 原生截图核心。候选 portal/PipeWire，实际用户选择源、授权拒绝、会话关闭、源断开和可用合成器能力；不能使用 X11 兼容层绕过授权。验证像素、Copy/Save/Cancel、快捷键降级，平台差异可见。
- [ ] CP4d：Linux 效率/录屏及发行能力。优先复用标注/Pin/历史/识别/滚动，录屏依赖实际可用的帧流与音频能力；按同一用户场景、D1/Q2 和独立 REL 验收。发行格式、最低系统、音源和签名策略待决。Linux 不阻塞 Windows/macOS 既定范围。

Q2/D1 为持续任务，每次功能切片需要与变更相关的回归。高风险未通过且属于当前宣称范围时，不进入发布；环境缺失仍写 BLOCKED，不调整原门禁。

### 阶段 5：按范围发布（REL）

- [ ] REL1：确定实际支持平台、功能范围、具体版本、系统/处理器范围与用户已知限制，更新 README 中英文、CHANGELOG、实际平台部署手册及本计划。当前固定 Windows 分发规则；macOS/Linux 打包范围需新增平台规范并经过批准。不修改当前 0.2.1 源码版本或创建 Tag，直到进入真实版本准备。
- [ ] REL2-W：Windows 保留 [Release 规范](release-policy.md)、[Windows 分发手册](windows-distribution.md) 的安装器、便携 ZIP、实际 Authenticode 签名模式和签名/校验门禁。若候选跨平台发布工作流变化，保持准确主线 CI 和原有 Windows gate。
- [ ] REL2-M：Mac 发行先以实际原生应用包验证 bundle 标识、原生架构、依赖、权限、安装/启动/退出、实际签名及公证策略和校验值；不得默认引入 Mac App Store 或未批准的发行渠道，不擅自选择证书或静默降级。仅提供通过验收的 Apple Silicon（ARM64）原生发行包，验证实际架构；不构建 Intel Mac 或通用二进制发行资产。最低系统（CP1b+实际验收）及发行渠道仍待确定，按用户批准的策略更新 Release 规范及脚本。
- [ ] REL2-L：Linux 分发格式与安装依赖/签名等由 CP4 验收后单独确定；验证原生包、桌面集成、卸载与用户权限。不承诺统一安装包或所有发行版。
- [ ] REL3：准确版本准备提交的 main push CI 全通过，核对源码树及所有适用平台门禁。Tag 前核验实际版本、Tag 不存在及签名策略，按 [Release 规范](release-policy.md) 从同一源码生成实际 Draft 资产。下载复核清单、SHA-256、签名/公证、安装启动、FS-REL-01。全部通过且获授权后公开同一 Draft，再回读 Release、Tag、下载资产与签名状态。失败按规范保留证据，不重打 Tag、不覆盖已公开文件。

不按日期或 PR 数宣布完成。每个里程碑只对实际通过的平台、功能和显示/设备矩阵声明支持；不把候选功能加入正式发布范围。

## 4. 暂缓与按需维护

- C1 原生打印：按原用户决策暂缓，重新排期才验证图片/PDF 方向、缩放、透明底色及成功/取消/失败。
- R1 私有截图核心：CP1 允许最小平台边界提取；不预先创建公共 crate、公共 ABI 或额外生产二进制。
- P3 插件平台（历史编号）：仍为 0.3.0+ 候选，明确权限、FrameStream、资源限制与隔离后再评估；不是阶段 3 中的必要功能。不因潜在付费插件提前开发，不把核心功能迁移至付费插件。
- 商业化：当前不立项。未来若启动，基础版一次性买断，高级插件独立付费；具体功能/权益、价格、插件计费方式、授权与许可证兼容性届时单独决策。当前不开发收费、许可证激活或插件交易系统，不修改现有 AGPL-3.0-only 许可证。
- 真实 HTTPS 翻译：具备明确服务配置后验收请求、取消、恢复和隐私边界，测试响应不证明远程通过。
- 高级标注（橡皮擦、聚光灯、滤镜、更多形状/样式）及 Table/LaTeX/Markdown/HTML 识别输出：选定场景后再开发，不阻塞截图核心。
- 不自动纳入插件市场、通用协作、云同步、浏览器或移动端。

## 5. 统一验收与提交规则

保留现有 Windows 质量与发布门禁；新增平台采用宿主检查和原生证据，不削弱既有测试。
Rust 源码、清单和锁文件变更执行固定工具链及与修改有关的回归，Windows 在同一 PowerShell 进程初始化 MSVC/CMake：

```powershell
rustc -Vv
cargo fmt --all -- --check
cargo check --workspace --all-targets --all-features --locked
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo test --locked -p flash-shot-domain -p flash-shot-image --all-features
cargo test --workspace --locked
cargo test --workspace --all-features --locked
git diff --check
```

普通运行不得启用真实桌面操作权限。Windows 平台或 dev-tools 变更另执行：
```powershell
cargo check -p flash-shot-app --target x86_64-pc-windows-msvc --all-targets --all-features --locked
cargo build --release -p flash-shot --features dev-tools --locked
```
macOS/Linux 宿主先完成原生工具链及系统依赖准备；CP1/CP4 建立对应质量矩阵，未建立前不得写为已通过。
遵循仓库 AGENTS.md：默认直接在 main 上开发单个有界切片，不创建 dev；如用户选定或已明确授权隔离 acceptance 分支（现有专项 CI 配置依赖分支前缀），按 Draft PR 验收绑定候选 SHA、基线及检出树，通过后按批准方式合并并核对源码树。不能绕过分支专项门禁；无条件执行门禁则保留待验收状态。普通测试不能替代真实显示器、权限、音频设备与用户输入。
外部服务集成使用隔离环境；条件不足保留未完成状态。文档变更检查内容、相对链接、UTF-8/LF 与 git diff --check，不触发构建 CI。
每个独立切片验证通过才能标记完成；不提交为已验收的失败或未验证实现。

## 6. 文档职责与证据索引

- 本文：唯一任务顺序、状态、验收条件及平台范围。
- [产品需求](requirements.md)：产品定位、场景、功能、非功能预算。
- [软件产品设计](product-design.md)：产品能力、页面工作流、使用体验与可验证用户路径。
- [开发设计思路](architecture.md)：当前实现与未来候选平台边界。
- [Windows 手工验收记录](windows-manual-acceptance.md)：真实环境、操作、产物与清理证据。
- [Linux 平台可行性验证](linux-platform-validation.md)：Linux 技术前提和独立验收矩阵。
- [CHANGELOG](../CHANGELOG.md)：版本历史和未发布变更。
- [Release 规范](release-policy.md) 与 [Windows 分发手册](windows-distribution.md)：现行 Windows 发布规范及操作。
- [2026-12-11 代码审查](04-code-review-2026-12-11.md)、[2026-11-14 代码审查](03-code-review-2026-11-14.md)、[2026-11-07 代码审查](02-code-review-2026-11-07.md)：固定版本历史，不替代当前状态。
- 各切片的合同、验收报告与旧计划：保留原文件和 Git 历史，不删除或改写历史测试计数。
