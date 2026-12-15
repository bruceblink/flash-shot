# S2a 应用重启与双音源增益回读验收记录（2026-12-15）

- [PR #27](https://github.com/bruceblink/flash-shot/pull/27)：head `434d45c21fee131d1a54ed788460dd3dcb38a1d1`。
- [Windows CI #49455825866](https://github.com/bruceblink/flash-shot/actions/runs/49455825866)：完成、success；检出提交 `75f5fd4f624e1fd6ee07ed9c391db54a2f3bafb9`，检出树 `a076cd7a5b92ce6f8b2ee338e8bbcb979f501f69`。
- 合并提交 `d2f8da0aa06cd3f6a503fc4116d8993942c6c924`，合并树与检出树一致，临时分支已删除。
- 默认 725 项、全特性 885 项普通测试、11 项未授权拒绝与 11 项授权成功桌面测试、Release 打包和验证检查通过。
- [原生验收包](https://github.com/bruceblink/flash-shot/actions/runs/49455825866/artifacts/16840577289)，5066098 字节，独立下载核验 SHA-256 `552d36c9807c0a9b78dc4362f2385fcb51ca8eb48c698a7fea25716a3f401bb2`。

## 证据

两组 schema 13 原进程分别完成九项增益交互、十项音源切换、32 次隔离探测。schema 14 新进程从原设置文件通过生产加载器回读，观测 Automatic 增益 2 dB、Disabled 无控件、显式麦克风与系统声音对应增益、Automatic 恢复；双语原生截图复核通过。每组 16 次有序隔离探测（version/formats/devices/listing × 4），四次切换，未创建第二设置文件。独立核对前后设置文件 SHA-256、自然退出码 0、清理标记。

- 英文麦克风：PID 8216 → 5512；增益 +2 / -5 dB；设置哈希 `7974bec9f9d290241dfa2b8bd6160171f03e20a8e281461af3a07c60c34449c2`。
- 中文系统声音：PID 3476 → 9700；增益 -5 / +2 dB；设置哈希 `9f98506ab173b41049aa775fb507d1b173e8d93358c8c8e55d33edcc6b153117`。

## 结论及边界

S2a 已完成：控件与双语错误、鼠标键盘细调/快调/归零、真实共享锁失败及重试、独立音源切换、真实进程重启回读均有验收记录。仅使用隔离音源探测夹具，未发现或打开真实音频设备；未录制音频。S2b/S2c 仍开放，未发布 Tag 或 Release。
