# S2a Shift 增益快调验收记录（2026-12-15）

- [PR #25](https://github.com/bruceblink/flash-shot/pull/25)，候选 42ba565a9522e2c52fe4a705d21b52a4d7c17443；基线 c2a8237e242df272afd75e43c068ae69dfe102e2。
- 合并提交 26eb25b393b7523547360c24b381ee34c2e690b9；合并树及 CI 检出树 c563ea307df464780ced0baa3aaf6d5f6166875f 一致。临时分支已删除。
- [CI #49431057710](https://github.com/bruceblink/flash-shot/actions/runs/49431057710)，检出 35f42ad44312240cbd5ce22bc7755c5f801870af，success。
- [工件 16828549560](https://github.com/bruceblink/flash-shot/actions/runs/49431057710/artifacts/16828549560)，2273873 字节；独立下载 SHA-256 4bb9369b5e5c24e5b7dcc0cdd719c91a76cff86d0904869022ddff219e1c01bf 与上传日志一致。

默认 724 项、全特性 882 项普通测试通过，两项新增部分输入回归在全特性测试实际执行；11 项未授权桌面按预期拒绝、11 项授权复验通过。格式、Clippy、原生 release 编译及包装回归通过。两个原生 schema 11 报告均 PASS：真实鼠标、键盘、Shift 快调、归零、共享锁保存失败、解锁重试，共九项观察值 1、7、6、12、6、5、0、0、1 dB。核查两种语言的 Shift 快调截图，确认值及状态提示。独立回读分别 (1,-6)、(-6,1)，锁定时原字节不变、四项清理均通过、自然退出 0。未重放部分输入的点击，尝试释放所有已注入且仍持有的输入；确定性回归覆盖部分批次前缀及鼠标释放失败后仍尝试释放 Shift，不宣称实际 Win32 释放失败必定恢复。

S2a 尚余同窗口音源切换与实际重启回读。本次未发现或打开真实音频设备，无 S2b/S2c 或发布验收结论。
