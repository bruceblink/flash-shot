# S2b 原生 WASAPI 采集生命周期验收记录

日期：2026-12-15

[PR #34](https://github.com/bruceblink/flash-shot/pull/34) 已验收 squash 合并，临时分支已删除。

- PR 头 `acf9b634bc888052fdcac3e584b6afbeaec5dd1c`，CI 检出 `ac8de264802be555aaf1e8e633204357ebf4d199`，合并提交 `50af62e8a2c614e6f7c7a5b982b8c8d163065a75`。CI 源码树 `2e31fc49b6cbc3971eb86e53bd87b8bf4a612563` 与候选树一致；合并六个变更文件 Git blob SHA 与 PR 头一致，主线此前无并行变更。
- [Windows CI #49533826508](https://github.com/bruceblink/flash-shot/actions/runs/49533826508) 全部通过。固定 Rust 1.100.1 Windows x64 MSVC：748 项默认、914 项全特性普通测试，11 项未授权拒绝及 11 项授权原生桌面测试。六项新增确定性生命周期测试在两组普通运行中执行。
- [工件 16875503153](https://github.com/bruceblink/flash-shot/actions/runs/49533826508/artifacts/16875503153)：42522 字节，SHA-256 `03d3e4685719d857e9422d0dac878300c0297f4502410def40206bec44310612`；独立下载摘要一致，16 个 ZIP 成员 CRC 正常。
- 专项测试实际观察 active_count=0、no_default=true、capture_started=false；门禁报告 BLOCKED: no default render endpoint; capture lifecycle and packets not verified。真实 Start/Stop、GetBuffer/ReleaseBuffer 仍待硬件验证，不声称采集或音画连续性通过。
- 固定 Rust 1.100.1 的 8 项会话及生命周期、4 项 PCM 回归测试与 Windows 目标交叉检查通过，Rust 1.99.1 交叉严格 Clippy 与项目锁定应用检查通过；无依赖或锁文件变更。

下一独立切片：有界 PCM 进程内传输、格式一致性、背压、正常关闭和异常取消，再实现 Windows named pipe/FFmpeg 实际传输、时间轴和暂停恢复。S2b 保持开放。
