# S2b PCM 格式、数据包与 FFmpeg 验收记录

日期：2026-12-15

[PR #32](https://github.com/bruceblink/flash-shot/pull/32) 已验收 squash 合并，临时分支已删除。

- PR 头 `30211f4959874ffc557b18cef462cdc451d22d47`，CI 检出 `052b6f9c242e6f36a301ddf838a13bb873c7e263`，合并提交 `591f03bbb246fd6ca38743ad9cf0c5db338a2d84`。CI 源码树 `cf7346fabc1d6d5b0f5519a85e113013aca099ef` 与候选树一致；合并提交的六个变更文件的 Git blob SHA 均与 PR 头一致，主线此前无并行变更。
- [Windows CI #49481227993](https://github.com/bruceblink/flash-shot/actions/runs/49481227993) 全部通过。固定 Rust 1.100.1 Windows x64 MSVC：737 项默认、903 项全特性普通测试，11 项授权原生桌面测试；未授权门禁、锁定检查、格式、Clippy 及发布脚本通过。实际 FFmpeg 专项 1 项覆盖 8 组 PCM 往返，Windows SDK 布局测试在普通测试中执行。
- [工件 16851209259](https://github.com/bruceblink/flash-shot/actions/runs/49481227993/artifacts/16851209259)：50039 字节，SHA-256 `2e93dbaa1d141fa5996d8192869ec025a1450cfe829e8b04a1298b296cb45e6d`；独立下载摘要一致，45 个 ZIP 成员 CRC 正常。独立重建八组原始样本，核对 raw/WAV/roundtrip SHA-256、声道、采样率、编码、帧数、静音段和时长；实际 FFprobe 与 FFmpeg 再解码逐字节一致。
- 合成数据报告 `raw_pcm_verified=true`、`physical_capture_performed=false`、`native_loopback_verified=false`、`live_transport_verified=false`。本阶段不验证音频硬件、实时音画同步、增益或生产录屏。

下一独立切片：原生 WASAPI 会话的显式授权、COM 生命周期、GetMixFormat 所有权、shared-mode loopback 初始化与 GetBuffer/ReleaseBuffer 成对释放，保留实际设备缺失阻塞。此后才接入有界传输和时间轴；S2b 继续开放。
