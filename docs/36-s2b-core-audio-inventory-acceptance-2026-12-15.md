# S2b 原生 Core Audio 端点发现验收记录

日期：2026-12-15

[PR #31](https://github.com/bruceblink/flash-shot/pull/31) 已验收 squash 合并。只读端点发现通过；实际原生 WASAPI loopback 仍未验收。

- PR 头 `b49c1078cb531d03aa7770d43bf45e2e8b709abf`，CI 检出 `9510c08130b074aabd28918d6186424ffcc7d3c2`，合并提交 `21eb33025d0d9b666a57293a5c6593c20bb58d2b`；源码树 `0a8dde3b4dfb2452967b4268c79c313072b3cfbf` 一致，临时分支已删除。
- [Windows CI #49478234025](https://github.com/bruceblink/flash-shot/actions/runs/49478234025) 全部通过，固定 Rust 1.100.1 Windows x64 MSVC：732 项默认、897 项全特性普通测试，11 项未授权拒绝及 11 项授权原生桌面测试，格式、锁定检查、Clippy 和发布脚本均通过。新增端点身份与拒绝异常清单测试在两组普通运行中执行。
- [工件 16850261734](https://github.com/bruceblink/flash-shot/actions/runs/49478234025/artifacts/16850261734)：42263 字节，SHA-256 `ad9a3fec8d6e89f7faa6927ad51e5d6b9aba456530095b2d0aeb9ba9f887625f`，独立下载后摘要一致、17 项 ZIP 成员 CRC 正常。
- 实际 Windows Core Audio IMMDeviceEnumerator 元数据查询成功：flow=render，state=active，default_role=multimedia，active_endpoint_ids=[]，default_endpoint_id=null。没有活跃播放端点或多媒体默认端点。capture_performed=false、capture_verified=false、native_loopback_verified=false。该观察仅限本次托管 Windows 环境，不能推断其他 Windows 机器。
- 固定 Rust 1.100.1 Linux 隔离测试 3 项通过，隔离 Rust 1.99.1 Windows 交叉目标严格 Clippy 通过；固定 Rust 1.100.1 项目锁定检查通过，既有 Linux/manifest 警告保留。

原生发现接口只查询元数据，不激活 IAudioClient；与现有 FFmpeg 录制路径隔离。API 成功不等于真实音频设备可开启。先建立可独立验收的格式、PCM 包和后续传输边界，再在具备端点及明确授权的隔离 Windows 桌面验收物理 loopback。S2b 保持开放，S2c 不提前开始。
