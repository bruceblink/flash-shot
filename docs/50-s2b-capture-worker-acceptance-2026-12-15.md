# S2b 原生采集 Worker 验收记录（2026-12-15）

- PR：[38](https://github.com/bruceblink/flash-shot/pull/38)，已 Squash 合并。
- Head：86867337772f840329fb48e92e30b044cf3d37ae；测试检出 SHA：345ac749158847d1e2612479e1fb72928df060cc；合并 main：a06915fb6c8fa6611d4161fe390ee92fea223c8c。
- [CI #49556635017](https://github.com/bruceblink/flash-shot/actions/runs/49556635017)，Windows 10.0.26100、MSVC、Rust 1.100.1，全部步骤通过。默认 774、全特性 940 项通过；两矩阵均执行新增七项 Worker 回归；11 项授权原生测试和 11 项未授权 guard 通过，普通矩阵原生测试隔离通过。
- 工件 16887197504（native-windows-validation），SHA-256：7af31d9b39afda15c360426933ff995ecf4385dec1ee240347a8efdb42b45cdb；独立下载、校验全部 13 项 CRC、核对 environment/test/native-gate。合并树 569512727f846ed7d73b3629dbc730bb063021ff 与 CI 检出树一致。
- [验收评注](https://github.com/bruceblink/flash-shot/pull/38#issuecomment-7738486612)。独立 Worker 合同已验收，物理音频设备、生产录制、音画同步未验收。
