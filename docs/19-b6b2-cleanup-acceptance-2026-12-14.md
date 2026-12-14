# B6b2 录屏管道与有界进程回收验收记录（2026-12-14）

- [PR #16](https://github.com/bruceblink/flash-shot/pull/16)，最终候选 5e87e13a1be1d10748dff0dfa94eaa3de97b2377。
- 合并提交 15de8b188a7699a6a46e66b33cb7b0dcdfe2b6f7；验收及合并树 1c44bc4915cd856256c14c830f975dc3bc1cd2d3；临时分支已删除。
- [CI #49201585680](https://github.com/bruceblink/flash-shot/actions/runs/49201585680)，实际检出 5896d71d0c1ac068193be8f01fa7f96c6c82e476，success。
- [工件 16711899408](https://github.com/bruceblink/flash-shot/actions/runs/49201585680/artifacts/16711899408)，41938 字节，独立 SHA-256 4fa02a7da8587a050963996e6e75491e811ca4ec8696c4c41552723145fc8ceb；20 个 ZIP 成员 CRC 全部通过。

Windows NT 10.0.26100.0，Rust 1.100.1 x86_64-pc-windows-msvc，MSVC 14.52.37025，SDK 10.0.26100.0。默认普通测试 703、全特性 852 项通过，各 11 项显式忽略；两组均含 22 项 B6 系列记录（含普通不启用的夹具及真实工具入口）。五项新增确定性回归通过，包括实际 Windows Job Object 继承管道后代回收。11 项未授权拒绝及 11 项授权原生测试通过，fmt/check/严格 Clippy、包装与 21 项 Python 校验通过。Linux 505 项应用层测试通过。

实际 FFmpeg 9.1，路径 C:\ProgramData\chocolatey\lib\ffmpeg\tools\ffmpeg\bin\ffmpeg.exe，SHA-256 ed8f66cb877087a96f5bbb40a2944f0e764f2ad8870d5cb647360d912e62bc07。生产探测 381 种输入，display=true。实际 testsrc2 合成视频工作线程专项生成 5379 字节 MP4，报告 decoded=true、worker_joined=true、staging_absent=true，测试 4.22 秒、退出 0。工件含实际测试日志和工具哈希，不含原始 MP4 二进制；此为解码成功的运行证据，不是屏幕/音频采集证据。

B6b2 异常回收切片已验收合并，正常停止 10 秒、EOF 500ms、回收轮询 2 秒；不等同于操作系统硬实时期限。真实应用录制/暂停/启动中/停止中退出、支持及音频探测完整回收、未确认资源的异常恢复仍须验收。B7 终止状态独立开放。未创建版本、Tag 或 Release。
