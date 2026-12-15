# S2b WASAPI Loopback PCM 格式与数据合同

原生端点发现已在 PR #31 验收，实际托管 Windows 活跃 render endpoints 为零，无多媒体默认端点。物理回环采集仍 BLOCKED。此切片仅实现设备无关的格式及 PCM 包验证，不激活 IAudioClient，不打开设备，不接入现有录屏 worker。

## 格式边界

- 解析确切的 18 字节 WAVEFORMATEX 头及 cbSize 指定的扩展数据；WAVEFORMATEXTENSIBLE 固定支持 22 字节扩展。拒绝截断、额外数据、不一致 block alignment 及平均 byte rate。
- 支持 interleaved little-endian signed PCM 16/24/32 bit 及 IEEE Float32。对应 FFmpeg raw 输入 s16le、s24le、s32le、f32le，保留样本率及声道，不做重采样、下混或增益修改。
- 本切片支持 8–192 kHz、mono/stereo；extensible 格式仅支持明确的 mono front center 或 stereo front left/right 声道掩码、valid bits 等于容器位宽。显式拒绝较宽容器内较少 valid bits、未知掩码、多声道、压缩或其他格式。此为保守的首个可验证支持范围，不是 WASAPI 全部能力。
- Windows SDK ABI 测试核对 WAVEFORMATEX/WAVEFORMATEXTENSIBLE 布局及 AUDCLNT_BUFFERFLAGS 常量。实际 GetMixFormat 内存所有权、缓冲区访问和释放仍属后续 native adapter。

## PCM 包边界

- 帧数必须大于零，单包最多一秒样本量。按 frame count × block alignment 精确校验 byte length。
- 正常数据借用原缓冲区，生命周期由调用者负责；静音标记时不得读取 OS 数据指针，传入 None，根据格式创建有界的零样本包。
- 保留 DATA_DISCONTINUITY 和 TIMESTAMP_ERROR 标记，不当作连续性已验证。拒绝未知 flags、缺少数据、长度失配及超界帧数。后续采集适配器负责 GetBuffer/ReleaseBuffer 成对释放、时间戳及异常策略。
- 格式/包合同不验证信号可听性，不修改增益，不宣称时间轴或实时传输已经实现。

## 验收

普通测试不访问设备。专项同仓库 PR 使用真实 FFmpeg 对 4 种格式 × 2 种声道的确定性样本（数据、静音、数据）执行 raw PCM → WAV → raw PCM，无损逐字节比较、FFprobe metadata 和工件摘要验收。所有数据为合成，报告明确 physical_capture_performed=false、native_loopback_verified=false、live_transport_verified=false。此验证不是 named pipe、物理设备或原生回环采集证据。

后续分别实现原生 WASAPI 会话/格式所有权/包释放、有界 PCM pipe 生命周期、暂停恢复与时间轴，再进入真实设备采集矩阵。S2b 保持开放。
