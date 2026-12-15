# S2b 真实音频设备预检验收记录

日期：2026-12-15

## 结论

[PR #29](https://github.com/bruceblink/flash-shot/pull/29) 的只读设备预检切片已经验收并 squash 合并。S2b 真实录制仍未验收，不进入 S2c。

## 证据

- PR 头 `3f0b290b2a8a9c6b125d1db61bbe7411a749fced`；CI 检出 `9b0ec1cb2e4d6f144d4a79468d8ccb119a2176a4`；合并提交 `64816c278cb119846c9e556c3b826cd6cd3f9644`。三者候选源码树 `79e597702f47199c7df55a89866dd722f83c891b` 与本地树一致；远端临时分支已删除。
- [Windows CI #49466970146](https://github.com/bruceblink/flash-shot/actions/runs/49466970146) 全部通过：固定 Rust 1.100.1、Windows x64 MSVC；728 项默认、889 项全特性普通测试、11 项未授权拒绝与 11 项授权桌面测试，新增两项 DirectShow 解析回归在两组执行。格式、锁定检查、Clippy、发布脚本通过。
- [工件 16846005476](https://github.com/bruceblink/flash-shot/actions/runs/49466970146/artifacts/16846005476)：43786 字节，SHA-256 `5bc89bbe458139f1720f25728e1d960f393d3ba2c8d542a62f95d6232b9af623`，下载后摘要及 21 项 ZIP 成员 CRC 均正常。真实支持门禁、原生门禁和预检门禁 PASS。
- FFmpeg 9.1 essentials，SHA-256 `ed8f66cb877087a96f5bbb40a2944f0e764f2ad8870d5cb647360d912e62bc07`。生产有界发现入口报告 381 种输入格式/设备，实际 Windows 桌面能力存在。

## 实际设备观察

- `dshow_supported=true`，`microphone_candidates=[]`，`microphone_status=no_candidate_listed`。原始诊断：`Could not enumerate audio only devices (or none found).`。这不能区分枚举失败与目标机器没有可用麦克风，不宣称所有 Windows 主机均无设备。
- `wasapi_supported=false`，`system_audio_candidates=[]`，`system_audio_status=backend_unsupported`。该安装构建没有 WASAPI 输入；不以默认端点或虚拟设备冒充系统声音已录制。
- `capture_performed=false`、`capture_verified=false`、`probe_cleanup_confirmed=true`。实际音频 capture 不在本次授权范围，无合成音频替代。
- 实际错误日志采用 `[in#0 @ …]` 前缀；没有实际设备名称行，不能以此次结果证明所有现代 DirectShow 设备名称格式均正确。后续补强该输入上下文的带类型候选识别并保留测试。

本地固定 Rust 1.100.1 `cargo check --locked --offline -p flash-shot` 1m04s 通过（保留既有 Linux 警告），隔离 Rust 1.99.1 录屏 74 项回归和 Windows 交叉目标严格 Clippy 通过，非原生运行证据。

下一切片：提供仅限操作员主动授权的物理设备采集验收入口，以及全流音轨/解码验收器；独立验证工具不得伪造物理硬件证据。实际麦克风、系统声音、增益及音画连续性仍待具备设备与后端支持的隔离 Windows 环境。
