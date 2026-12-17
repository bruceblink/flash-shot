# S2c 不可用 Core Audio 端点启动失败与重试合同

## 范围

通过真实 Windows Core Audio 查询取得只读活动端点清单，生成一个新 GUID 的 render 端点标识，验证该标识不在活动端点清单及多媒体默认端点中。使用公开、显式授权的生产原生录制 API 请求该标识。要求实际 IMMDeviceEnumerator::GetDevice 返回失败，不接受合成准备错误、COM 初始化错误、默认端点回退或其他非查找错误作为成功证据。不选择实际端点，不激活或开启物理录制。

## 验收条件

1. 使用同一不可用标识执行两次独立录制请求，分别对应不存在的目标文件、提前写入测试字节的已有目标文件。
2. 每次在 25 秒内返回 Abandoned 回执。保留实际 WASAPI GetDevice 错误及 HRESULT；确认 Worker join、资源回收和 staging 删除。事件队列仅有一次与回执一致的 Failed，无 Started、Progress 或 Finished；无原生媒体成功回执。生产代码只有在端点准备成功后才创建 FFmpeg 进程。
3. 不存在的目标仍不存在；已有目标文件内容保持逐字节不变。
4. 使用正常合成 PCM 与 lavfi 视频在原来不存在的目标路径上重试。确认真实 FFmpeg 视频进度、正常 EOF 停止、发布及 Worker join、成功回执和唯一 Finished；实际 FFprobe 验证 H.264（160×120）及 AAC（48000 Hz 单声道），PCM 帧/packet/字节关系、两个编码轨道时长及完整解码通过。AAC 与 PCM 时长误差不超过一个 AAC 帧，视频与音频时长差不超过一个视频帧加一个 AAC 帧。已有目标文件不变，目录无临时残留。
5. 专项仅同仓 `acceptance/s2b-native-media-s2c-unavailable-endpoint-*` PR 分支显式启用。仍须通过 S2b 原生媒体门禁、S2c 合成读取失败与重试门禁。精确测试和唯一成功标记、结构化回执、文件集合、FFmpeg/FFprobe、媒体与已有目标 SHA-256 必须检查。
6. 合并前独立复核实际 Windows 工件、CI 检出树和全部门禁。

## 边界

仅证明不存在端点的实际查找失败和合成源重试，不证明已存在但禁用端点、运行中设备拔出、物理采集重试、真实音画同步、增益、暂停恢复或 UI 路径。不改变生产录制、授权或截止时间策略。
