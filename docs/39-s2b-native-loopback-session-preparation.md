# S2b 原生 WASAPI Loopback 会话准备

本切片仅在显式授权并指定精确端点身份后创建 shared-mode loopback 会话。不调用 Start、GetBuffer、ReleaseBuffer，不启动采集或打开生产录屏。

- 拒绝未授权、空身份、内嵌 NUL 和超出 4096 UTF-16 单元的身份；无自动替换端点，不回退到麦克风。
- 在专用 COM MTA 线程解析端点、验证 eRender 与 DEVICE_STATE_ACTIVE、激活 IAudioClient；GetMixFormat 的 task allocator 所有权由 RAII 守卫管理，按字节读取 packed 头，仅允许 0/22 扩展，交给已验收 PCM parser。
- 使用 shared-mode AUDCLNT_STREAMFLAGS_LOOPBACK，100 ms 请求缓冲、period=0；实际引擎缓冲帧数限制为 1 至一秒样本数。获取 IAudioCaptureClient，不启动流。会话不能跨线程移动/共享；按 capture client、audio client、COM apartment 的顺序释放。
- 普通测试不访问设备；原生 SDK task allocation 测试验证 null、有效格式以及不受支持的扩展。专项 CI 仅在同仓库验收分支和隔离 Windows runner 显式执行；没有默认端点时记录 BLOCKED，不声称初始化通过；有端点则必须完成真实准备，错误不可吞掉。

后续切片分别实现 Start/Stop、配对 GetBuffer/ReleaseBuffer、异常/取消及时间戳、安全有界传输。实际硬件采集、音画同步和生产录屏仍未验收。
