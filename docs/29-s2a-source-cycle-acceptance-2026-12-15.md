# S2a 同窗口音源切换验收记录（2026-12-15）

## 身份与门禁

- PR [#26](https://github.com/bruceblink/flash-shot/pull/26)，修复后的 head：`ba3b0b85845f7f999cf7cbfab2c4be3aa1fc8f96`。
- [Windows CI](https://github.com/bruceblink/flash-shot/actions/runs/49452865304)：成功；检出提交 `3d9be3f2b0e70d6862ad9ece89aa6a40c6abada7`，树 `0ec71a21976dcfbe917aca7fd64f5d76dbb1cca5`。
- 合并提交 `bcdfe0a99f78cc8ba9e71c8e33ee0c816270fb89`，合并树与 CI 检出树一致；临时分支已删除。
- 默认 725 项、全特性 883 项普通测试、11 项未授权拒绝检查及 11 项授权桌面测试均成功，Release 打包检查通过。
- [验收产物](https://github.com/bruceblink/flash-shot/actions/runs/49452865304/artifacts/16839826757)，下载 ZIP SHA-256：`40e59e65b01260564e3ad67693dfee1e3efd8e71323e13d0381ce85093d9f7e7`。

## 原生验收

两组均通过 schema 13 报告、九项增益交互、十项音源切换操作、两轮 Automatic → Disabled → explicit microphone → explicit system → Automatic，32 次有序的实际隔离探测子进程调用。禁用状态无增益控件；切换不改变设置文件；音源经生产发现、解析与选择路径。第二轮回读与文件保持一致。两组窗口截图已复核，退出码 0，清理标记全部通过。

- 英文麦克风：PID 1772，最终麦克风 +2 dB、系统声音 -5 dB。
- 中文系统声音：PID 584，最终麦克风 -5 dB、系统声音 +2 dB。

首次 CI 49433901833 未通过：验收错误要求完整设备标签，但生产控件按既有规则缩短标签。修复对齐显示契约并同时断言完整设备标识和音源类型；新增标签与设备身份独立的单元回归。不修改产品显示规则。

## 边界

夹具不发现或打开真实设备，不执行录制。真实应用重启后回读仍为下一独立切片；S2a 尚未完成，S2b/S2c 与正式发布未验收。
