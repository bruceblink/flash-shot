# S2a 增益持久化验收记录（2026-12-14）

- [PR #23](https://github.com/bruceblink/flash-shot/pull/23)，候选 07ce0de8af4f93ebf6802914091aab9ec98e0211；基线 59d7263ebad164cb9b08a8ab86575a7325b85d9d。
- 合并提交 1ef40f1e8a40e5d8789bf24917de329fc03bc04a；合并树及原生测试树 4bc1922b3483b8367cf0f919e8cfa5d28c8ce3a4。临时分支已删除。
- [CI #49315065179](https://github.com/bruceblink/flash-shot/actions/runs/49315065179)，实际检出 0032d75f4b298c2d5bfa901a2446e934f9e6f40a，success。
- [工件 16766861929](https://github.com/bruceblink/flash-shot/actions/runs/49315065179/artifacts/16766861929)，40430 字节；上传日志及工件元数据 SHA-256 7b4944230dfa7ba02e25d39fdf8ac367a720ec76ba4b5b939f0f875b1bedfd9a。本次未独立下载工件。

默认 724 项、全特性 875 项普通测试通过，11 项未授权桌面测试按预期拒绝，授权复验全部通过。两组均实际执行四项 S2a 回归：独立音源设置及重载、写入失败、夹紧/零步长不写入、真实 Windows 共享锁拒绝替换及解锁重试。候选 settings 成功保存后才替换内存状态。此记录不代表已完成真实窗口交互、重启、音源切换或物理音轨验收。未修改发布版本。
