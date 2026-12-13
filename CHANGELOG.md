# CHANGELOG

记录 Flash Shot 的用户可见变更和发布相关维护。版本号以根 Cargo workspace 为准。历史日期为现存 Tag 指向提交的日期，不是对 GitHub Release 发布时间或签名状态的重新验收。

## Unreleased

尚未发布，当前源码版本仍为 0.2.1。下一版本待明确，发布门禁见 [Release 规范](docs/release-policy.md)。

### 修复

- 设置和历史加载失败时保留原数据，并允许重试。
- B10：导出暂存文件独占创建、有限冲突重试、同步后替换，仅清理本次拥有的临时文件。
- B3：可编辑项目 PNG 和标注附属文件的普通 I/O 失败恢复，避免留下部分覆盖结果。
- B8：对扩展名规范化后的已有最终路径和项目附属文件明确请求覆盖授权；拒绝后原文件及选区不变。写入前复核成员状态，不提供跨进程原子锁。

### 维护

- GPUI Kit 0.13.0、GPUI Pre/Platform 0.3.16；迁移异步窗口生命周期并验收辅助滚动输入路由。
- 归档 B10/B3/GPUI/B8 原生验收；统一发布门禁、部署和产物复核规则。

### 已知未完成事项

- B9 历史清理失败保护、Q1a/Q1b 测试隔离与工具链一致性仍待完成。
- B4 稀疏内容滚动拼接少行问题、B11 资源预算及后续录屏和音频验收仍待完成。
- 此段不构成正式版本发布声明。

[自 v0.2.1 以来的提交](https://github.com/bruceblink/flash-shot/compare/v0.2.1...main)

## [0.2.1] - 2026-10-26

- 调整应用页面布局、智能捕获目标及全局截图快捷键。
- 增加录屏音频增益控件；实际音轨验收另行记录。
- 拆分截图 overlay 与原生验收模块。

[变更比较](https://github.com/bruceblink/flash-shot/compare/v0.2.0...v0.2.1)

## [0.2.0] - 2026-10-07

- 对齐截图工具栏、标注和核心流程；支持固定贴图锁定。
- 完善 Library 搜索、选择、删除确认、保留数量和打开/复制流程。
- 对齐录屏 UI 与双语状态反馈；原生打印延后交付。

[变更比较](https://github.com/bruceblink/flash-shot/compare/v0.1.3...v0.2.0)

## [0.1.3] - 2026-09-06

- 改善录屏失败重试提示并清理不完整录屏产物。
- 补齐快速保存、复制取消、剪贴板占用、历史清理与窗口生命周期回归。
- 完善贴图、录屏和标注的本地化及验收。

[变更比较](https://github.com/bruceblink/flash-shot/compare/v0.1.2...v0.1.3)

## [0.1.2] - 2026-08-16

- 建立 Rust workspace，拆分领域、图像、Windows 基础设施与应用边界。
- 统一应用入口，完善设置、捕获、标注本地化与系统语言默认行为。
- 修复贴图关闭与剪贴板复制问题。

[变更比较](https://github.com/bruceblink/flash-shot/compare/v0.1.1...v0.1.2)

## [0.1.1] - 2026-08-15

- 统一生成图像文件名，改进生产复制批量验收。
- 添加安装/启动/卸载烟测；GitHub Windows 签名改为可选。

[变更比较](https://github.com/bruceblink/flash-shot/compare/v0.1.0...v0.1.1)

## [0.1.0] - 2026-08-15

- 首个现存版本 Tag，包含 Windows 原生应用及打包基础。
- 采用 UUIDv7 默认图像名称，固定 Inno Setup 语言资源获取及编译资源处理。

[Tag v0.1.0](https://github.com/bruceblink/flash-shot/tree/v0.1.0)
