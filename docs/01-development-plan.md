# 主线开发计划

更新日期：2026-12-18。源码版本：`0.2.1`（根目录 Cargo.toml）。
本文件是 Flash Shot 唯一维护的开发目标、任务顺序、阻塞和验收条件。产品需求、架构、验收报告和发布规范各自保留其职责。
本次调整前的完整历史计划保存在 [固定基线 fd1f90a9341dd66658ed28f2e958695214077a34](https://github.com/bruceblink/flash-shot/blob/fd1f90a9341dd66658ed28f2e958695214077a34/docs/01-development-plan.md)；
历史验收报告及原验收工件引用全部保留，不迁移或覆盖证据。

## 1. 产品目标与支持边界

Flash Shot 是基于 Rust 和 GPUI Kit 的跨平台原生桌面截图软件，录屏、标注、固定贴图、识别和历史记录为配套能力。
Windows 和 macOS 是一级目标平台，Linux 是后续目标平台。现有 Windows 实现是迁移与回归基线，不再作为产品平台上限。
不承诺所有平台采用相同系统 API 或同时实现全部可选能力。平台差异要通过能力状态、权限提示和降级策略明确呈现。

- Windows：保持现有生产能力及验收门禁，完成录屏音频和显示环境收敛。
- macOS：进入主线优先研发范围；先实现截图核心闭环，再逐步补齐高级能力。首批建议优先 Apple Silicon 原生环境；Intel 支持范围、最低版本及发行方式待实测和确认。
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
- macOS/Linux：纯领域和图像能力可复用，但尚未具备经过原生验收的产品级捕获后端。非 Windows 桩或 UI 编译结果不等于平台支持。

## 3. 优先级与执行顺序

阶段 0 至阶段 5 是执行顺序标签，原 B/S/Q/D 标识及验收记录不重编号。每个开发切片独立实现、验证和提交；合并后更新本计划。
优先端到端用户价值，禁止为测试数量无限拆分等价故障。被设备阻塞时可推进无依赖切片，但不得降低阻塞项的验收要求。

### 阶段 0：当前 Windows 录屏回归收敛（S2c）

- [x] PR #59 完成准确候选提交的 Windows 专项 CI 与 Rebase 合并；核对候选和合并树一致。
- [ ] 汇总准备、创建、立即退出、Start、活动读取、停止、取消及清理未确认等失败类别，对已有证据去重。只补尚有风险或发生真实回归的场景。
- [ ] 将实际设备断开和真实录屏音频异常归入 阶段 2 的物理设备门禁，不在合成测试上重复宣称设备验收。

完成条件：候选通过，现有文件不变、失败不发布、错误保留、资源释放或明确安全阻塞；健康重试成功。
若真实设备不可用，不阻塞 阶段 1 的独立平台适配。

### 阶段 1：Windows/macOS 原生截图共同基础（新增 CP1–CP3）

- [ ] CP1 平台边界与构建：核查 Windows 专属类型、依赖、资源与入口；明确捕获、显示器、剪贴板、快捷键、窗口/层级、目录、权限、托盘及进程的产品接口。
  建立 macOS 宿主构建与最小 GPUI 窗口 Smoke Test；不要求直接复制 Windows 的系统调用或后台线程模型。
- [ ] CP2 macOS 截图闭环：候选 ScreenCaptureKit 捕获及 Accessibility 窗口/控件识别，候选 NSPasteboard 复制；评估全局快捷键、菜单栏和原生权限。
  先完成全屏/区域、标注、复制、保存、取消及再次截图；再完成窗口选择和可选控件识别。权限未授权、取消、拒绝及撤销时提供可恢复提示，不打开未授权资源。
- [ ] CP3 平台共用截图功能：固定贴图、历史、延时、二维码、本地 OCR、导出格式与设置兼容；分别验证窗口层级、鼠标/键盘、原始物理像素及退出清理。
  保留平台差异和能力降级，不以跨平台桩返回成功。

完成条件：真实 macOS 桌面执行快捷键→选择→标注→Copy/Save/Pin/Cancel，验证截图像素、复制消费者、保存结果、权限恢复、窗口和任务清理。
Windows 对应路径回归通过。普通 macOS CI 通过不等于真实桌面验收。首批 macOS 目标设备与最低系统版本在 CP1 确定。
D1 的 macOS Retina/混合缩放和 Windows 高 DPI/多显示器验证并入阶段 4；CP2 已须满足真实目标屏幕的物理坐标契约。

### 阶段 2：两平台录屏与音频产品闭环（S2b/S2c）

- [ ] Windows 真实麦克风与系统声音；默认 Record 控件接入经过授权的原生路径，实际增益、音画同步、暂停恢复、停止、设备断开及失败重试。
- [ ] macOS 主屏/窗口/区域录屏适配，评估系统捕获 API、麦克风及系统声音能力和 FFmpeg/本地编码路径；明确权限、输入来源及不支持条件。
- [ ] 两平台分别执行三种录制目标与可用音源组合（无音频、麦克风、系统声音）；记录设备、版本、时钟域、实际视频/音轨、完整解码、正负增益、连续性及恢复。无音频不得有意外音轨。
- [ ] Linux 不提前复制 Windows WASAPI 或 macOS 后端；其录屏以平台能力验证为前提。

S2b 原生 PCM 显式授权、零增益及禁止 q 回退的 EOF 停止语义继续保留，直到独立验收替代方案。
缺真实设备或系统能力时保持 BLOCKED，合成音视频不替代物理音频。可以先交付独立截图核心，不将未验收录屏宣传为平台功能对等。

### 阶段 3：共同产品功能收敛（S3/S4）

S3 已有垂直手动和辅助滚动截图及单次滚轮后自动捕获，不重复实现。顺序：
- [ ] 首选连续自动滚动采集（明确平台授权、停止、暂停与取消边界）。
- [ ] 实时拼接缩略图及裁剪预览。
- [ ] 水平滚动为候选，完成收益与不同应用/平台输入能力评估后再决定。

S4 现有 Pin 合成图 Copy、快速保存与 Library 搜索、来源筛选、删除及保留数量不重复开发。顺序：
- [ ] Library 日期筛选、分页及可编辑会话恢复，分别验证历史迁移、失败恢复与性能。
- [ ] Pin 未标注原图复制、另存为、识别结果持久化。
- [ ] 二维码逐码 URL 操作；文件分组按实际需要选择。

每次只选一个用户场景，验证适用平台的真实输入、像素、产物、双语状态、失败重试与资源清理。
不因 macOS 适配重写已稳定的领域图像算法；不绕开 B4/B11 的正确性与预算。

### 阶段 4：质量收敛与 Linux 支持（D1、CP4）

- [ ] D1：Windows 真机 150%/200%、负坐标双屏、混合 DPI；macOS Retina、多屏混合缩放与窗口跨屏移动。
  覆盖选择/微调、标注、Copy/Save/Pin、滚动、录屏及设置窗口，记录物理边界、导出像素、窗口和任务清理。
- [ ] 性能：按 [产品需求](requirements.md) 的预算记录同源 Release、设备、样本数、失败数与清理；真实 4K 标注 p95 ≤16.7 ms、截图 Copy p95 ≤250 ms、快捷键响应 p95 ≤100 ms、
  冷启动 p95 ≤500 ms、空闲 CPU/工作集及连续 100 次资源无无界增长。两平台分别测量，基准差异单独注明，不伪造结果或降低门槛。
- [ ] UI：English/简体中文、深色/浅色及 420×420、520×640、980×760 布局；真实操作与静态渲染分别记录。
- [ ] 故障矩阵：补齐与实际改动相关的权限、历史索引、设备和退出边界；跨进程写锁/崩溃原子更新仅出现明确产品风险时另立切片。
- [ ] CP4：Linux Wayland 与 X11 分别使用 [Linux 平台可行性验证](linux-platform-validation.md)。先跑原生前置检查，再实现截图、复制、保存、取消、快捷键/授权及平台降级；随后补高级能力。
  该平台原生发行独立验收，不阻塞已经明确范围且通过验收的 Windows/macOS 首批交付。

D1 或设备条件缺失必须明确标为 BLOCKED；不将单屏 100% 或静态截图当作跨平台通过。

### 阶段 5：发布收敛

- [ ] 明确版本号、实际支持平台、具体功能范围、未通过项与签名策略；不得自动将候选功能变为发布要求或把未验收能力写为可用。
- [ ] 同步 README（中英文）、CHANGELOG、主线计划、实际平台分发手册和已知限制。
- [ ] Windows 继续遵守 [Release 规范](release-policy.md) 与 [Windows 分发手册](windows-distribution.md)，便携 ZIP 和安装器保留原门禁。
- [ ] macOS 发行前单独建立并验收原生构建、应用包、安装/启动、权限恢复、签名/公证策略及发布资产核验；发行渠道和证书选择待确认。
- [ ] Linux 分发格式、系统版本、签名及资产门禁在 CP4 验收后独立确定。
- [ ] 版本准备提交准确 main SHA 的 CI 通过后才创建 Tag；实际 Draft 产物、签名模式、校验值和 GitHub Release 发布前后回读。
  当前不修改版本、不创建 Tag，不宣布已发布。不得绕开既有发布门禁。

## 4. 暂缓与按需维护

- C1 原生打印：按原用户决策暂缓，重新排期才验证图片/PDF 方向、缩放、透明底色及成功/取消/失败。
- R1 私有截图核心：CP1 允许最小平台边界提取；不预先创建公共 crate、公共 ABI 或额外生产二进制。
- P3 插件平台（历史编号）：仍为 0.3.0+ 候选，明确权限、FrameStream、资源限制与隔离后再评估；不是阶段 3 中的必要功能。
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
隔离 Draft PR 验收绑定候选 SHA、基线及检出树；通过后合并并核对源码树，清理临时分支。普通测试不能替代真实显示器、权限、音频设备与用户输入。
外部服务集成使用隔离环境；条件不足保留未完成状态。文档变更检查内容、相对链接、UTF-8/LF 与 git diff --check，不触发构建 CI。
每个独立切片验证通过才能标记完成；不提交为已验收的失败或未验证实现。

## 6. 文档职责与证据索引

- 本文：唯一任务顺序、状态、验收条件及平台范围。
- [产品需求](requirements.md)：产品定位、场景、功能、非功能预算。
- [开发设计思路](architecture.md)：当前实现与未来候选平台边界。
- [Windows 手工验收记录](windows-manual-acceptance.md)：真实环境、操作、产物与清理证据。
- [Linux 平台可行性验证](linux-platform-validation.md)：Linux 技术前提和独立验收矩阵。
- [CHANGELOG](../CHANGELOG.md)：版本历史和未发布变更。
- [Release 规范](release-policy.md) 与 [Windows 分发手册](windows-distribution.md)：现行 Windows 发布规范及操作。
- [2026-12-11 代码审查](04-code-review-2026-12-11.md)、[2026-11-14 代码审查](03-code-review-2026-11-14.md)、[2026-11-07 代码审查](02-code-review-2026-11-07.md)：固定版本历史，不替代当前状态。
- 各切片的合同、验收报告与旧计划：保留原文件和 Git 历史，不删除或改写历史测试计数。
