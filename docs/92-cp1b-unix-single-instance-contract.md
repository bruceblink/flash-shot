# CP1b Unix 单实例启动锁要求

## 术语与命名

| 名称 | English / 标识符 | 职责 | 不包含的职责 |
| --- | --- | --- | --- |
| 单实例启动锁 | Unix single-instance lock / `SingleInstance` | 在 macOS 和 Linux 进程启动前领取一个用户级文件锁 | 不负责窗口激活、进程间消息或权限申请 |
| profile 根目录 | Profile root / `FLASH_SHOT_PROFILE_DIR` | 为隔离验收指定配置、数据和锁文件的共同根目录 | 不改变正常用户数据目录的发现规则 |
| 锁文件 | Lock file / `flash-shot.lock` | 提供稳定的文件路径并由打开的文件描述符持有内核锁 | 不保存用户设置、截图或访问凭据 |

## 范围与原因

基线为 `c6c3eefb812f99b4e9d860c6c3a2efcb8c71195`。此前非 Windows `SingleInstance::acquire` 总是返回成功，第二个进程可以继续初始化诊断和 GPUI。该行为不能表示 macOS/Linux 已支持完整桌面功能，也不能保证单实例。

本切片只补 Unix 组合根的启动互斥：

- 使用 `FLASH_SHOT_PROFILE_DIR/data/flash-shot.lock`，或系统应用数据目录中的同名文件。
- 以非阻塞独占 `flock` 领取锁。已有进程持有锁时返回 `Ok(None)`，组合根按现有逻辑直接退出。
- 文件锁失败返回原始 I/O 错误；不能把目录不可用、权限错误或未知系统错误当作第二实例。
- `SingleInstance` 持有打开的文件，释放对象时显式解锁并由文件关闭完成最终释放。
- Windows 命名互斥体、窗口、捕获、剪贴板、快捷键、权限和进程间通信保持不变。

## 验收条件

在 Unix 宿主上执行：

```sh
cargo test --locked -p flash-shot-app single_instance
cargo fmt --all -- --check
```

测试确认以下结果：

1. 首个锁所有者可以创建嵌套目录并取得锁。
2. 同一进程中第二次打开锁文件得到 `None`，不会阻塞。
3. 独立子进程持锁时，竞争进程得到忙状态。持锁进程退出后，第三个进程可以取得锁。测试使用临时目录，父进程限制等待时间，并在失败时回收子进程。
4. 父路径是普通文件时保留目录创建错误，不返回成功。

这组测试直接调用锁实现，验证 Unix 内核文件锁和进程退出后的释放。组合根的系统目录选择未通过此测试验证。真实 Mac 窗口可见、输入焦点、生产应用关闭和重开、桌面捕获及最低系统版本仍需按 CP1b 验收。
