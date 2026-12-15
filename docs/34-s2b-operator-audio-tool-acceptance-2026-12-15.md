# S2b 操作员音频验收工具原生验收记录

日期：2026-12-15

## 结论

[PR #30](https://github.com/bruceblink/flash-shot/pull/30) 已验收并 squash 合并。该切片完成工具及产物门禁，不完成物理音频验收。继续 S2b，S2c 保持未开始。

- PR 头 `d2725098bb9069933251d49810d9afa5bb4ad642`；CI 检出 `843267463b78c9a2eeee70e5c2d309a99245e9aa`；合并提交 `9ecc7893c328e144eea341a9cdcc4fd8e30e7ce9`。源码树 `b7c5943b92d556c7d2e99b3067aec273e7cbfd3a` 一致，临时分支已删除。
- [Windows CI #49471724899](https://github.com/bruceblink/flash-shot/actions/runs/49471724899) 全部成功：固定 Rust 1.100.1，Windows x64 MSVC，729 项默认和 894 项全特性普通测试，11 项未授权拒绝与 11 项授权原生桌面测试。格式、锁定检查、Clippy、Release EXE 构建及发布脚本通过。
- [工件 16847044475](https://github.com/bruceblink/flash-shot/actions/runs/49471724899/artifacts/16847044475)：307853 字节，SHA-256 `0995145aa04701075fc2e75d7f746a4b12b6dcd8992aaad531b6ea3e75b88318`；下载后摘要一致，75 项 ZIP 成员 CRC 正常。
- FFmpeg 9.1 essentials SHA-256 `ed8f66cb877087a96f5bbb40a2944f0e764f2ad8870d5cb647360d912e62bc07`，FFprobe SHA-256 `df0199f606faa88e9ad192732a7c3987acfb647663534c297772e17730611a08`，EXE `9d50dc8b85380c02324efc672711eb25cfaf538c13353f0f32463c68400951cf`。
- 实际生成合成 H.264/AAC MP4，48000 Hz、单声道、1 秒 AAC；两流全解码通过，静音门禁拒绝；合成静音 MP4 被音频门禁与双流解码拒绝。独立 Linux FFmpeg/FFprobe 7.1.6 复查 AAC 正例（11104 字节，SHA-256 `e3b3918fbe06a42ab3e1d58e7fd12e824da1252b466e41cb6c11dfcde20622f2`）及静音反例（1849 字节，SHA-256 `90637b3b529cd710db825a6ddd0f0944eca6a97083a480fdf9a074f06a4aea65`）通过。测试报告明确 `physical_capture_performed=false`。
- 原生 Display 1024×768，2.466667 秒，164692 字节，SHA-256 `917e61209388e799abc0d269ad5766d8916cd7aa9b8502f167ce4dc8fa75e008`；Region 640×360，2.333333 秒，62759 字节，SHA-256 `fb34abd4dca364c8ad284d6c6b8b0ff07c280a1afc4b2d96d73e724df649eb82`；Window 400×300，2.666667 秒，3433 字节，SHA-256 `9f4a1063f70df7908344200663f4dd420600cdb1b90adaa521be29a1d1d7c7d6`。全部独立摘要、全流、完整解码、正进度、pause/resume、worker join、唯一产物及无 staging 验证通过，夹具自然退出 0。
- 本地 140 项隔离回归通过（1 项外部夹具被过滤），额外实际 FFprobe JSON 解析 1 项通过，隔离 Windows 交叉目标严格 Clippy 通过；固定 Rust 1.100.1 锁定 Linux 项目检查通过，保留既有警告。

## 保留边界

操作员工具需要显式授权、确切音源、新建证据目录；拒绝托管 CI 或非 Windows 音频采集。实际设备、可听内容、增益和音画连续性仍未验证。PR #29 发现该托管安装无已列出麦克风候选且 FFmpeg 无 WASAPI 输入。原生 Windows render endpoint 发现、loopback PCM 接口和传输生命周期须分切片验证；不得通过虚构设备、更换为合成音轨或取消门禁关闭 S2b。
