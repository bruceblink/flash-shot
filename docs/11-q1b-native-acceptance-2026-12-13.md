# Q1b Windows 原生验收记录（2026-12-13）

- [PR #7](https://github.com/bruceblink/flash-shot/pull/7)，最终候选 3d69967349369c98dee8b46d79599503205fd136。
- 合并提交：77455ada35f08c55e32497fd4522339b1bf1b08e；验收与合并树：a8298f65d1416e61b5a47eb4a75d965be36592fa；验收分支已删除。
- [CI #49094294257](https://github.com/bruceblink/flash-shot/actions/runs/49094294257)，实际 checkout e9b6c9ed267ffff3ce06cb5a4a078c489437201e，成功。
- [工件 16669131024](https://github.com/bruceblink/flash-shot/actions/runs/49094294257/artifacts/16669131024)，59107 字节，SHA-256 fb1017112e4ca0da2dfb14ee4bb4de21ad477c4e1642192cbf48a5c430d82b86；23 个 ZIP 成员 CRC 通过。
- [合并后 main CI #49100769838](https://github.com/bruceblink/flash-shot/actions/runs/49100769838) 归档时尚未结束。

## 环境、门禁和结果

Windows NT 10.0.26100.0，Rust 1.100.1 x86_64-pc-windows-msvc，MSVC 14.52.37025，SDK 10.0.26100.0。Rustfmt、locked 全工作区全目标全特性 check、严格 Clippy 通过。普通默认特性测试 636 项通过，全特性 785 项通过，两组各忽略已隔离的 11 项桌面测试。所有 11 项未授权保护拒绝，11 项显式授权桌面测试通过。无 dev-tools 的 Release EXE 实际构建通过（8 分 45 秒）。Tag 版本匹配、版本不匹配及 13 个非法格式用例通过；安装器/语言/便携包/清单/下载校验脚本及 20 项 Python 发布相关测试通过。Linux 锁定 Rust 1.100.1 的无桌面默认测试 585 项及 doctests 通过。

首轮 [CI #49092290232](https://github.com/bruceblink/flash-shot/actions/runs/49092290232) 的 Tag 负例数组因 PowerShell 运算优先级将正常 Tag 与换行拆开；本地复现后修复测试数据，生产验证逻辑未变，第二轮完整 CI 通过。

Q1b 关闭的是工具链、构建、普通/原生质量及发布脚本验收，不是实际发布。未创建 Tag、镜像或 Release，未改变签名配置。正式发布仍受 Release 规范及功能收敛门禁约束。
