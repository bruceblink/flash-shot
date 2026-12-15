# S2b PCM 队列至 Windows 命名管道与真实 FFmpeg 验收合同

本切片连接已经验收的 owned PCM FIFO 与 Windows 原生单向 named pipe。实际 FFmpeg 验收仅使用合成样本。未打开 WASAPI 端点、接入生产视频录制、改变音量或实现音画时间轴。

- 单消费者拥有接收端及 pipe writer。连接前要求完整 PCM 格式相同；按 FIFO 消费，支持静音数据，拒绝已观察到 discontinuity、timestamp error 的包（尚无时间轴修复策略）。源队列异常、超时、取消或 pipe 写入失败终止整个 stream；失败后不重放已可能部分传输的包。
- 每次连接、等待下一个包和写入操作分别配置大于零且最多 30 秒期限。空队列每 5 ms 检查取消，写入由既有 pipe 合同限制。不是录制总时长上限，也不是硬实时保证。有限的累计包数、帧数及字节数 receipt 只记录 pipe 接受的写入，不表示 FFmpeg 已读取。
- 正常 FIFO finish 排空后关闭 pipe，不调用无界 FlushFileBuffers；独立监督客户端退出并核对完整内容。真实 FFmpeg 合成用例在 Windows MSVC 以实际进程运行，raw PCM 输入直接来自 pipe，stdout 输出到新建证据文件。每种 signed16、signed24、signed32、float32 的单/双声道共八种，48 kHz、41113 帧（首段 20000、静音 4096、尾段 17017），总共 1603407 字节。每例实际编码回原 PCM，要求严格逐字节相等、尾部完整、进程成功退出、Job Object 无活跃进程。未提前通知 reader 数据接收，直接验证真实 EOF。进程提前退出且不连接的负例必须得到超时并释放 pipe 与队列。
- 三项平台无关逻辑回归加入两个既有普通测试门禁；真实 FFmpeg 门禁仅在仓库自身的 acceptance/s2b-ffmpeg-pipe-* PR 运行，复用既有 FFmpeg 探测和 Windows CI job。工件记录实际工具摘要、逐例长度和 SHA-256、明确非物理录制。普通测试不自动启动外部 FFmpeg。
- 后续独立实现生产 worker 的设备生命周期编排、音画时间轴、暂停恢复和物理设备验收；本次不提供完整音频录制功能。

EOF 验收区别于单纯 WriteFile 成功；Windows DisconnectNamedPipe 会丢弃待读数据，FlushFileBuffers 可能等待客户端读取。这里仅关闭 server 并核对实际 FFmpeg 输出，不把写入 receipt 当作读取 receipt。参考：[DisconnectNamedPipe](https://learn.microsoft.com/en-us/windows/win32/api/namedpipeapi/nf-namedpipeapi-disconnectnamedpipe)、[FlushFileBuffers](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-flushfilebuffers)。
