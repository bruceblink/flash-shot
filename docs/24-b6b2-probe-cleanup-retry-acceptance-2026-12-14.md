# B6b2 探测清理重试验收记录（2026-12-14）

- [PR #21](https://github.com/bruceblink/flash-shot/pull/21)，候选 89113e89f545647b09596e459cc95e1df3cbcdde；基线 ec6031730888b8b476cce5d2a33c84cf1a27c249。
- 合并提交 67637bf8841b8dddb982b12cf1d0444a3ad0e8ce；验收及合并树 7186a08f4d6240dd9a4d7a9edf66e9e824f7a63c；临时分支已删除。
- [CI #49276714350](https://github.com/bruceblink/flash-shot/actions/runs/49276714350)，实际检出 453628307ebf2d203087de058fd5f516ef041505，success。
- [工件 16748367587](https://github.com/bruceblink/flash-shot/actions/runs/49276714350/artifacts/16748367587)，940282 字节，上传记录 SHA-256 94ee43facf160808cbe8b5077446f3546b2e5519c19c0ac15260b2640241457a。未独立下载或重解码工件。

Windows 默认工作区 715 项、全特性 866 项普通测试通过，各显式忽略 11 项。无授权桌面测试按预期拒绝，11 项授权复验通过。两组均通过三项新增测试：多个 retained Job Object 的零预算保留及重试、无关未知故障不被清除、启动许可释放后仍持有资源。严格 Clippy、Windows MSVC、真实 FFmpeg 9.1、Tesseract v5.5.3.20260724、合成 MP4 独立解码、六种原生 Quit 及发布脚本均通过。

对成功归属 Windows Job Object 的探测进程，首次清理未确认时关闭管道并保留 Child 和 Job Object 原始句柄；Quit 在全部探测许可释放后，在既有总预算内重试，每份资源清理最多使用原 2 秒上限，仅核验成功后清除对应故障。保留取消状态。无所有权证据、归属失败、异常 unwind、Unix PID 组及永久未确认录屏工作线程不冒险清除；OCR 不新增持有资源重试。测试的首次错误为确定性注入，不声称能恢复所有真实 OS 故障。后续 B7 独立验收终止事件及 UI 状态。未发布新版本。
