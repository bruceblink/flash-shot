# S2b 有界 PCM 进程内传输验收记录

日期：2026-12-15

[PR #35](https://github.com/bruceblink/flash-shot/pull/35) 已验收 squash 合并。

- PR 头 `fa06132b38cdc74f850a867e7330ec5981b323c6`，CI 检出 `11bf287a66b83aeb22a52eb4fb38b6725b1dab09`，合并提交 `a9f0bd56d8ce0ac9552d4a4abe1dd82eb29b8ce4`。实际 Git fetch 验证合并树、候选树与 CI 环境文件所载树均为 `d8fa87f5265fc31f5623ebc2becb41c9e9cb8c55`。
- [Windows CI #49544835299](https://github.com/bruceblink/flash-shot/actions/runs/49544835299) 全部通过。固定 Rust 1.100.1 Windows x64 MSVC：756 项默认、922 项全特性普通测试，11 项未授权拒绝及 11 项授权原生桌面测试。八项新增传输测试均在两个普通测试矩阵执行成功。
- [工件 16883270331](https://github.com/bruceblink/flash-shot/actions/runs/49544835299/artifacts/16883270331)：42080 字节，SHA-256 `72f15c9b2875e6f13f4e205f2ad45f74280b1a00f54d507fdaf9efdabbd25fe1`，独立下载后摘要一致，14 个 ZIP 成员 CRC 正常。
- 50 轮 600 包本地压力回归、固定工具链隔离及项目锁定检查已通过。FIFO、双重容量上限、背压、所有权返回、取消及正常排空已验收；限制仅覆盖入队 PCM payload，不是进程总内存。
- 本次未打开真实音频设备；前序无活跃 render endpoint 的物理采集阻塞不变。未验证 Windows named pipe、FFmpeg 实时传输或音视频时间轴。

下一独立切片：Windows 命名管道连接、有限等待、取消及字节传输；其后验证真实 FFmpeg 合成 PCM 实时往返并接入编排、时间轴和暂停恢复。S2b 保持开放。
