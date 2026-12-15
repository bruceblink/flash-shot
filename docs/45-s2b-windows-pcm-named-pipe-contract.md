# S2b Windows 单向 PCM 命名管道合同

本切片提供单实例本地 Windows 命名管道 server，向同一用户的一个客户端传输已拥有所有权的 PCM 样本。未打开音频设备、启动 FFmpeg 或修改生产录制路径。

- 随机 128 bit 路径、首实例创建、拒绝远端客户端、仅进程 token user 的受保护 DACL、不可继承句柄。该路径不是针对同用户恶意程序的认证机制。接口不接受任意外部路径，不复用旧实例。
- Server 使用同步 PIPE_NOWAIT；不是 Windows overlapped I/O 或异步运行时。连接以 ERROR_PIPE_CONNECTED 确认，非零结果仅代表可监听；空等待、暂时无缓冲空间使用最长 5 ms 的轮询间隔。每次操作有调用者指定的正数且不超过 30 s 的单调时钟期限，取消标志在轮询和写入之间检查。这些是应用级等待上限，不保证操作系统调度的硬实时延迟。
- PCM 格式、帧数和字节长度在写入前验证；逐字节推进最多 16 KiB 的 WriteFile 调用，部分写入不能按帧取整或重试已发送的前缀。零字节写入等待下游容量。取消、超时或写入错误关闭 server；此前可能已经写入部分数据，失败后不能重试整包。格式或超时参数无效在 I/O 之前拒绝。
- 正常 finish 仅关闭仍有效的 server handle，不调用可能无界阻塞的 FlushFileBuffers；写入成功不是客户端已经读取或解码的证明。客户端字节接收及 EOF 由测试独立核验，后续 FFmpeg 集成必须验证尾部完整和进程退出，不能据此提前认定音轨完整。
- 3 项平台无关逻辑测试和 4 项 Windows 实际命名管道测试加入现有两组普通测试门禁；仅本地合成数据、无需桌面或设备授权。实测读取端先确认准确字节，再关闭 server，单独验证 EOF。覆盖早/晚连接、连接超时、取消、对端断开、停滞背压及异常关闭。

下一切片：独立进程监督和真实 FFmpeg 合成 PCM 管道往返，验证可控退出、尾部完整和失败回收；真实音频设备与音视频时间轴继续开放。

Win32 API 语义参考：[ConnectNamedPipe](https://learn.microsoft.com/en-us/windows/win32/api/namedpipeapi/nf-namedpipeapi-connectnamedpipe)、[Named Pipe Type, Read, and Wait Modes](https://learn.microsoft.com/en-us/windows/win32/ipc/named-pipe-type-read-and-wait-modes)。
