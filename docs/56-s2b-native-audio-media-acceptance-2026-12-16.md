# S2b 合成音视频原生专项验收记录（2026-12-16）

- [PR #41](https://github.com/bruceblink/flash-shot/pull/41) 已 Squash 合并至 main 8922eacd54942bf7e45b2122deea94aa9eed69ee，合并树 d63856f3e7abd6ce2c74be0b2ef8ca1722f38daf 与 CI 检出 ba1a2e82c75699df17c693acb68f41521cd78415 一致。
- 第一次 [CI #49682661990](https://github.com/bruceblink/flash-shot/actions/runs/49682661990) 专项输入错误。移除 FFmpeg 9.1 已不支持的输入参数 thread_queue_size，保留有界 native FIFO 与回收门禁。
- [最终 CI #49684238110](https://github.com/bruceblink/flash-shot/actions/runs/49684238110)：789 默认、956 全特性普通测试、11 授权原生桌面测试；实际 FFmpeg 9.1 H.264 160×120 5.6s / AAC 48000Hz 单声道 2.730667s，131072 PCM 样本 RMS 6936.830620827487，峰值 9299；完整双流解码通过。无效 filter 负例正确失败，确认资源回收、Join 与暂存文件清理。
- 工件 16947916210，SHA-256 93a728b75955c5995ed399353c5e6aad83076988304c0399dc5fa48f112e73dd，24 项 CRC、媒体与 PCM 摘要一致。独立 FFprobe、解码及 PCM 统计与报告吻合。
- [验收评注](https://github.com/bruceblink/flash-shot/pull/41#issuecomment-7755490962)。未验收真实音频设备、音画同步、增益、暂停恢复或默认 UI 路径。
