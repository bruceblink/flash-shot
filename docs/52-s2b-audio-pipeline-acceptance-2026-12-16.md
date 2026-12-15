# S2b 采集与 PCM 管道联合生命周期验收记录（2026-12-16）

- [PR #39](https://github.com/bruceblink/flash-shot/pull/39)，已 Squash 合并；head fddbc88eee903a6cee614d84e3848f0f72313cb1，测试检出 9fcddb2a618d70bc70ed1edaea0bdda49dd9a789，main c25d834d029dfeb4313ced91ccc8a0956860fa6b。
- [CI #49566150990](https://github.com/bruceblink/flash-shot/actions/runs/49566150990)，Windows 10.0.26100、MSVC、Rust 1.100.1；781 项默认、947 项全特性普通测试，11 项授权原生测试、11 项未授权 guard、普通隔离门禁通过。两矩阵均实际执行七项联合生命周期测试，包括真实命名管道精确字节及 EOF，采集端为模拟设备。
- 工件 16891939373，SHA-256 754efac01bca49e5bc38032e9e973c6036d9acb5d55ef8091c1b4f20dd1fa304；独立下载、核对 14 项 CRC 和测试日志。合并树 43358c462185a8ef9c3d5b7b04b557e2d071e670 与 CI 检出树一致。
- [验收评注](https://github.com/bruceblink/flash-shot/pull/39#issuecomment-7753247865)。未声称真实设备或生产录制产物验收。
