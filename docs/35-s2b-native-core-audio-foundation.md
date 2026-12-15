# S2b 原生 Windows 系统音频基础

## 动机与范围

PR #29 的实际 FFmpeg 9.1 essentials 安装没有 WASAPI 输入。此事实只适用于该构建，不能据此宣称整个平台不支持原生 WASAPI。不能在没有可证实后端或设备的情况下伪造系统音频候选、音轨或成功状态。

本切片提供 Windows Core Audio active render endpoints 的只读发现接口，使用已锁定的 Windows Rust 绑定，不打开、初始化或启动音频客户端，不变更现有录制输入选择。默认端点采用 eMultimedia role；ID 为操作系统返回的不透明确切字符串，不等同于可见名称。结果按 ID 稳定排序，拒绝空身份、重复身份、过量清单和不在 active inventory 的默认身份。如果没有默认端点，API 仅在收到明确 ERROR_NOT_FOUND 时报告 None；其他 COM 错误不得被转换为空清单。端点热插拔可能发生于枚举期间或之后，此接口不是原子硬件快照，遇到可观察的不一致时拒绝并要求重试。接口需要后台线程调用，COM RPC 不提供本切片的硬实时或可取消保证。仅查询 active render metadata，不收集声音。

同仓库专项 PR 上的 Windows CI 运行实际 IMMDeviceEnumerator 并归档真实 ID 与默认 role，明确 capture_performed=false、capture_verified=false、native_loopback_verified=false。空清单/无默认端点是实际观察，不是 loopback 验收通过。普通测试不调用设备接口。

## 后续独立切片

1. 在具备实际 render endpoint 且操作员授权的 Windows 环境验证 WASAPI shared-mode loopback 的格式、缓冲区、静音包和停止释放。该步骤必须明确真实端点、实际采集条件及失败行为。
2. 建立 PCM 传输边界。优先评估本次独占的有界 Windows named pipe 与 FFmpeg raw PCM 输入，不复用 FFmpeg 控制 stdin。先通过设备无关的确定性测试和真实子进程传输验证背压、取消、断联、终止及无残留。此为后续设计方向，不是已实现能力。
3. 实现录制期间的 PCM/视频时间轴、暂停/恢复一致性、增益和失败回收。保留生产录制 worker 和独立完成凭据、Job Object 清理及不覆盖输出规则；不要把仅暂停 FFmpeg 进程等同于原生音频同步暂停。
4. 接入正式生产录制路径之前，验证物理设备录制、端点失效、采集受阻和音画连续性。最后完成 Display、Window、Region 的真实麦克风与系统音频矩阵，再进入 S2c。

此设计不增加新的虚拟设备依赖，不改变产品当前音源语义。缺少物理端点、驱动或可验证输入时继续保留 BLOCKED，不能以合成音频替代。
