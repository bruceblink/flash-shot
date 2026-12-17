# S2c 原生音频读取失败与重试验收记录（2026-12-17）

- [PR #51](https://github.com/bruceblink/flash-shot/pull/51) 已通过 Rebase 合并。验收 head `d4500ead0f255c09132b42c6fea735bd40f0a968`，合并主线 `ffa391563583cbc4ebcdca50134bc2d266293ea1`，CI 与合并树均为 `3adccfb3ada5753f7075871e32fb72dba090e04e`。
- [Windows CI #50032990371](https://github.com/bruceblink/flash-shot/actions/runs/50032990371) 成功：默认 801 项、全特性 975 项普通测试、11 项授权原生桌面测试通过；fmt/check/clippy 成功。
- 独立下载工件 17106162568，SHA-256 `12d11a176a6b1bd2f8afeabebde32031d8a66e951dd3acf454224a84b83c5f64` 与 GitHub 一致，ZIP CRC 通过。见 [最终审计评论](https://github.com/bruceblink/flash-shot/pull/51#issuecomment-7803661231)。

合成 PCM 与实际 FFmpeg 在第 15 个编码视频帧后注入读取错误；23 ms 内确认 Abandoned、Worker join、资源释放、staging 删除。无目标文件或成功回执，只发送一次 Failed；保留无关文件。

同路径使用正常合成源重试：106 个 PCM packet、50880 帧、101760 字节。AAC 1.06 秒、H.264 1.0 秒，实际完整解码通过；独立 Linux FFmpeg 解码含末端填充 51200 帧，按准确音轨时长裁剪为 50880 帧。媒体 SHA-256 `ebfe918a26dd3bfa85474e33f52d115fcd2f833ac832cf18f8d3c9efd8719a28`，FFmpeg/FFprobe 摘要与 S2b 基线一致。

该测试只证明合成读取故障路径；物理端点失效或拔出、真实音画同步、增益、暂停恢复及 UI 路径未验收。
