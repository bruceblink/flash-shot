# S2b Windows PCM 命名管道验收记录

日期：2026-12-15

[PR #36](https://github.com/bruceblink/flash-shot/pull/36) 已验收 squash 合并。

- PR 头 `8d6bd432063a00cd6cec218f14a9740180d6b222`，CI 检出 `36dcbdbb05f377e923963be7e94e88d356937a5f`，合并提交 `2ddf4e6f9ef3719d5c666ac79a07f94aa69215b4`。实际 git fetch 验证合并树、候选树及 CI 检出树一致：`02e75db6c921c1ab00bfad3bcf61b1eca0bb71bf`。
- [Windows CI #49548324196](https://github.com/bruceblink/flash-shot/actions/runs/49548324196) 全部通过。固定 Rust 1.100.1 Windows x64 MSVC：763 项默认、929 项全特性普通测试，11 项未授权拒绝测试和 11 项授权原生桌面测试。七项命名管道新增测试全部实际执行，含四项 Windows 系统管道测试（早/晚连接、逐字节往返、EOF、超时、取消、对端断开及停滞背压）。
- [工件 16885080128](https://github.com/bruceblink/flash-shot/actions/runs/49548324196/artifacts/16885080128)：43218 字节，SHA-256 `ae6f2a0c44fa7d682fcc3ebf6dc117fe1c43dccca978bb12ae358ff414f741bc`，独立下载摘要一致，14 个 ZIP 成员 CRC 正常。
- 固定工具链隔离 26 项测试、Windows 交叉编译、严格 Clippy、项目锁定检查通过。启用已有 windows-sys API 特性，无新依赖、版本或锁文件变化。
- Windows 实际 pipe 字节传输、读端确认后的 EOF 和有限等待通过。正常 finish 仅关闭 server，尚未验证 FFmpeg 在未提前确认接收时的尾部完整和进程退出。真实设备、生产录制、时间轴仍未验收。

下一独立切片：真实 FFmpeg 合成 PCM 命名管道传输，检查尾部完整、退出和失败清理。S2b 保持开放。
