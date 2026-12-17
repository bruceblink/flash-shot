# S2b 音频 EOF 驱动停止候选验收记录（2026-12-17）

- [PR #49](https://github.com/bruceblink/flash-shot/pull/49) 已于 2026-12-17 07:34（UTC+8）合并。验收 head 784bf45ae43412cbe55aa19d2a38352fb86f64bc；合并主线 344ea3313160048e6832b8aa4a89af9b180b4ee4。
- [Windows CI 49912811620](https://github.com/bruceblink/flash-shot/actions/runs/49912811620) 为成功；原生质量检查、Python 验证、原生命名管道三臂实验均成功。根据 [PR 最终验收评论](https://github.com/bruceblink/flash-shot/pull/49#issuecomment-7789337522)，默认 799、全特性 972 项测试无失败，实际媒体工件及两个 ZIP SHA-256 已独立核对。本轮回读 GitHub 状态与该记录，未重复下载旧工件。

| 三臂 | 编码有效音频样本 |
| --- | ---: |
| 有限视频 + 自然 EOF | 196800 |
| 有限视频 + 立即 q | 167936 |
| 无限视频 + zerolatency + shortest + 自然 EOF | 196800 |

立即 q 损失 28864 样本（约 0.601333 秒）。第三臂完整读取 393600 字节、196800 样本；AAC 4.1 秒，H.264 视频 4.066667 秒，正常退出 4.138 秒；writer 关闭后 20 ms，未发送 q，B 帧数为零。证据仅适用于原生命名管道固定合成源，未验证真实设备、物理采集、设备时钟、同步或增益。生产停止策略仍须独立验收。
