# S2c 原生音频 Start 失败与重试验收记录（2026-12-17）

- PR #53 通过 Rebase 合并。验收 head 为 `fcaa76f9c54f6f8114384c4672b7fe6a34c2561f`，合并提交为 `196e406235e96bacb14d6d1391d550678794ff2b`。
- Hosted Windows CI 运行 #50066591062 成功。CI 检出合并树为 `31d1a658c7b08def908ea41f68d51dbf08fc57f3`，源码树为 `edfcbb004d2d9fdef3cdc56eb7ebb0f6b41de429`。使用 Windows Server 2025、Rust 1.100.1、MSVC 14.52.37025 和 Windows SDK 10.0.26100.0。
- 原生质量步骤执行 801 项默认测试、976 项全特性测试和 11 项显式授权原生测试。S2b 原生媒体、S2c 读取失败、不可用端点和本切片 Start 失败专项均执行精确测试并通过。
- 本切片日志标记为 `S2C_NATIVE_START_FAILURE_RETRY_PASS synthetic=true failed_after_spawn=true cleanup=true retry=true physical_capture=false`。测试确认合成 PCM 在实际命名管道准备、受跟踪 FFmpeg 创建和存活检查后，PreparedSource::start 返回原始错误。
- 失败回执为 `Abandoned`。错误保留 `synthetic injected PCM start failure`。Worker、FFmpeg 子进程和音频资源完成回收，staging 删除，无目标文件、成功回执或原生音频证据。事件队列只有一次 `Failed`。
- 健康合成源在相同目标路径重试成功。输出为实际 FFmpeg 生成的 H.264 160×120 与 AAC 48 kHz 单声道媒体。测试确认视频进度、正常 EOF、唯一 `Finished`、PCM 帧/字节关系、轨道时长边界、完整解码和 staging 清理。
- CI 上传工件 `native-windows-validation`，工件 ID 为 17123771574，大小为 226181 字节，GitHub 报告的 SHA-256 为 `315696a26f1cdbcf80d1bbf09101ccdc81cb18f5ce5b043e41b18eb17819262d`。独立下载返回同一工件身份和摘要。
- 该证据验证合成 Start 失败后的 Worker、进程、命名管道和临时目录清理，以及同路径重试。它不证明物理 WASAPI Start 失败、设备拔出、真实音画同步、增益、暂停恢复或默认 UI 录制路径。

