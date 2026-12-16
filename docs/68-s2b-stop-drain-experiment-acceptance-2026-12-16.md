# S2b FFmpeg 停止与排空对照实验验收（2026-12-16）

- PR [#47](https://github.com/bruceblink/flash-shot/pull/47)，候选提交 `07c77b0fd984d4002556588f9b54249d2184a9b9`。
- Windows CI [49759773674](https://github.com/bruceblink/flash-shot/actions/runs/49759773674)，全部步骤通过；798 默认、971 全特性普通、11 未授权负向/11 授权正向及 3 项 Python 回归符合预期。
- 原生工件 16980917894 ZIP SHA-256 `a1118d5d44317bf3a72f8de935824b5451e21439a5c95aeba7d6f8a333f1e38b`；TCP 对照工件 16980322401 ZIP SHA-256 `e0ca64a0f26c7b7a235b1ac04c7c82f29bfb8a2c22f7202878db48b62f37bb02`。CRC、三个 MP4 摘要、独立 FFprobe 时间基/轨道时长、完整解码、原生 PCM 指标、Schema 4 偏移和差值以及 FFmpeg 输入统计复验通过。
- Windows FFmpeg 9.1 TCP 自然 EOF：393600 字节全部读入、音轨 196800 帧（4.1 秒）。发送端 EOF 后立即 q：FFmpeg 确认 q，读入 237568 字节、解码输入/编码音轨 114688 帧（2.389333 秒），缺失 82112 帧（1.710667 秒）。Linux 7.1 本地复解 EOF AAC 得 197632 样本（Windows 196800），比报告多 832 个 AAC 边界样本，但轨道时长一致；不可混同解码缓冲与轨道有效时长。
- 同次原生媒体：PCM 197760 帧（4.12 秒），AAC 167936 帧（3.498667 秒），差 0.621333 秒；H.264 6.133333 秒。
- 验收评注 [7765756356](https://github.com/bruceblink/flash-shot/pull/47#issuecomment-7765756356)。候选与 CI 合并提交无文件差异；Rebase 主线 `deddf77a5c8dc188c7ce4c05aecd60b17b80db4a` 的提交 diff 与候选完全一致。

结论仅限受控 TCP 对照：发送端 EOF 后立即 q 可截断 FFmpeg 尚未消费的 PCM。实际 Windows 命名管道的关闭、输入排空及生产录制停止策略仍需独立验证。
