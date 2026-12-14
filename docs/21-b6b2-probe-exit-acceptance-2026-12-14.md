# B6b2 探测资源回收原生验收记录（2026-12-14）

- [PR #18](https://github.com/bruceblink/flash-shot/pull/18)，最终候选 80bc682cb354b15380a6cdc0b70a3a03169177c1，基线 1015368ab30fa705809deb654b4013ec30305e81。
- 合并提交 89d3bb06dfd02898f264737f8a4ef768745d0b89；验收及合并树 73cc38b87ce98debdf24084bfc9457f20a99a72d；临时分支已删除。
- [CI #49217044434](https://github.com/bruceblink/flash-shot/actions/runs/49217044434)，实际检出 a343d4262af8bc093623de4a960b9abd85c3f5a0，success。
- [工件 16720241865](https://github.com/bruceblink/flash-shot/actions/runs/49217044434/artifacts/16720241865)，687891 字节，CI 上传记录 SHA-256 adc0ae39dbb083b1432c8ec79fbf1d19055ec3c2c3b805c24c06f0c6847d9ee9。未独立下载工件或复解码归档 MP4；结论来自 CI 日志和必需脚本门禁。

默认工作区 711 项、全特性 862 项普通测试通过，各显式忽略 11 项。11 项未授权原生测试按预期拒绝，授权复验全部通过。严格 Clippy、MSVC 检查、发布脚本通过。Tesseract v5.5.3.20260724 的生产支持入口验证 eng 可用；FFmpeg 9.1 探测 381 种输入类型、display=true。合成 MP4 5344 字节，完整解码、工作线程退出及 staging 不存在标记通过。四种原生 Quit 专项显式启用，要求自然退出、状态正确、无残留及发布 MP4 独立解码；整体 CI 通过。

首轮 CI 49212675517 应用层 534 通过、1 失败：闭管道存活 Job Object 成员夹具触发 10000 ms 超时。修复仅清除夹具标准管道写句柄继承标志，保留超时和断言。最终两组该测试均通过。

仅关闭探测登记、取消与验证回收切片。实际支持/音频探测进行中 Quit、永久未确认资源恢复、B7 仍开放。未打开实际音频设备，未创建版本、Tag 或 Release。
