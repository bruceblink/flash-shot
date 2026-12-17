# S2c 已有目标文件的原生音频 Start 失败保护验收记录（2026-12-17）

- PR #55 通过 Rebase 合并。验收 head 为 `5a4727bfbe7c2de917e4369d21f34a5860d14f9b`，合并提交为 `646f7b0635aa7f4c87b9029726b072da7220553f`。
- Hosted Windows CI 运行 #50106623474 成功。CI 检出合并树为 `dc37b1e02334384cb986d551808aaf7560bae217`，源码树为 `8542c26509b8b1425b2e461f4cb2a21705d5f7f8`。使用 Windows Server 2025、Rust 1.100.1、MSVC 14.52.37025 和 Windows SDK 10.0.26100.0。
- 原生质量步骤执行 801 项默认测试、976 项全特性测试和 11 项显式授权原生测试。S2b 原生媒体、S2c 读取失败、不可用端点和 Start 失败专项均执行精确测试并通过。
- 本切片保留实际命名管道准备、受跟踪 FFmpeg 创建和存活检查后的 PreparedSource::start 注入。不存在目标路径仍验证失败回执、staging 删除、Worker/子进程/音频资源回收和单一 Failed 事件。
- 新增已有目标路径：目标文件预先写入 `pre-existing destination bytes`，Start 失败后字节完全不变，staging 删除，Worker/子进程和音频资源回收，事件队列仍只有一次 Failed。失败路径没有成功回执或原生音频证据。
- 健康合成源随后仍可在同一测试根目录完成实际 FFmpeg H.264 160×120 与 AAC 48 kHz 单声道录制。视频进度、正常 EOF、唯一 Finished、PCM 帧/字节关系、编码轨道时长边界、完整解码和临时目录清理均通过。
- CI 上传工件 `native-windows-validation`，工件 ID 为 17142185084，大小为 242244 字节，GitHub 报告的 SHA-256 为 `d017b9e77c2fc07b971657462035478d92366fb969a670f01b7bb51de57cb824`。独立回读的工件元数据与日志摘要一致。
- 该证据只验证合成 PCM Start 失败时对已有和不存在目标文件的保护、回收及重试。它不证明物理 WASAPI Start 失败、设备拔出、真实音画同步、增益、暂停恢复或默认 UI 录制路径。

