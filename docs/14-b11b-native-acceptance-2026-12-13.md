# B11b 滚动资源预算与协作取消原生验收记录（2026-12-13）

- [PR #11](https://github.com/bruceblink/flash-shot/pull/11)，最终候选 8273317a08c34e7e3e5c6bcfea70d15a1ec453b2。
- 合并提交 6e33fc8318066eec027e399296c6f56ee64b7772；验收及合并树 70b87646137a7372240ec0ee0db3a24b68a5b04f；临时分支已删除。
- [CI #49125893939](https://github.com/bruceblink/flash-shot/actions/runs/49125893939)，实际检出 8d0a887e7d2607e28061cdf067555ea6cba2bd8b，success。
- [工件 16680779623](https://github.com/bruceblink/flash-shot/actions/runs/49125893939/artifacts/16680779623)，1580918 字节，SHA-256 8ab9d1171dfb827e9defa63d1f39c0f110c2c0456fb52b33a94ccf32f6d8131c，99 个 ZIP 成员 CRC 全部通过。

## 环境与验收

Windows Server 2025 NT 10.0.26100.0，Rust 1.100.1 x86_64-pc-windows-msvc，MSVC 14.52.37025，SDK 10.0.26100.0。原生 EXE 23826432 字节，SHA-256 48ff73a771f307318574242bcbcb70d3b61875085252085f9449b3cd0a9d1dd4；隔离交互 Session 2。665 项默认和 814 项全特性普通测试、各自 11 项显式忽略；11 项未授权拒绝与 11 项授权原生测试、严格 check/Clippy、dev-tools Release 构建、打包与 21 项 Python 校验通过。Linux 468 项应用测试（新增 B11b 10 项）通过。

四组实际滚动：彩色 Cancel、稀疏 Cancel/Copy/Save。每组两帧 594×380，偏移 288，重叠 92，输出 594×668。下载独立解码，实际 RGBA 与首帧加次帧最后 288 行逐字节相等；彩色 SHA-256 01d23b778aa49d09b9cee08d3abeb34e9761b7182cd2bd41e2a92d0217298767，稀疏 eb4feddf1e656e7b0b81bf94732edafb9ec8ea6b376994c64739ff7ebb3fe83b。独立解码复制的注册 PNG、消费者 PNG、保存 PNG 均精确匹配；报告验证 DIB、Copy 保留编辑器及全部清理，overlay/pin/可见窗口均为零，采集预检就绪。

## 原生观测

| 场景 | 辅助输入至接受 (ms) | Finish 至编辑器 (ms) | OS 峰值工作集观测 (bytes) | 样本数 |
| --- | ---: | ---: | ---: | ---: |
| 彩色 Cancel | 437.8289 | 244.6906 | 98414592 | 60 |
| 稀疏 Cancel | 456.6934 | 251.2738 | 96993280 | 60 |
| 稀疏 Copy | 437.4991 | 243.1627 | 103665664 | 71 |
| 稀疏 Save | 431.5269 | 275.1016 | 119844864 | 84 |

含输入、等待、采集、匹配、窗口及轮询；峰值工作集为存活进程采样观测，可能遗漏退出末段，不含子进程及 GPU。Linux 4K 隔离基线和计算预算详见开发计划。

B11b 的预算为逻辑资源限制：单帧 64 MiB、累计输入 256 MiB、128 帧、输出 128 MiB、宽高 16384；单对/完整重扫保守比较工作量 8/16 GiB。超限拒绝新增帧；已有帧可完成或取消。取消信号在扫描/拼接/预览行检查点生效，确定性测试验证旧任务及像素存储释放。原生 Cancel 是 Finish 后退出，未单独验证匹配过程中真实 UI 点击取消的时序；不能保证立即中断 OS 调用或进程内存硬上限。B11a/B11b 已验收合并，后续按计划推进 B5-OCR 与 B5-Probe。未创建版本 Tag 或 Release。
