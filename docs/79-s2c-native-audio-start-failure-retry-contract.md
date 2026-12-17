# S2c 原生音频 Start 失败与重试合同

## 范围

使用实际 Windows 命名管道和生产录制 Worker、实际 FFmpeg。合成 PCM 源正常完成准备，仅在 PreparedSource::start 注入确定性错误。生产编排在实际命名管道准备、成功启动受跟踪的 FFmpeg、检查子进程仍在运行后才请求 Start；因此必须保留注入的 Start 错误，不能将进程启动失败、准备失败或未执行的测试算作验收通过。不打开物理音频端点或桌面。

## 验收条件

1. 未请求正常 Stop；25 秒内返回 Abandoned，错误保留 synthetic injected PCM start failure。
2. 确认录制 Worker join、子进程与音频资源已回收，staging 已删除。不存在的目标路径不得产生文件；已有目标文件必须保持原始字节。两种情况的事件队列仅存在一次与失败回执一致的 Failed，无 Started、Progress 或 Finished；无成功证据。
3. 保留无关文件原始字节；换用健康合成源在同一目标路径重试。等待实际编码视频进度后使用正常 EOF 停止，确认成功发布、Worker join、成功回执及唯一 Finished。
4. 实际 FFprobe 核对 H.264 160×120、AAC 48 kHz 单声道；PCM packet/帧/字节一致，AAC 与 PCM 时长误差不超过一个 AAC 帧，音视频轨道时长差不超过一个视频帧加一个 AAC 帧，完整解码通过，无临时残留。
5. 仅同仓 `acceptance/s2b-native-media-s2c-start-failure-*` PR 分支触发该专项；必须同时通过 S2b 原生媒体、S2c 读取故障和不可用端点专项。CI 核对唯一成功标记、精确测试名、结构化回执、工件集合及 FFmpeg/FFprobe/媒体 SHA-256。合并前独立核验工件和检出树。

## 边界

仅验收实际 FFmpeg 与命名管道在合成 Start 故障后的清理，不证明真实 WASAPI Start 故障、设备拔出、物理采集、增益、暂停恢复、实际音画同步和默认 UI 路径。不修改生产音频选择、策略、授权和超时。
