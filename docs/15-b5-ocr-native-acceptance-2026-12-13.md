# B5-OCR 子进程输出与回收原生验收记录（2026-12-13）

- [PR #12](https://github.com/bruceblink/flash-shot/pull/12)，候选 6e0910b8d656d1e10ece6c39f143549d58e27ed1。
- 合并提交 c33d1f59ccacb55428c685c8a465a3bd2287077a；验收及合并树 8d373e59b8efa239b536923d5b0197e8fbad9a04；临时分支已删除。
- [CI #49129246557](https://github.com/bruceblink/flash-shot/actions/runs/49129246557)，实际检出 15ba5be115d7b943bb9aaa2a10b5cc7705028ca7，success。
- [工件 16682239877](https://github.com/bruceblink/flash-shot/actions/runs/49129246557/artifacts/16682239877)，39934 字节；SHA-256 31af1aebbea40be2f1def0c570af99102d179345c621931e90ad2c0fecfa38ac；下载后的 18 个 ZIP 成员 CRC 全部通过。

Windows NT 10.0.26100.0，Rust 1.100.1 x86_64-pc-windows-msvc，MSVC 14.52.37025，SDK 10.0.26100.0。默认普通测试 673 项、全特性 822 项通过；每组 11 项显式忽略，原生独立门禁 11 项未授权保护拒绝和 11 项授权测试通过。两组日志均实际执行九项 OCR 执行模块测试（含不启动子进程的普通夹具）。格式、全目标全特性检查、严格 Clippy、打包脚本和 21 项 Python 校验通过。Linux 默认应用层 476 项通过。

## 真实工具证据

同仓库一次性 Windows 验收 runner 通过 Chocolatey 安装 Tesseract，实际执行路径 C:\Program Files\Tesseract-OCR\tesseract.exe，文件 SHA-256 c66f0f12ed76f6aa455dac97684bbc86756d6a732380bee09122454cfda3f420。专项测试调用生产 check_support，结果标记 B5_OCR_REAL_SUPPORT_PASS version=tesseract v5.5.3.20260724 language=eng available=true，测试退出码 0。此验收是只读版本/语言包探测，不等同于实际截图识别质量测试。常规 CI 不安装外部工具。

OCR 命令 20 秒统一期限、2 秒直接子进程清理轮询、8 MiB stdout/1 MiB stderr 逻辑保留上限；超限明确拒绝。Windows Job Object 在 spawn 后加入，不能保证约束加入前已逃逸后代；Unix 使用私有组，不能保证回收任意主动脱离的后代；操作系统调用及 PNG 编码不保证即时取消。已启动的翻译 HTTP 不在本切片。后续 B5-Probe 独立覆盖 FFmpeg 探测，不修改录屏生命周期；未创建新版本或 Release。
