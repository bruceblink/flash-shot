# S2c FFmpeg 创建失败与重试验收记录（2026-12-17）

- PR #57 通过 Rebase 合并。验收 head 为 `132129804532f5c9e9b41de18257c81098b2f4f7`，合并提交为 `40b306e19e4d6caa09cfe17a869764507f2311cf`。
- Hosted Windows CI 运行 #50123161663 成功。CI 使用 Windows Server 2025、Rust 1.100.1、MSVC 14.52.37025 和 Windows SDK 10.0.26100.0。原生质量步骤和相关发布回归均成功。
- S2b 原生媒体、S2c 读取失败、不可用端点和本切片均执行精确测试并通过。新增日志标记为 `S2C_NATIVE_FFMPEG_SPAWN_FAILURE_RETRY_PASS synthetic=true pipe_prepared=true child_created=false cleanup=true retry=true physical_capture=false`。
- 测试通过生产音频管道准备得到的真实 named pipe 输入构建生产 FFmpeg 命令，再把可执行文件替换为确定不存在的路径。测试确认进程创建失败发生在 pipe 准备之后，未创建子进程。
- 不存在目标路径的失败回执为 `Abandoned`。staging、Worker、命名管道和音频资源完成清理，目标文件不存在，事件队列只有一次 Failed，无成功回执或原生音频证据。
- 已有目标路径同时验证原始字节 `pre-existing destination bytes` 保持不变。健康的真实 FFmpeg 合成源随后在不存在的目标路径重试成功，输出通过视频进度、H.264 160×120、AAC 48 kHz 单声道、完整解码、唯一 Finished 和临时目录清理检查。
- CI 上传工件 `native-windows-validation`，工件 ID 为 17149222901，大小为 207640 字节，GitHub 报告的 SHA-256 为 `aaad81f056179c6eb332f7abf59f0d59c9b926af67e3d7e25b10fe899ee8660e`。独立回读的工件元数据与日志摘要一致。
- 该证据只覆盖合成 PCM、真实 FFmpeg 创建失败、目标保护、资源清理和重试。它不证明物理 WASAPI、设备拔出、真实音画同步、增益、暂停恢复或默认 UI 录制路径。

