# S2b PCM FIFO 与 Windows FFmpeg 命名管道验收记录

日期：2026-12-15

[PR #37](https://github.com/bruceblink/flash-shot/pull/37) 已验收 squash 合并。

- PR 头 `d5671d697ed7daa3bb771cf0e1b315e4b46ca824`，CI 检出 `38b757727c9357bb2634781feac6849c811f9063`，合并提交 `97742a3967af21084f6af8cc4576a44e31b3520a`。实际 Git 树、候选树及 CI 树均为 `8da2a25e8099d3012b50ac292c58110e2b6444bd`。
- [Windows CI #49553995479](https://github.com/bruceblink/flash-shot/actions/runs/49553995479) 全部通过。固定 Rust 1.100.1 Windows x64 MSVC：767 项默认、933 项全特性普通测试；11 项未授权拒绝、11 项授权原生桌面测试。三项新增逻辑测试在两矩阵实际执行；专项真实 FFmpeg 测试单独执行。
- [工件 16887045590](https://github.com/bruceblink/flash-shot/actions/runs/49553995479/artifacts/16887045590)：131801 字节，SHA-256 `cd657f628a3f1a6b28d1f6b0f600c476fb1bed9d0be8a8566e23ef2b47424bd0`，独立下载摘要一致，37 个 ZIP 成员 CRC 正常。
- 实际 FFmpeg 9.1 essentials build，工具 SHA-256 `ed8f66cb877087a96f5bbb40a2944f0e764f2ad8870d5cb647360d912e62bc07`。八种 48 kHz PCM 组合（s16le、s24le、s32le、f32le × 单/双声道），每例 41113 帧，累计 1603407 字节；实际 Windows 命名管道至 FFmpeg 输出的全部 16 个 raw 工件逐字节和 SHA-256 独立核对一致，与 Linux POSIX FIFO 补充证据相同。尾部数据完整、FFmpeg 正常退出、Job Object 无活跃进程。实际提前退出且未连接的负例正确拒绝并回收。
- 本次无物理设备、未接入生产录制、未实现时间轴、增益或暂停继续。不能用合成数据代替真实音轨验收。

下一独立切片：原生录制采集 Worker 在线程内准备、显式启动、停止、取消和有界 FIFO 交付，保留出错不发布的边界。随后接入生产录制 Worker、音视频时间轴、暂停恢复及实际设备。S2b 保持开放。
