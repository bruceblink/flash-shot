# S2b 原生录制 EOF 停止验收记录（2026-12-17）

- [PR #50](https://github.com/bruceblink/flash-shot/pull/50) 已通过 Rebase 合并。验收 head 为 `d8fbe2aa68cf9fa8d060ee660ca4d68c9591305c`，合并主线为 `5af92197044045f8394e0eb4ec2aa954f9a7aee6`，合并树与 CI 树均为 `b18660376bd09fdf3a010ac7b54c7221c8ef63d8`。
- [最终 Windows CI #50029504961](https://github.com/bruceblink/flash-shot/actions/runs/50029504961) 成功。默认特性 801 项、全特性 974 项普通测试、11 项授权原生桌面测试通过，243 条必检测试名称断言通过。
- 前两次 CI 分别发现 PowerShell 子进程测试夹具超时与过时测试名称断言。更换为 Rust 测试二进制子进程夹具，同步门禁；生产停止时限未改变。
- 独立下载并核验原生验收工件 17103009522（SHA-256 `5d4235f61230f8fdb888d6c06881d02bc9fb7469af96701702e5c475faf50793`）与三臂工件 17103174172（SHA-256 `b64b8c9ff4eb74b22dbf1d66300a0c1bd657bc05780caa37e3e573eb98b9dc42`）；ZIP CRC、媒体文件摘要、解码、时长和清理记录均已核验。详见 [最终验收评论](https://github.com/bruceblink/flash-shot/pull/50#issuecomment-7802892276)。

实际生产编排使用合成输入：106 个 PCM packet，每包 480 帧，共 50880 帧、101760 字节；AAC 有效样本 50880 帧（1.06 秒），H.264 1 秒。音频线程 join 后 71.456 ms 观察到子进程退出，未发送 q。Linux FFmpeg 7.1.6 原始解码包含 320 帧末端填充，按准确音轨时长裁剪为 50880 帧；Windows FFmpeg 9.1 原始解码为 50880 帧。

原生命名管道三臂复验：自然 EOF 196800 帧；立即 q 167936 帧；无限合成视频、zerolatency、shortest、自然 EOF 196800 帧，管道 demux 393600 字节，AAC 4.1 秒、H.264 4.066667 秒，writer 关闭后 26 ms 退出，未发送 q。

以上结论只适用于显式授权、零增益的生产编排与实际合成源。物理音频捕获、音画同步、设备断开、增益、暂停恢复及默认 UI 路径均未验收。
