# B11a 后台滚动匹配与已验重叠复用原生验收记录（2026-12-13）

- [PR #10](https://github.com/bruceblink/flash-shot/pull/10)，候选 bed718124b2a38b128bc556c8d5b5f46b18eec51。
- 合并提交 6405d0fed8c4e6c5ce8af620e347cb7f34e4dc8c；验收及合并树 fcf7bddd7578b9e244b29e015191be959cea1b9e；临时分支已删除。
- [CI #49121721583](https://github.com/bruceblink/flash-shot/actions/runs/49121721583)，实际检出 15024d40ceeeefeafc8eea23851e7eb4d32596c0，success。
- [工件 16679159040](https://github.com/bruceblink/flash-shot/actions/runs/49121721583/artifacts/16679159040)，1578779 字节；SHA-256 ccb0fa8a1d7a15e832bdec3c7d22f4898a755e24ec4650f4a6efb2283927009e，95 个 ZIP 成员 CRC 全部通过。

Windows Server 2025 NT 10.0.26100.0，Rust 1.100.1 x86_64-pc-windows-msvc，MSVC 14.52.37025，SDK 10.0.26100.0；原生 EXE 23810048 字节、SHA-256 8cc2bafecf409069903a24b25ece3752fcda2b8efdd0fd72c0c9becd27bba69e，隔离交互 Session 2。

默认普通测试 655 项，全特性 804 项；每组 11 项显式忽略；11 项未授权保护与 11 项授权原生测试均通过。全特性检查、严格 Clippy、实际 dev-tools Release 构建、打包与 21 项 Python 校验通过。Linux 458 项应用层测试，包括滚动相关 50 项、8 项新增 B11a 回归均通过。

四组原生色块 Cancel、稀疏白底 Cancel/Copy/Save：每组两帧 594×380，实际偏移 288、重叠 92，拼接结果 594×668。下载工件独立解码并比较首帧和次帧最后 288 行，全部 RGBA 精确匹配；色块 SHA-256 01d23b778aa49d09b9cee08d3abeb34e9761b7182cd2bd41e2a92d0217298767，稀疏 SHA-256 eb4feddf1e656e7b0b81bf94732edafb9ec8ea6b376994c64739ff7ebb3fe83b。独立解码复制和保存 PNG 与预期一致；报告另证实 CF_DIB、剪贴板消费者及 Copy 后编辑器保留。四组清理无可见窗口、overlay、pin 或残留滚动会话。

Linux 隔离集成域算法（Rust -O）：三张 3840×2160 视口，输出 3840×3600；12 次逐字节比较成功；密集重扫/复用 Finish 中位数 73.721/58.438ms，稀疏 333.104/67.131ms，准备/提交最大 0.00224/0.00499ms，峰值 RSS 约 234.5MiB。不是 Windows GUI 端到端测量。B11a 的旧结果拒绝不等同于即时中断后台 worker，资源和计算预算、协作取消仍为 B11b。未创建版本 Tag 或 Release。
