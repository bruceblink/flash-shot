# S2b 原生音频录制合成媒体专项验收合同

本切片仅验证实际 Windows 采集 Worker、PCM FIFO、专用命名管道、FFmpeg 进程、暂存 MP4 发布和联合资源回收。原生设备采集入口的显式授权、端点身份和零增益约束不变。不接入默认 UI 路径。

## 数据与门禁

- 测试专用 feature 仅由应用 dev-dependency 启用。Windows 合成音源采用 48 kHz、单声道、S16LE，每 10 ms 480 帧，1 kHz 方波，振幅 7000，最多 1200 个包。不会打开 COM 或真实设备。
- FFmpeg 9.1 兼容性：不向 PCM 输入传递 `-thread_queue_size`。FFmpeg 上游 [8d8c3fd81383ba9d6bde08b00efb5212bc24bc02](https://github.com/FFmpeg/FFmpeg/commit/8d8c3fd81383ba9d6bde08b00efb5212bc24bc02) 将该参数限制为输出；保留原有有界 capture FIFO、pipe 及回收期限。合成专项失败时额外输出已保留的有界 stderr。初次 [CI #49682661990](https://github.com/bruceblink/flash-shot/actions/runs/49682661990) 的普通测试通过，实际输入报 Invalid argument；修复后必须重新执行专项验收。
- 复用生产 Worker、音频传输、FFmpeg 参数、暂存文件及发布。仅替换视频设备输入为实时 lavfi testsrc2（160×120，15 fps），等待实际进度，再正常停止并 Join。
- FFprobe 必须验证恰好 H.264 视频与 AAC 音频、尺寸、采样率、声道及有限时长；完整解码两条流，独立解码 PCM 并验证样本范围与非静音 RMS/峰值。时长范围不是同步或增益准确性判定。
- 实际 FFmpeg 不存在的 lavfi filter 负例必须返回 Abandoned、资源已释放、已 Join；最终文件与暂存文件均不得存在。
- 专项 PR 分支前缀 `acceptance/s2b-native-media-` 强制真实 FFmpeg 支持门禁并运行唯一精确测试；缺失日志标记、报告、媒体、PCM 文件或哈希时失败。保存 report.json、hashes.json、gate.txt、synthetic.mp4、decoded.pcm 及 Cargo 日志，记录实际 FFmpeg 与 FFprobe SHA-256。
- 普通矩阵不运行实际合成媒体测试主体；专项门禁必须单独执行。禁止把普通测试的无条件成功当作媒体产物证据。

## 不在本切片验收范围

真实麦克风和 WASAPI render endpoint，真实桌面视频与音频同时采集，增益准确性，暂停恢复、音画时间轴同步及默认录制 UI。实际设备缺失继续标记 BLOCKED；本专项不是 S2b 阶段完成声明。下一步依据 Windows 实际专项证据推进时间轴和暂停恢复，并在授权真实设备上完成矩阵。
