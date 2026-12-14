# B6b2 原生在途探测退出验收记录（2026-12-14）

- [PR #20](https://github.com/bruceblink/flash-shot/pull/20)，候选 6b375ae74bf8e11fa90f4839c79dd093a0de15f9；基线 6992d933115b888e0ce4a940c21d007f6996acb8。
- 合并提交 e548611f62f918a24ecb0e6edccba5e1e62266f0；验收及合并树 b08b875f2b8fcabed4a6c21361675b17aa8bbf43；临时分支已删除。
- [CI #49258488226](https://github.com/bruceblink/flash-shot/actions/runs/49258488226)，实际检出 ec65a1ada06dea07dad46039c5a31dc793bed959，success。
- [工件 16737477518](https://github.com/bruceblink/flash-shot/actions/runs/49258488226/artifacts/16737477518)，935078 字节，上传记录 SHA-256 1877224dbc1ee2297a25d893dc0fea3aa3bb47cf7c9a5a2a07230fcee3265794。未独立下载工件或重新解码。

默认工作区 712 项、全特性 863 项普通测试通过，各显式忽略 11 项。11 项无授权桌面测试按预期拒绝，授权复验全部通过。六种状态组合解析与精确 PID 断言通过。Windows MSVC、严格 Clippy、真实 FFmpeg 9.1、Tesseract v5.5.3.20260724 支持检查、5344 字节合成 MP4 完整解码及发布脚本通过。

六种原生 Quit 专项在同一已验收树上强制启用。既有四种录屏场景保留；新增 support/audio 场景经生产处理器和真实 FFmpeg lavfi/null 夹具，要求实际持有的进程句柄表明探测在途，取消后的 Job Object 回收凭据在 Quit 确认之前出现，退出码为 0 且无残留进程或录屏文件。整个脚本门禁成功。验收桥直接调用处理器，不等同物理点击或实际 DirectShow 设备列举中断；不打开真实音频设备。未确认资源恢复与 B7 仍开放。未发布新版本。
