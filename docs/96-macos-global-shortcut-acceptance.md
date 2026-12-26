# macOS 全局快捷键验收记录

## 实现范围

macOS 使用 Carbon 注册全局快捷键。注册、注销和事件处理在主线程执行。截图、全屏和窗口动作共用一组注册操作。任一组合注册失败时，已注册的组合会释放，界面显示错误。

未保存快捷键时，macOS 默认使用 `Ctrl+Shift+S`。设置页提供 `Ctrl+Shift+S`、`Ctrl+Alt+S` 和 `Shift+F12`。Windows 的默认值与选项保持原样。已保存的组合保留原值。macOS 不支持 `Print Screen` 和 F21 至 F24 时，注册返回错误，用户可以在设置中选择其他组合。

## 本机验收

在 Apple Silicon Mac 上使用独立签名的可见诊断应用。该应用在主线程调用项目的 macOS 快捷键注册代码。它不读取屏幕、用户设置或历史。

- 注册 `Ctrl+Shift+S` 和 `Ctrl+Alt+F20` 后，窗口显示 Registered。
- Computer Use 向指定应用发送 `Ctrl+Shift+S` 时，未观察到新的全局事件。该结果不能证明物理按键路径失败。
- 诊断窗口的进程内 Carbon 自检产生一次 Capture received。用户随后切换到其他应用，实际按下 `Control+Shift+S`，返回后计数从 1 增至 3。诊断程序收到两条新增事件。
- 重复注册被拒绝。注销后再次注册成功。
- `cargo test --locked -p flash-shot-app --lib platform::shortcut --all-features` 的 3 项测试通过。应用全目标、全特性严格 Clippy 通过。

本轮 Computer Use 在隔离产品应用的设置页开启 Global shortcut，界面显示 `Registered: Ctrl+Shift+S`，状态栏显示快捷键已启用。Computer Use 向测试网格发送该组合后，未观察到产品截图选区。此前诊断应用收到的实体按键事件不能证明产品回调已触发截图。

诊断应用使用真实注册和事件回调。产品快捷键触发截图、退出后释放以及重新启动仍需单独验收。`Ctrl+Alt+F20` 仅验证注册，尚无物理按键触发证据。
