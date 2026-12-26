# CP1b 同进程窗口关闭与重开探针

## 范围

独立 GPUI Kit 探针显示按钮、计数和弹出层。操作员可以关闭窗口，再通过菜单中的 `Reopen probe` 在同一进程内打开窗口。关闭窗口后进程保持运行。`Quit probe` 退出进程。探针不读取桌面、用户设置或截图数据。

## 验收步骤

在 Apple Silicon Mac 的交互终端中，使用干净的已提交源码运行：

```sh
python3 .github/macos-host/window_probe.py --allow-desktop-access
```

操作员观察计数初始为 0，点击主按钮后为 1，并打开弹出层。点击 `Close probe window`，确认窗口消失且进程仍在运行。通过 `GPUI Probe` 菜单选择 `Reopen probe`，确认窗口重新出现、计数为 0，点击后变为 1。选择 `Quit probe` 退出。脚本启动两次独立进程，每次均要求操作员确认上述结果，并检查进程正常退出。

不加 `--allow-desktop-access` 时只构建并检查 ARM64 Mach-O。脚本保留 `same_process_reopen_verified=false`。交互模式只有在两次进程内的关闭和重开均获操作员确认后才设置该字段。拒绝、超时或进程提前退出会使验收失败并清理进程。

此结果只覆盖独立探针。生产应用窗口、实际最低系统版本、截图权限和生产截图流程仍需各自验收。自动测试检查脚本流程，不能证明窗口实际可见。

## 自动检查

```sh
python3 -m unittest discover -s .github/macos-host -p 'test_*.py' -v
cargo test --locked -p flash-shot-gpui-kit-spike
cargo fmt --all -- --check
```
