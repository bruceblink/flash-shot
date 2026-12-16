# GPUI Kit 1.0.0 升级与验收合同

## 依赖与范围

- 基线 main 8922eacd54942bf7e45b2122deea94aa9eed69ee，PR #41 已合并。
- 固定 GPUI Kit 1.0.0。Kit 对应 GPUI Base/Component 1.0.0，默认后端为官方 GPUI 0.3.0 与 GPUI Platform 0.3.0。遵循 [v1.0.0 上游发行版](https://github.com/longbridge/gpui-kit/releases/tag/v1.0.0)。应用依赖仍用 gpui 别名指向 Kit，调用 Kit 的 application()，删除独立旧 GPUI Pre Platform 入口；不启用 GPUI Fast，不混用平台类型。
- 保留应用版本 0.2.1、Rust 1.100.1、Windows MSVC、现有产品界面与工作流。锁文件仅随 GPUI 依赖解析调整。GPUI 相关可选依赖 zbus 6.6 要求 Tokio 至少 1.53.3，原锁定 1.53.0 无法解析；记录解析后的 Tokio 1.54.2，不额外修改声明或启用可选 Fast 后端。
- 不调整 S2b 的物理设备、音画同步和增益验收状态；不创建版本标签，不发布。

## 验收门禁

- 工作区全目标全特性 locked check、严格 Clippy、格式、默认及全特性测试；11 项授权原生桌面测试和既有发布脚本检查。
- Windows 实际应用正常依赖树必须包含 Kit/Base/Component 1.0.0 和官方 GPUI/Platform 0.3.0，不包含旧核心/平台或 Fast 核心/平台。既有独立组件测试必须实际执行，验证按钮事件、图标标签和 Popover。
- 同仓库 PR 使用 `acceptance/gpui-1-` 前缀，强制已有 GPUI 原生 UI 门禁、B3 保存、Copy/Pin/Scroll 生命周期，B4 彩色/稀疏白底滚动精确像素 Cancel/Copy/Save（已授权的隔离 hosted 桌面），S2a 音源增益双语原生交互。不得用普通静态测试替代。
- CI 通过后核对原生验收报告、截图、导出 PNG/JSON、交互事件与清理、二进制及工件摘要、检出树与合并树。任一失败先修复，不降低门禁。
- 未通过真实多屏、高 DPI、其他操作系统或更广泛设备矩阵时不得声称这些项目已验收。
