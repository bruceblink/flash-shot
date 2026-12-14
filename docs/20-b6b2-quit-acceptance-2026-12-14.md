# B6b2 真实录屏退出矩阵原生验收记录（2026-12-14）

- [PR #17](https://github.com/bruceblink/flash-shot/pull/17)，最终候选 ead049039b084bc6f5d7a70a012cceca0ff652b6。
- 合并提交 e68f276dd2fe0e5e7c908419855211e4ac3a18cb；验收及合并树 17eb7fbd1d2aa3a0aa7a0ba3a8ba6d3fc095494b；临时分支已删除。
- [CI #49207728162](https://github.com/bruceblink/flash-shot/actions/runs/49207728162)，实际检出 4fa2d4ddac4d58d8d0f1bc2977c6b41614a39520，success。
- [工件 16716290301](https://github.com/bruceblink/flash-shot/actions/runs/49207728162/artifacts/16716290301)，687674 字节，独立 SHA-256 c29f74d11a587bba0935f282a8dadfeeb08218ecc12c4c5c63c34c274048bf10；81 个 ZIP 成员 CRC 全部通过。

Windows NT 10.0.26100.0，Rust 1.100.1 x86_64-pc-windows-msvc，MSVC 14.52.37025，SDK 10.0.26100.0，隔离交互 Session 2。原生 EXE SHA-256 52584463595252cb99f45070df6a9b47eaefefda5b225f2c8748e7a5529ecf5f。FFmpeg 9.1 SHA-256 ed8f66cb877087a96f5bbb40a2944f0e764f2ad8870d5cb647360d912e62bc07；ffprobe SHA-256 df0199f606faa88e9ad192732a7c3987acfb647663534c297772e17730611a08。默认普通测试 704、全特性 855 项通过，各显式忽略 11 项；11 项授权原生测试、严格 Clippy、合成视频测试、打包与 21 项 Python 校验通过。

## 原生场景及独立工件复核

四个实际应用进程均自然退出 0；Quit 前状态、生产协调器完成标记、GPUI 事件循环自然返回标记一致；无 staging、无新存活 FFmpeg 进程。下载后在独立环境 ffprobe/ffmpeg -xerror 解码三份 MP4，均为 1024×768 H.264，单视频流，无音频。

- 录制中：PID 5576，Quit 时 24 帧；46312 字节，3.066667 秒，88 帧，SHA-256 cba7584aeef2f630a5cbfa6e0a9797faad0ddf7e0e43f0f0e7c849aa891282e6。
- 暂停中：PID 5680，Quit 时 23 帧；48475 字节，3.133333 秒，88 帧，SHA-256 43709a71b9455525c09ab4311dec2e0986ebad66cf28f5796784d1fbf07f6a14。
- 启动准备中：PID 3116，实际持有启动许可，未启动录制子进程，取消后无录屏文件。
- 停止中：PID 6760，Quit 时 10 帧；45643 字节，2.566667 秒，73 帧，SHA-256 2ce1701619a58973e86dc23ff1b4e5955f78d2ef807fac6b0a5b0784508eecfe。

首轮 CI 49204832192 因旧 Record 页面坐标未触发录制而失败；修复后的活体控件定位复验及两项回归通过。实际主按钮点击桌面坐标 (417,276)，Pause (518,276)。Start/Pause 使用真实鼠标，Stop+Quit 在同一实体更新调用生产处理器；不声称每种退出均为物理托盘/菜单操作。启动场景在探测前取消，不覆盖设备已打开的启动竞态。B6b2 剩余支持/音频探测完整清理及异常恢复、B7 终止事件、S2 音频仍开放。未创建版本、Tag 或 Release。
