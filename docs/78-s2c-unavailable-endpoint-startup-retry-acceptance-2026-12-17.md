# S2c 不可用 Core Audio 端点启动失败与重试验收记录（2026-12-17）

- [PR #52](https://github.com/bruceblink/flash-shot/pull/52) 通过 Rebase 合并；验收 head `0ccf6e82fbbf1261cd7c36d123b01da168deabbc`，合并主线 `342ccd28e3dcd65ac7f4634a0e3b36a4df3b5c2a`，CI 与合并树均为 `f833bfc519b7466f24541c58ab59af7de98199db`。
- [Windows CI #50037801750](https://github.com/bruceblink/flash-shot/actions/runs/50037801750) 成功：801 项默认、976 项全特性普通测试、11 项授权原生桌面测试通过；243 条必检回归断言独立重放通过，fmt/check/clippy 成功。
- 独立下载工件 17109080145，SHA-256 `babc1de4cb50918a052cc7f7cdd7ec0f883f275f26ccede0f2e44ce3911bd48f` 与 GitHub 一致、ZIP CRC 通过。见 [最终验收评论](https://github.com/bruceblink/flash-shot/pull/52#issuecomment-7807716318)。

托管 Windows 的实际 Core Audio 活动 render 端点数为 0，无多媒体默认端点。两次不存在的 GUID 查找均返回 WASAPI GetDevice HRESULT 0x80070490；分别在 5 ms 内完成失败回执、Worker join、资源释放和 staging 清理，只有 Failed 事件，未发布结果。已有目标文件内容与 SHA-256 `35e0dd34edbb85e45f2b90b93c4c49fcc02eeacd0303906848c013b818c928a1` 不变。

换用健康合成 PCM 后在原来不存在的目标路径重试：155 个 packet、74400 帧、148800 字节；AAC 1.55 秒、H.264 1.533333 秒。独立 FFprobe 精确轨道时长一致，FFmpeg 全解码通过；Linux 解码原始 74752 帧，按轨道时长裁剪为 74400 帧。媒体 SHA-256 `9e35dd1f9cc552db84fdfe6e7f22d951d100cb9c9cf2245c939a7a9e7b17f800`。已有 S2b/S2c 合成媒体与读取失败专项同时通过。

未验收物理设备、已存在但禁用端点、设备拔出、真实音画同步、增益、暂停恢复及 UI 录制路径。
