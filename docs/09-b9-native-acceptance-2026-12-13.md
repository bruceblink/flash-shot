# B9 历史记录保护 — Windows 原生验收记录

验收和合并日期：2026-12-13。

## 固定身份与交付

- main 基线：56683743761119a46868dc5e8f984db082feeff2。
- 最终候选：051a1aff8e3d3a84ad549d480ab59e6dc642abe7。
- CI 检出提交：6abf2c1834dfa8608396895c34a032e91bab0551。
- 候选、CI 检出、合并提交的源码树：8a64b8176f69ca466342762daef1c5bbbbf9fbee。
- [PR #5](https://github.com/bruceblink/flash-shot/pull/5) 已 squash 合并，[main 提交 b7264a7](https://github.com/bruceblink/flash-shot/commit/b7264a76dc3ef3714e0198ee8cd3f6004965600d) 已复核；验收分支已删除。
- [最终 CI #49065637818](https://github.com/bruceblink/flash-shot/actions/runs/49065637818) 全部成功；[合并后 main CI #49066133805](https://github.com/bruceblink/flash-shot/actions/runs/49066133805) 随后执行完成且 conclusion=success。
- 首轮 [CI #49056231462](https://github.com/bruceblink/flash-shot/actions/runs/49056231462) 因两处测试断言冗余 clone 被严格 Clippy 拒绝。修复后在最终完整源码树复验，无 lint 抑制。

## 验收证据

Windows Server 2025，NT 10.0.26100.0；Rust stable 1.100.1 x86_64-pc-windows-msvc；MSVC 14.52.37025；Windows SDK 10.0.26100.0。Rustfmt、全工作区全目标全特性 locked check、严格 Clippy、全部现有打包/发布脚本检查成功。

[工件 16655617430](https://github.com/bruceblink/flash-shot/actions/runs/49065637818/artifacts/16655617430)，23,587 字节，保留 7 天；下载 ZIP SHA-256 edf053da16888d834ab551ba658cf707f8b05528c84f8d413aa16325f5f24f7c，15 个成员 CRC 全部通过；environment.txt 与候选树一致，native-gate.txt 为 PASS。9 项 B9 定向测试、647 项默认特性工作区测试通过。Linux 最终候选的 27 项历史测试、1 项双语反馈测试通过。

B9 定向测试验证：

- 首次索引写入失败时不进入清理，原索引、新旧截图字节保持不变。
- 清理部分失败时，保留占用文件及来源字段；仅忘记实际删除或缺失文件。
- 使用真实 Windows 不共享删除的文件句柄，覆盖旧截图锁、清理后索引锁、直接 set_limit/remove 和解除占用重试。
- 新图已登记时，即使后续索引更新失败，完整索引仍可恢复；重新打开后过滤确认缺失的文件。
- Selection、FullScreen、Scrolling、Pinned 四种来源经共用保存入口报告成功及独立清理警告。
- 回退目录在新图登记之前不清理；启动路径继续保留 B2 的错误分类和恢复语义。无法解析的索引路径不被当作已缺失文件。

## 边界

本次是原生文件系统及应用共用入口验收，不是四个实际桌面入口逐个交互验收。保留现有历史 JSON 格式、来源字段和保留数量策略。未改写直接 clear API 或现有 Library 分阶段清理，不增加跨进程文件锁、后台扫描或数据库。允许暂时超出保留上限；已删除文件的索引提交失败时允许暂时存在可恢复的缺失条目。下一项为 Q1a。未创建 Tag 或 Release。
