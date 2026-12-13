# Q1a 原生验收记录（2026-12-13）

- PR：[#6](https://github.com/bruceblink/flash-shot/pull/6)，候选 8f14755a354e964d6d7896c1439ad2f6f5e627d0。
- 合并提交：e45a4effd87d211af1ef24f9f8518c39c0168f06；验收与合并树：2f13249fe71ed922ba466fd416e4905b20b4b87c。
- [Windows CI #49084733640](https://github.com/bruceblink/flash-shot/actions/runs/49084733640)，checkout 906f620148bdbe3b824a711ff11298149e80bc2e，success。
- [验收工件 16664220320](https://github.com/bruceblink/flash-shot/actions/runs/49084733640/artifacts/16664220320)：130121 字节，SHA-256 46626392a694e715ba05691c4c935cfb9d0d1756427fadcda63563c0b98743e1，37 个 ZIP 成员 CRC 通过。

## 环境与结果

Windows NT 10.0.26100.0、Rust 1.100.1 x86_64-pc-windows-msvc、MSVC 14.52.37025、Windows SDK 10.0.26100.0。全特性编译、严格 Clippy、已有打包与发布脚本检查通过。

普通 workspace tests：636 通过、11 显式忽略。独立原生测试：11 项未经授权拒绝、11 项显式授权通过。交互进程 Session 2、UserInteractive=True。非交互 S4U 临时任务以同一运行器账号运行，Session 0、UserInteractive=False、SID 一致。7 个已构建测试程序均核验 SHA-256；647 条测试记录与普通测试逐条一致（636 通过、11 忽略），任务退出码 0，临时任务清理成功。以上由工件内 worker-environment、manifest、ordinary/noninteractive-records、worker-status、native-desktop-gate 与 cleanup 记录核验。

Linux 无桌面默认特性普通测试 585 项及 doctests 通过；该结果不替代 Windows 原生证据。未执行发布或创建 Tag；全特性完整 workspace tests 和统一工具链仍属 Q1b。正式稳定版本继续受开发计划与 Release 规范约束。
