# S2b PCM 时间轴观测验收（2026-12-16）

- PR [#43](https://github.com/bruceblink/flash-shot/pull/43)，候选提交 `2dd086a4f66890d2142a52f4771ae0db452aa2aa`。
- Windows CI [49735516147](https://github.com/bruceblink/flash-shot/actions/runs/49735516147)，全部步骤通过；默认功能 794 项、全功能 962 项正常测试通过。两个矩阵各包含 4 项新增 PCM 时间轴回归。
- 实际合成媒体工件 16970388523：ZIP SHA-256 `18d8d4ea13eb7c13f23d8c88ca49e532703535ce7f8e2475a9a75754e2915f36`。独立复验 ZIP、媒体及 PCM 摘要，并完整解码。H.264 160×120 视频时长 6.066667 秒，AAC 48 kHz 单声道音频时长 3.498667 秒；解码 PCM 167936 个采样、RMS 6936.455、峰值 9299。
- Rebase 合并主线提交 `45c353dfc7570a5b640ec635f7e2d582e3e3d8a7`，代码树 `8cd065f468553c3f43fcfcb0d1c1d026ac2af709` 与候选一致。

仅验收 FIFO 已接受 PCM 的观测数据与非回归。约 2.568 秒的音视频时长差仍存在，不意味着起始对齐，也不代表音画同步已验证。未采集物理设备；增益与暂停、同步策略仍未验收。
