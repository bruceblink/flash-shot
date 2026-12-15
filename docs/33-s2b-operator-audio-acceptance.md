# S2b 操作员真实音频验收入口

仅用于隔离 Windows 交互桌面的主动、明确授权验收。不要在包含私人屏幕内容、人员交谈或其他未经授权声音的环境中运行。托管 GitHub Actions 不允许使用音频录制入口；专项 CI 使用 lavfi 合成视频和音频，仅验证产物门禁，并复验原生无音频矩阵。

## 前置条件

- 使用仓库固定 Rust 工具链和 Release dev-tools 构建：`cargo build --locked -p flash-shot --release --features dev-tools --target x86_64-pc-windows-msvc`。
- 指定实际 FFmpeg 可执行文件及同目录 FFprobe，先检查版本、输入支持与只读设备列表，记录 FFmpeg 版本、工具摘要、设备名称及 Windows 环境。DirectShow 麦克风使用候选确切名称；WASAPI 系统声音候选为 `default`，仅当 FFmpeg 实际支持该输入时才允许尝试。候选不等于端点已验证可打开。
- PR #29 的托管运行器没有列出麦克风候选，FFmpeg 9.1 构建不支持 WASAPI 输入；该环境不得宣称物理录制验收完成。

## 运行

在隔离测试目录使用 PowerShell（路径及设备名称由操作员替换）：

```powershell
$env:FLASH_SHOT_DEV_TOOL = 'recording-acceptance'
$env:FLASH_SHOT_FFMPEG = 'C:\tools\ffmpeg\bin\ffmpeg.exe'
$exe = '.\target\x86_64-pc-windows-msvc\release\flash-shot.exe'
& $exe --allow-audio-capture display '.\new-evidence-display-mic-0db' microphone '实际列出的确切设备名称' 0
& $exe --allow-audio-capture region '.\new-evidence-region-system-0db' system default 0
& $exe --allow-audio-capture window '.\new-evidence-window-mic-minus6db' microphone '实际列出的确切设备名称' -6 '隔离夹具确切窗口标题'
```

每次指定不存在的新目录，其父目录必须已存在。工具不覆盖已有录制或报告。未授权、设备名不匹配、后端不支持、托管运行器或非 Windows 环境均拒绝音频录制。环境变量不能隐式启用音源。每次录制两段约 3 秒，中间暂停约 350 毫秒，执行生产 worker 开始、暂停、恢复、停止及独立完成与 join。失败时请求停止并有界等待；失败产物保留供审计，不能当作成功。成功目录有固定 `recording.mp4` 与 `report.json`；报告 schema 4 记录指定音源、增益、AAC 采样率、声道数、时长、正视频进度、全解码及工作线程完成。旧静音 CLI/report schema 3 保持兼容。

## 验收边界

全流门禁要求恰好一个 H.264 视频流和一个 AAC 音轨，正音轨时长、采样率、声道数和正确视频尺寸，两流完整解码成功。它不证明实际可听信号、所请求增益已达到或暂停恢复后的音画连续性。报告明确保留 `audio_content_verified=false`、`gain_verified=false`、`av_continuity_verified=false`。

后续须在具备实际设备的隔离桌面分别执行 Display、Window、Region 的麦克风和系统声音录制，使用稳定、受控、可重复的测试声音，比较独立 0 dB、负增益与正增益样本，测量信号及音画时间轴并确认听感。实际设备缺失、未列出候选或后端不支持时保留 BLOCKED；禁止以合成音轨冒充真实设备。上述证据未完成前不关闭 S2b。
