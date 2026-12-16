# S2b 原生命名管道停止与排空对照实验合同

## 实验范围

在 Windows 测试模块中直接复用生产 `PcmPipeListener::create`、`connect`、`PcmPipeWriter::write_packet`、`finish` 与测试用 Job Object 进程回收器。无物理设备、WASAPI、捕获线程或完整 FIFO 管道；因此不能代表完整录制工作线程，也不更改现有生产写入、关闭、授权或停止行为。

两个独立 FFmpeg 进程使用相同的 196800 帧单声道 48000 Hz s16le 输入（410 包，每包 480 帧；393600 字节）及相同编码映射。整数波形输入保存在 input.pcm；按 10 毫秒节奏提交包，实际发送可能受命名管道背压延迟。视频为 -re 的 7 秒有限 lavfi 合成源、160×120、15 FPS。两组使用不同的生产私有管道句柄，不共享进程或资源。

- 自然 EOF：完成生产 writer.finish（关闭服务端，不调用阻塞 FlushFileBuffers），允许有限输入自然结束。
- 立即 q：完成同一关闭操作后立即写入 q，并在 FFmpeg 日志中确认实际干预。
- 保存两组实际 MP4、FFmpeg verbose 及 progress 日志、写入帧/字节/包数、连接/关闭/q/退出单调偏移、子进程退出和管道不可重新打开的确认。单调偏移不是设备时钟。
- Python 独立验证固定输入波形、完整写入回执、资源释放、阶段顺序、q 确认、最终进度、FFmpeg 输入统计、轨道编码格式/持续时间、完整解码和摘要。报告区分 writer 接受字节、demux 读取字节、解码输入样本及编码音轨时长；不将任何一个值当作设备确认。
- 对照自然 EOF 若超出一 AAC 帧时长容差，报告 natural_eof_not_conserved；这是诊断发现，不是成功排空证明。生产完整性门禁并未设置或放宽。若自然控制守恒，沿用 TCP 对照分类；不预设立即 q 必须复现固定缺口。若无法获取实际统计、收到无效数据或工具失败，专项测试失败而非填零。
- 连接限时 8 秒、每包写入上限 5 秒、两臂各 25 秒总预算；使用现有 Peer 回收子进程/Job Object。两组完整退出后分别保存回执。
- 专项分支 acceptance/s2b-native-media-pipe-stop-drain- 在既有 Windows 原生媒体门禁后使用相同 SHA-256 的 FFmpeg/FFprobe，运行独立 Rust 实际命名管道测试及 Python 核验，上传独立工件。非专项分支仅新增快速 Python 回归；既有 TCP 专项分支及门禁不变。

## 验收边界

本地 Python 4 项输入、阶段顺序/资源、demux 和自然 EOF 分类回归通过；Python 编译和 CI YAML 结构检查通过。云 Rust 环境连接超时，当前环境无 Rust 编译器和 Windows 命名管道，实际 Rust 格式、编译、原生测试和工件复验均须由 Windows CI 完成后才允许合并。此切片的验收是实验可靠性，不是生产音画同步、真实设备或固定排空策略的验收。
