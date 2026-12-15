# S2b 无音频录制矩阵原生验收记录

日期：2026-12-15

## 结论和范围

[PR #28](https://github.com/bruceblink/flash-shot/pull/28) 已验收并 squash 合并。此次是 S2b 第一独立切片：在隔离 GitHub-hosted Windows 交互桌面使用实际生产录制工作线程执行 Display、Region、Window 的无音频录制。未打开音频设备；不宣称真实麦克风、系统声音、增益、音画连续性、完整 Record UI 或高 DPI、多屏验收完成。S2b 保持开放，后续真实设备证据仍为必需。

## 源码与工具

- 已验收 PR 头：`a6d055c50b6a261901cce5db902a111f70485eaa`；CI 检出合并提交 `3bba46847a9bc7bb909acd5b0db7592074d40299`。
- 主线源码合并提交：`b0ef69e8635c5c2865a5ef2029de49fe5d3b8bef`。CI 检出树、隔离候选树和合并树均为 `c42354218c38e147e5f53eacd1c08d5af5adf289`。远端临时分支已不存在。
- [Windows CI #49463987954](https://github.com/bruceblink/flash-shot/actions/runs/49463987954)：success。Windows 10.0.26100.0、MSVC x64、固定 Rust 1.100.1，FFmpeg 9.1 essentials。默认普通测试 725 项、全特性普通测试 886 项，全部通过；11 项未授权拒绝及 11 项显式授权原生测试如期通过。格式、锁定检查、Clippy、Release EXE 构建和发布脚本测试通过。
- 真实 FFmpeg 支持查询生产入口通过，无设备打开。FFmpeg SHA-256 `ed8f66cb877087a96f5bbb40a2944f0e764f2ad8870d5cb647360d912e62bc07`，FFprobe `df0199f606faa88e9ad192732a7c3987acfb647663534c297772e17730611a08`，EXE `575472fabb636dc2a5cb5992a98e3871128d42afb189c1f8b337aa93d9563cb0`。会话 ID 2，唯一主显示器 1024×768，夹具 96 DPI。
- 工件 ID [16844133455](https://github.com/bruceblink/flash-shot/actions/runs/49463987954/artifacts/16844133455)，297466 字节，SHA-256 `f3e0b235f049ea6d011e5d4b9b5f8405b35549a3a6008ab38d365f62effdce3e`；下载后摘要一致，全部 70 个 ZIP 成员 CRC 正常。独立 Linux FFmpeg/FFprobe 7.1.6 再次核对产物各自摘要、全流、时长及完整解码。

## 实际产物

- Display：1024×768，2.533333 秒，32 帧，164558 字节，SHA-256 `5038e8cbde1fbd4405c0177b9b22f09c7eff57cf03e23ef13fdd3de37f6114cd`。
- Region：物理矩形 (192,204)-(832,564)，640×360，2.333333 秒，29 帧，62403 字节，SHA-256 `7abe593d10605fa6f7d2683715297f3ce11cd14b302d9d86444a4e57e401789e`。
- Window：拥有唯一标题的本次夹具矩形 (100,100)-(500,400)，400×300，2.666667 秒，35 帧，3433 字节，SHA-256 `9f4a1063f70df7908344200663f4dd420600cdb1b90adaa521be29a1d1d7c7d6`。

各产物仅有一个 H.264 视频流，音轨为零，容器为 MP4；正时长、正进度、真实 pause/resume、独立 Published 完成凭据与 worker join、各进程自然退出 0、无 staging、无新的同会话 FFmpeg/FFprobe 进程残留、夹具自然关闭均通过。记录的真实视频可完整解码，不等同于逐帧像素或音画同步验证。合成 H.264+AAC 负例实际含音轨，独立静音验收器明确拒绝；生产全流 JSON 解析回归也拒绝附加音轨、未知流和多视频流。

本切片仅在同仓库 acceptance/s2b-silent- 专项 PR 中启用真实 capture。普通 CI、Release 及历史质量门禁保留。没有创建 Tag 或 Release。
