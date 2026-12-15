# S2a 原生增益交互验收记录（2026-12-15）

- [PR #24](https://github.com/bruceblink/flash-shot/pull/24)，候选 583f08115110d79aa9e5c4396aeae0ea643af363；基线 a11bdd65dfe93626818c0b9e6ca415d8b260d07f。
- 合并提交 1817f5bf0a722bb0c37a741143af83d65fef444b；合并树与原生 CI 检出树 f056952ead2a1638ce1afd5c43edc69958784e66 一致。已核验临时分支删除。
- [CI #49426066502](https://github.com/bruceblink/flash-shot/actions/runs/49426066502)，实际检出 0ee6a68ee50baafcb25ced11b4bc75521d1c843a，success。
- [工件 16827139036](https://github.com/bruceblink/flash-shot/actions/runs/49426066502/artifacts/16827139036)，2054912 字节；独立下载验证 SHA-256 bc8c52f454c627de8ec3b20baa4f3fa41176f4e7e30321afff4ef7bf8f787d87 与上传日志一致。

默认 724 项、全特性 880 项普通测试通过，11 项未授权桌面测试按预期拒绝，授权复验全部通过。格式、Clippy、原生 release 编译及发布包装回归通过。真实英文麦克风及简体中文系统声音的 Automatic 无设备夹具，各执行七个输入动作；观察值 1、7、6、5、0、0、1 dB。锁定 settings.json 后保存失败，原字节和独立音源值不变，两个语言的错误截图均已目视核对；解锁后成功重试，独立回读分别为 (1,-6)、(-6,1)。两个进程自然退出 0，清理报告四项均通过。

[先前失败 CI #49423254787](https://github.com/bruceblink/flash-shot/actions/runs/49423254787) 的中文导航观测超时。修复使队列提交和独立响应共享操作期限，并增加四项确定性回归。通过本次真实 Windows 复验；底层响应延迟成因未完全确立。不重放输入或删除检查。

S2a 保持开放：Shift 鼠标快调及释放、同一窗口音源切换、实际应用重启读取独立增益仍需验证。未打开真实音频设备，S2b/S2c 和正式发布未验收。
