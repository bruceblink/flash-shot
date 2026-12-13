# B8 最终保存路径与覆盖确认 — 原生验收记录

验收与合并日期：2026-12-13（北京时间）。

## 固定身份

- 基线 main：2dc51c382c82c8091e3f8c1fa7dee5f69729cbff。
- 最终候选：7310f1e530e8cf9fd655b421143c29a23246a866。
- 实际 CI 检出：801c1fa59354518fe6ba449fc3bba18cce93377b。
- 候选、实际检出及 squash 合并提交共用源码树：28652e0057c8c88f4751761c55ddfffa178927a5。
- [PR #4](https://github.com/bruceblink/flash-shot/pull/4) 已合并，[main 提交 ce535ee](https://github.com/bruceblink/flash-shot/commit/ce535eee620820c28146730d22909b3bbd37147a) 已核对源码树；临时分支已删除。
- [最终 CI #49041347469](https://github.com/bruceblink/flash-shot/actions/runs/49041347469) 全部步骤成功；[合并后主线 CI #49048275665](https://github.com/bruceblink/flash-shot/actions/runs/49048275665) 也已执行完成且 conclusion=success。

## 原生环境及自动化

Windows Server 2025 NT 10.0.26100.0；Rust stable 1.100.1，x86_64-pc-windows-msvc；MSVC 14.52.37025、Windows SDK 10.0.26100.0。Rustfmt、全工作区全目标全特性 locked check、严格 Clippy、域/图像回归、11 项 B8 定向测试、638 项默认特性工作区测试、Release dev-tools 构建及全部打包/发布脚本检查成功。未运行完整全特性 workspace tests。

[工件 16645429102](https://github.com/bruceblink/flash-shot/actions/runs/49041347469/artifacts/16645429102)，1,327,893 字节，保留 7 天；下载 ZIP SHA-256：e32b074595f8bb5fd66bedaeb0ef8782cbe7164c099f332203da8c4db29acebe。106 个 ZIP 成员 CRC 校验通过。验收 EXE SHA-256：4f770d8714af6af66d8c8bb6889ffd7df8805223c4a94d143e8709d4d5a48625，23,760,384 字节。

隔离 GitHub 托管交互会话 2；单屏 1024×768、96 DPI；English/dark。报告 schema 36，PID 1584，status=passed，exit=0。真实 UI：

- 保存对话框取消、标准覆盖拒绝、缺失/错误后缀项目拒绝、孤立附属文件拒绝、图像拒绝、独立标注文档拒绝，均保留原文件。
- 占用附属文件导致发布失败时原 PNG 和附属文件保持不变；解除占用后在同一编辑器确认覆盖、重新打开成功。
- 重新打开的像素和标注文档完全一致。最终源与目标 PNG（960×600）逐字节一致，SHA-256 238ee065a86fbd09505a8ca246bb4ad03fb3ed402c8e10f0dfc44bc465151cde；源与目标标注 JSON 逐字节一致，SHA-256 3a39b0c53d105253b874b2e133fbd6dff75c7ef5a23e61e0bee3e5bbde54251c。
- 无暂存残留；输入释放；cleanup idle，overlay_count=0，pinned_count=0，visible_process_windows=0，无待清理窗口，capture_preflight_ready=true。

前三轮 [CI 48974833766](https://github.com/bruceblink/flash-shot/actions/runs/48974833766)、[CI 48978765602](https://github.com/bruceblink/flash-shot/actions/runs/48978765602)、[CI 48985091184](https://github.com/bruceblink/flash-shot/actions/runs/48985091184) 分别修复 DirectUI 正文/按钮识别、取消后的悬停状态复核、标注对话框隐藏扩展名识别。第四轮在完整固定树上重新执行，未跳过门禁。

## 边界

B8/R8 关闭。对标准路径已存在的情形也追加最终路径授权，可能出现两次确认；不提供跨应用文件锁或崩溃原子提交保证。未覆盖中文 shell、高 DPI、多屏及跨进程并发修改。B9 历史保护仍开放；未创建版本 Tag 或正式 Release。
