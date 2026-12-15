# S2b 原生 WASAPI 采集生命周期与缓冲区合同

本切片在已授权、已准备的会话上实现显式启动、单包轮询、终止与最小 PCM 数据所有权。仍未接入生产录屏、FFmpeg 实时管道或暂停恢复。

- PreparedLoopbackSession 消耗式 start 成为 RunningLoopbackSession；会话绑定原 COM 线程，不能跨线程移动或共享。Stop 消耗会话，显式传播错误；Drop 尝试一次 Stop，释放 capture client、audio client 与 COM apartment。启动失败不返回会话，停止或释放失败不重试。
- 先查询 GetNextPacketSize，再 GetBuffer。空轮询不释放、不补静音；成功非空获取立即建立释放守卫；GetBuffer 失败无释放。采样帧数必须与预告一致，且不超过实际 engine buffer 与一秒 PCM 上限，未知标记和空非静音指针拒绝后不提供数据。
- 静音不访问原生指针；非静音使用已验证格式、帧数做有界 fallible copy。完整复制后 ReleaseBuffer(实际帧数)；拒绝、异常或 panic 时 ReleaseBuffer(0)，即不消费数据。释放失败或校验失败后会话不可继续读取；显式 stop 或 Drop 清理。成功释放后才返回 owned PCM。
- 保留 discontinuity、silent 和 timestamp error flags；错误时间戳不暴露位置。有效设备帧位置和 100 ns QPC 时间仅作为原始观测，不宣称音视频同步。
- 普通回归使用可注入的 mock backend，核对成功、空轮询、静音、不匹配、超界、错误标记、长度失配、Start/Stop/GetBuffer/ReleaseBuffer 失败和 unwind 配对行为。真实 native gate 仅同仓库专用分支的隔离 Windows runner 显式执行：无默认端点记 BLOCKED；有默认端点才执行 Start/Stop，最多约 250 ms 轮询一个包，不注入音频、不持久化样本、不输出设备身份；无包不能标记采集通过。异常仍失败。
- 微软 API 合同：[GetBuffer](https://learn.microsoft.com/en-us/windows/win32/api/audioclient/nf-audioclient-iaudiocaptureclient-getbuffer)、[ReleaseBuffer](https://learn.microsoft.com/en-us/windows/win32/api/audioclient/nf-audioclient-iaudiocaptureclient-releasebuffer)。

后续独立实现有界 PCM transport 与退出取消，暂停恢复和音视频时间轴，最后验收真实硬件及录屏全链路。S2b 保持开放。
