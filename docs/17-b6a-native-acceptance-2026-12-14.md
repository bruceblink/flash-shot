# B6a 录屏工作线程完成凭据与限时等待原生验收记录（2026-12-14）

- [PR #14](https://github.com/bruceblink/flash-shot/pull/14)，候选 3c606a6a3551020b92ef3389034085d57cf10e16。
- 合并提交 6b8c367249a700022e315e852a5d641ae72e1e5e；验收及合并树 713efc869dc30de3db72a4281d1c2c40719b4030；临时分支已删除。
- [CI #49196342323](https://github.com/bruceblink/flash-shot/actions/runs/49196342323)，实际检出 9b0bd95720958f7b4e1578aa3cfa2e3d8b935f1e，success。
- [工件 16709789257](https://github.com/bruceblink/flash-shot/actions/runs/49196342323/artifacts/16709789257)，38898 字节，独立计算 SHA-256 c5edb99586a0e509adab70155c3ce31579fe51975c83c581ee6063df43dc13ce，14 个 ZIP 成员 CRC 全部通过。

Windows NT 10.0.26100.0，Rust 1.100.1 x86_64-pc-windows-msvc，MSVC 14.52.37025，SDK 10.0.26100.0。普通默认 689、全特性 838 项通过；每组 11 项显式忽略；11 项未授权拒绝及 11 项授权原生桌面测试通过。两组日志中全部八项 B6a 回归成功，包括暂停后恢复并正常停止、真实子进程超时放弃、队列饱和下完成凭据、清理失败及目标文件冲突。格式、全目标全特性 check、严格 Clippy、打包与 21 项 Python 校验通过。Linux 491 项应用层测试通过。

测试使用无设备子进程及合成文件字节，并非真实 MP4 播放验收。B6a 已建立独立完成凭据及有界调用方等待；正常停止期限仍为 10 秒，等待超时不等于已强制终止或清理。B6b 必须解决应用退出前协调、启动竞态和实际录制/暂停/启动中/停止中退出；B7 负责 UI 终止事件可靠送达。未创建新版本、Tag 或 Release。
