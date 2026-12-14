# B5-Probe FFmpeg 探测输出与回收原生验收记录（2026-12-14）

- [PR #13](https://github.com/bruceblink/flash-shot/pull/13)，候选 08dc4ebc6b7216a661ed5fa97a698e6005f459d9。
- 合并提交 96ccb4e4c04c0bffaa76ddf25f054300523cbcc0；验收及合并树 be93035ee3e74fb84d134dcf09c966183e36cc07；临时分支已删除。
- [CI #49186680305](https://github.com/bruceblink/flash-shot/actions/runs/49186680305)，实际检出 10adfacf48638466a24cdd65604d4b8545385688，success。
- [工件 16706632550](https://github.com/bruceblink/flash-shot/actions/runs/49186680305/artifacts/16706632550)，41769 字节，独立计算 SHA-256 f3422731efde0f6395dbc7ea1d3c867b21e1150423f26c57440e3ed1038b4649；22 个 ZIP 成员 CRC 全部通过。

Windows NT 10.0.26100.0，Rust 1.100.1 x86_64-pc-windows-msvc，MSVC 14.52.37025，SDK 10.0.26100.0。普通默认测试 681、全特性 830 项通过，各显式忽略 11 项；11 项原生未授权拒绝及 11 项授权测试通过。两组日志均含 9 项 FFmpeg 探测及 9 项 OCR 执行模块测试；其中普通夹具不启动子进程，真实工具另由专项显式启用。严格 Clippy、格式、全目标全特性检查、打包及 21 项 Python 回归通过。Linux 默认应用层 484 项通过。

## 真实工具证据

实际 FFmpeg 二进制 C:\ProgramData\chocolatey\lib\ffmpeg\tools\ffmpeg\bin\ffmpeg.exe，SHA-256 ed8f66cb877087a96f5bbb40a2944f0e764f2ad8870d5cb647360d912e62bc07。生产 discover 的专项报告显示 FFmpeg 9.1 essentials build、inputs=381、display=true；仅执行版本、格式、设备类型探测，不打开输入设备，专项退出 0。Tesseract v5.5.3.20260724 生产支持检查 eng available=true，实际执行文件 SHA-256 c66f0f12ed76f6aa455dac97684bbc86756d6a732380bee09122454cfda3f420，专项退出 0。工具哈希和实际通过标记均从下载工件复核。常规 CI 不安装工具。

FFmpeg 探测单命令 10 秒、每管道保留 4 MiB、2 秒直接子进程回收轮询；共享 OCR 只读执行器，OCR 策略不变。保留非零 DirectShow 列举语义。实际录屏、启动竞态、退出封装、事件拥塞及音频产物不属 B5-Probe；继续 B6a/B6b/B7 与后续 S2。不保证即时中断 OS 调用、任意逃逸后代或硬 RSS 上限。未创建新版本 Tag 或 Release。
