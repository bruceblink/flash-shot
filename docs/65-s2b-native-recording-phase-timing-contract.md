# S2b 原生录制阶段单调时钟观测合同

## 范围

以原生录制工作线程进入 run_session（音频管道对象已创建、开始 prepare 前）的 Rust Instant 为零点，记录 Duration 偏移；报告以整数微秒表达。此零点不是调用方启动时间、设备 QPC、系统墙钟或 FFmpeg PTS。

- 顺序观测：input_prepared（prepare 返回）、child_spawned（spawn 返回）、audio_started（Start 确认）、started_event_sent（事件发送成功）、stop_observed（工作线程读到 stop 标志）、audio_stop_request_returned（停止请求返回，不表示设备停止确认）、audio_join_confirmed（捕获与 pipe worker 都确认 Join）、child_exit_confirmed（FFmpeg 正常退出及所属资源确认释放）、final_progress_observed（最终进度已读取）。
- first_video_progress_observed 为第一次读取到正视频帧计数的时刻，不是实际编码第一帧的发生时刻。允许首次正进度在停止、排空或子进程退出后才被观测。graceful_stop_started 仅当需要调用正常退出时记录；子进程已成功退出则为空。
- progress_at_stop 是工作线程发现停止标志时最近一次 FFmpeg 全局进度快照，允许为空/滞后，不是独立轨道时间戳。
- 只在输出发布并成功 Join 录制工作线程后提供完整回执；失败、进行中和旧录制路径不提供新数据。新增采样不改变原有停止、排空期限、FFmpeg 参数或帧/包数量。

## 验收

- 成功路径观测偏移非递减，允许同一微秒；首次正进度在 Started 事件发送后、最终进度观测前；正常退出调用位于音频 Join 与子进程退出确认之间。覆盖提前进度、晚到进度、自然退出、失败/超时、清理和发布前不可见。
- Schema 4 在原 Schema 3 全部字段基础上加入 phase_timing、ffmpeg_progress_at_stop。Windows 实际媒体夹具等待至少 15 帧才请求停止，因此专项要求首次正进度不晚于停止观测、停止时至少 15 帧且尚无最终进度。此条件不扩展为普通录制的全局门禁。
- 保留原有实际媒体完整解码、PCM/编码轨道回执及失败资源回收验收。单调时间偏移只能定位工作线程等待阶段，不能直接解释 PCM 缺口，也不代表音画同步。

下一切片基于实际观测进一步隔离 FFmpeg 探测、PCM 传输到编码输出及停止处理的差异，保持真实设备、增益、暂停、时钟校准和同步策略未验收。
