# macOS 窗口截图适配与验收记录

## 实现范围

窗口识别使用 Core Graphics 的屏幕窗口列表。系统按窗口前后顺序返回列表。适配器忽略 Flash Shot 自身、透明窗口和普通窗口层级以外的窗口。选区使用窗口在桌面上的可见边界，并裁剪到虚拟桌面范围。

前台窗口截图通过 macOS 辅助功能 API 获取系统当前焦点窗口。适配器核对进程 ID 和窗口边界，只接受唯一匹配的可见窗口。辅助功能权限未开启时，界面提示用户在系统设置中开启权限。找不到匹配窗口时，Mac 设置窗口显示失败原因，用户可以重新发起截图。

窗口截图从已捕获的桌面帧裁剪选区。被其他窗口遮挡的内容不会从目标窗口单独读取。当前窗口识别不提供控件级识别。多屏坐标使用显示适配器的统一映射，混合缩放、重叠和旋转布局会返回不支持。

## 已取得的本机证据

- 窗口识别目标测试覆盖普通窗口层级、进程和几何匹配、重复匹配拒绝，以及辅助功能权限错误与录屏权限错误的区分。`cargo test --locked -p flash-shot-app --lib platform::window_inspector` 的 3 项测试通过，1 项需要真实窗口的测试默认忽略。
- 独立签名诊断应用在用户授权后调用真实窗口识别。Computer Use 激活自建的普通层级网格窗口，延时诊断显示 `PASS: named window, center hit and capture bounds match`。此结果验证该窗口的标题查找、中心点命中和截图边界一致。诊断未读取截图像素。
- 多次诊断未命中网格。无标题的窗口元数据检查确认一次命中来自覆盖网格的 ChatGPT 普通窗口。将诊断延时执行后，先激活自建网格，再检查成功。元数据检查没有读取其他窗口的标题或内容。
- 隔离产品应用使用真实截图工作流和独立配置目录。一次点击后出现截图工具栏，隔离性能记录显示截图帧为 3456×2234 像素，显示器数量为 1，截图帧准备耗时约 504 毫秒，覆盖层首帧耗时约 623 毫秒。未核对选区是否对应自建网格，也未检查该次截图内容。
- 本轮由用户在本机点击自建网格和隔离产品的 `Focused window`，确认截图选区覆盖彩色网格。此结果验证该次产品选区的目标；未保存或复制该选区，尚未核对输出文件的像素。Computer Use 观察到设置页全局快捷键注册成功，快捷键触发截图的结果见 [96 验收记录](96-macos-global-shortcut-acceptance.md)。
- `cargo test --locked -p flash-shot-app --lib missing_focused_window_ends_session_and_allows_retry` 通过。测试核对无匹配窗口时的失败原因、会话状态和重试。`cargo clippy --locked -p flash-shot-app --lib -- -D warnings` 与 `git diff --check` 通过。

## 提交与回归结果

代码提交 `9691c86b1dcb818322ff415d9f08a8824d18eaba` 已推送至 `main`。本机使用 Rust 1.100.1（ARM64）运行 `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets --all-features --locked -- -D warnings` 和 `cargo test --workspace --all-features --locked`。格式和严格 Clippy 通过；测试 913 项通过、0 项失败、1 项忽略。忽略项需要真实且已授权的可见窗口。

[Windows GitHub CI](https://github.com/bruceblink/flash-shot/actions/runs/51894683381) 针对该提交运行成功。作业 `rust`（`160443969877`）通过原生 MSVC、导出回归和脚本检查。条件性实验步骤跳过。

## 待验收事项

产品前台窗口截图仍需核对保存内容和失败后的提示。用户已确认本轮选区覆盖自建网格。辅助功能与录屏权限应分别验证。

多屏实机仍需验证相同缩放的双屏、负坐标、跨屏窗口和布局变化。混合缩放、旋转与重叠布局当前会返回不支持。正式菜单栏入口、产品快捷键触发截图、退出后释放快捷键及重新启动仍需验收。独立快捷键诊断结果见 [96 验收记录](96-macos-global-shortcut-acceptance.md)。
