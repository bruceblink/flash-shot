# GPUI Kit 0.13.0 升级 — 原生验收记录

验收与合并日期：2026-12-12。

## 1. 固定身份与交付

- 升级前 main：`e686584f44d6e49892430ad54d245f6654345ade`。
- 最终候选：`0aaeb10260f5c61fe023529c5d4701b1d449b169`。
- 实际检出：`e4d1e43d45ed886502f667768719ccc6d125d48f`，父提交为上述 main 与候选。
- 三者中的候选、实际检出及最终合并共享同一源码树：`b7754db97b820a88fd231321cf7741f07b46e0d6`。
- [PR #3](https://github.com/bruceblink/flash-shot/pull/3) 已 squash 合并；[合并提交](https://github.com/bruceblink/flash-shot/commit/e50901930bcf722ef0e9689c27c982b14ea9c9de) 为 `e50901930bcf722ef0e9689c27c982b14ea9c9de`；临时分支已删除。
- [最终 CI #48967829850](https://github.com/bruceblink/flash-shot/actions/runs/48967829850)，[作业 #150611565526](https://github.com/bruceblink/flash-shot/actions/runs/48967829850/job/150611565526)，全部步骤成功；[最终审计评注](https://github.com/bruceblink/flash-shot/pull/3#issuecomment-7650846622)。
- [合并后主线 CI #48969480335](https://github.com/bruceblink/flash-shot/actions/runs/48969480335) 已触发，归档时未取得最终结果。

## 2. 实现范围

GPUI Kit 0.6.6→0.13.0；GPUI Base/Component 同为 0.13.0；GPUI Pre/Platform/Windows 0.3.16。保留现有后端、其他直接依赖与版本策略。迁移异步窗口创建及登记、过期回调清理、显示器居中参数和原有平台快捷键语义。显式辅助滚动改为对经核验的目标 HWND 投递一次 WM_MOUSEWHEEL，使用当前 400ms 等待周期的鼠标恢复租约，不依赖全局滚轮路由偏好；不覆盖用户随后移动或按住鼠标的状态，不绕过 Windows 完整性级别。无 B8/B9/B4 算法变更，无版本发布。

## 3. 自动化和实际桌面

Windows Server 2025（NT 10.0.26100.0）、Rust stable 1.100.1 x86_64-pc-windows-msvc、MSVC 14.52.37025、Windows SDK 10.0.26100.0。Rustfmt、全工作区全目标全特性 locked check、严格 Clippy、默认特性工作区测试、显式 Release dev-tools 构建及全部打包/发布脚本测试通过。141 次定向测试 + 3 次 GPUI 几何回归 + 631 次默认工作区测试 = 775 次 Rust 测试执行（有重复）。没有运行全特性完整 workspace tests。此前 Linux 实际应用库 427/427、基础设施 28/28、实际滚轮源码独立 5/5，应用/组件全目标检查与滚轮源码 Windows-target 严格 Clippy 通过；Sprite 不能链接完整 MSVC 应用，Windows CI 为原生权威。

[验收工件 16614033080](https://github.com/bruceblink/flash-shot/actions/runs/48967829850/artifacts/16614033080)，2,630,323 字节，保留 7 天。下载 ZIP SHA-256 `502ac9c2f54cec42b191f45217642195847cfb8d1e1dd93c78e5c0921d9027d1`，118 个成员 CRC 全部通过。实际 Release EXE SHA-256 `26c231efe9573323cf19e2348000a1c87c493f36ce32d29daa435699b78cb9cb`，23,609,856 字节。GitHub 托管隔离交互会话 2，单屏 1024×768、96 DPI，English/dark。四份 schema 36 报告 status=passed：

- B3 PID 1928：真实取消、拒绝覆盖、确认覆盖、占用回滚、同一编辑器重试、重开及清理。独立核验源与目标 PNG（960×600）逐字节相等，SHA-256 `238ee065a86fbd09505a8ca246bb4ad03fb3ed402c8e10f0dfc44bc465151cde`；标注 JSON 逐字节相等，SHA-256 `3a39b0c53d105253b874b2e133fbd6dff75c7ef5a23e61e0bee3e5bbde54251c`。
- Copy PID 7644：471×230，真实工具栏点击、隔离进程内观察器、完全一致像素、仅一次导出、保留编辑窗口、Escape 后清理；未写真实系统剪贴板。
- Pin PID 2732：三个 189×240 源图逐像素一致；实际三窗口排列、拖动、Ctrl+L 锁定/解锁、缩放、再次捕获和取消、一个指针关闭与两个 Escape 关闭、外部夹具退出均通过。
- Scroll PID 7048：真实 More→Scroll shot→Shift+Space→Finish→Escape；目标 HWND 459320（命中夹具），收到且只收到一次 WM_MOUSEWHEEL，delta -360，偏移 0→288px，鼠标 (461,627) 恢复。两张 594×380 源图，97px 算法重叠，实际 610×702 编辑器和 594×663 拼接源图。最后 Escape 关闭，滚动任务、帧计数、选区及窗口清理通过。拼接源 PNG SHA-256 `26418ce14d464211f2bbc46fbbe112d6ba206d704a33c4670df4ab598885b3f3`，见工件内 04-scroll-stitched-source.png。

四个进程均 exit 0；cleanup 均 idle、overlay_count=0、pinned_count=0、visible_process_windows=0、capture_preflight_ready=true、无待处理 teardown。原生门禁结果不能替代真实系统剪贴板性能、高 DPI、多屏、中文 shell、全部主题、设备音轨或正式发布验收。

## 4. 继续收敛的明确问题

B4 保持开放：独立解码上述两张源 PNG 和拼接 PNG，证实真实重叠 92 行的 RGB 像素一致，算法却选择 97 行。拼接实际完整保留首帧，再拼接第二帧裁去 97 行的内容；正确输出高度应为 380+288=668，实际为 663，丢失 5 行。算法未在 GPUI 升级中改变。本次关闭的是窗口/输入/采集/Finish/Cancel 生命周期门禁，不是 B4 内容正确性。将上述测量纳入 B4 的确定性及原生回归；B11 资源预算也未完成。紧凑拼接窗口的 Copy/Save 专项及任意应用对直接 WM_MOUSEWHEEL 的兼容性尚未验收。后续仍按 B8→B9→Q1a/Q1b→B4/B11 顺序推进，不扩大功能集。

## 5. 历史验收修正

原生验收先后处理紧凑/展开工具栏定位、Pin 测试夹具尺寸及窗口遮挡、滚轮投递、紧凑拼接窗口 Cancel 坐标计划、报告字段遗漏。各次失败证据和真实修复记录见 PR #3。最终固定源码树重新执行全部门禁，未用早期部分成功替代最终证据。未创建正式发布标签。
