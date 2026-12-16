# S2b 原生音频录制进程接入合同

本切片提供显式 Windows API start_native_loopback_recording，复用 RecordingControl、RecordingProcess、Job Object、暂存/发布与独立完成回执。默认 UI、常规无音频、DirectShow、旧 FFmpeg WASAPI 路径不变；不自动枚举、选择或打开端点。

- 调用端显式授权并传入准确 SystemAudio endpoint ID；拒绝 default、空/超长/NUL、其他音源及非零增益。原生 API 禁止暂停/恢复请求；不改变其他录制控制。
- 原生准备与私有管道建立后，按实际 PCM 编码、采样率和声道生成 raw FFmpeg input。要求 FFmpeg 支持精确 demuxer；明确映射 0:v:0 与 1:a:0，H.264/AAC，独立参数传递，不把 endpoint ID 作为 FFmpeg 输入。不等待 FFmpeg progress 才启动采集。
- 子进程成功创建并检查退出后才显式 Start；Start 成功且双方活跃才发 Started。录制中持续轮询两方和进程输出；Stop 前任一方提前退出，即使 child status 0 亦失败。停止后先请求 native Stop，保持子进程读取，并持续处理 stdout/stderr；使用非取消式 poll_join 在 10 秒单调期限内检查双 Join及等量、非空回执，然后才发送 q（若子进程已经正常退出则不再写 q）。必须具有成功子进程退出、末尾 progress=end、非零视频帧、非空暂存文件及已确认资源，才允许原子发布；此处不是音轨解码或音画同步证据。
- 任一失败先取消音频、再回收进程，保留两个 audio worker 句柄直到真实 Join；原生 COM 未返回时 worker 继续保留资源和暂存文件，不发送正常完成回执。RecordingControl 的调用等待期限独立，超时不声称清理。无法确认进程清理时保留 staging；禁止发布。正常排空超过期限永久失败。
- 两个普通 Windows 矩阵必须实际执行七项录制回归及一项非取消式 Join 轮询回归，涵盖参数、授权、暂停增益、启动顺序、提前退出、停止失败、超时和真实 RecordingProcess 的子进程回收（使用合成命令，不打开物理端点）。既有实际 FFmpeg 八组 PCM 和原生命名管道证据仍有效，但不替代此路径的端到端 MP4 验收。
- 后续接入实际合成 FFmpeg 视频/音轨的独立产物门禁，再实现增益、时间轴、暂停恢复与真实设备矩阵；在证据完成前不切换默认 UI 和设备探测路径。
