# B4 滚动拼接正确性原生验收记录（2026-12-13）

- [PR #9](https://github.com/bruceblink/flash-shot/pull/9)，最终候选 352f14deca5076c89d33e2f4e946d7849dc6273e。
- 合并提交 50195b2fa9cb02f3279f9054a798c66e002cf2ca；验收及合并树 8f8c2fd51203354ba83675d6220a0921795009c4；临时分支已删除。
- [CI #49115793310](https://github.com/bruceblink/flash-shot/actions/runs/49115793310)，实际检出 9bf8f6cf28853ed869e87d83e95ef5c5e323ee63，success。
- [工件 16677427326](https://github.com/bruceblink/flash-shot/actions/runs/49115793310/artifacts/16677427326)，1610722 字节，SHA-256 014a975a97f8faceb45fc24a1458c9611558f9b7d7a5cd0f287ea8ece08bfeee，95 个 ZIP 成员 CRC 全部通过。

## 结果

Windows Server 2025 NT 10.0.26100.0，Rust 1.100.1 x86_64-pc-windows-msvc，MSVC 14.52.37025，SDK 10.0.26100.0；GitHub 托管隔离交互 Session 2。EXE SHA-256 679aa73f89d1e98b3b028b4da39cdbee6a16c140f2af0aedca98deb3568a1ccc，23774720 字节。默认测试 647、全特性测试 796 项通过；11 项原生未授权拒绝及 11 项授权测试通过，格式、全特性 check、严格 Clippy、Release dev-tools 构建、打包校验及 21 项 Python 测试通过。首轮 CI 因 Windows-only 验收代码缺少 Arc 导入失败，修复为已有字段类型推导的 .into()，生产算法未变。Linux 本地滚动 22 项测试通过。

四组实际原生测试：彩色 Cancel，稀疏白底 Cancel、Copy、Save。每组真实输入位移 288px，两个 594×380 视口，正确重叠 92 行，输出 594×668。独立下载解码 PNG 并按已知位移拼接首帧与第二帧最后 288 行，四组实际 RGBA 全部逐字节相等。彩色 RGBA SHA-256 01d23b778aa49d09b9cee08d3abeb34e9761b7182cd2bd41e2a92d0217298767；三组稀疏 RGBA SHA-256 eb4feddf1e656e7b0b81bf94732edafb9ec8ea6b376994c64739ff7ebb3fe83b。Copy 额外验证实际 PNG、CF_DIB、独立剪贴板消费者像素，Copy 后编辑器保留且 Escape 清理；Save 实际 PNG 独立解码与预期相同。四组最终 overlay/pin/可见窗口均为零，状态 idle 或 completed，采集预检可用。

## 边界及后续

B4 以每可见通道字节差异、有效垂直变化和唯一正向偏移拒绝不确定重叠；保留原字段名，不扩大滚动模式。低对比度、动态或重复内容仍可能需要重试。B11 的同步追加、重复扫描、分配与资源预算不属本次关闭范围。

B11 准备：Sprite Linux/Rust 1.100.1 -O 隔离原型，以三张 3840×2160 BGRA 视口、每次偏移 720 行、输出 3840×3600 为基准，12 次对照逐像素相等。密集 Finish 中位数 139.202→52.942ms，稀疏 380.528→63.044ms，进程峰值约 266→234MiB。仅为独立重叠复用/预分配实验，不是已集成产品性能或产品上限。B11a 优先后台化及缓存重叠，B11b 补资源预算及实际平台测量。未创建新版本 Tag 或 Release。
