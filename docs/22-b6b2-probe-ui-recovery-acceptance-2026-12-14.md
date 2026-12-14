# B6b2 探测 UI 恢复验收记录（2026-12-14）

- [PR #19](https://github.com/bruceblink/flash-shot/pull/19) 最终候选 73e5bdb71bff82ac8bd6c62a66b326f34e7d7d39；基线 7f3379e6bcc8752946cb63ead2cdbbb5c958280d。
- 合并提交 a0c134b93de5ba5a447eb4a878850731a74a4de1；验收及合并树 02d3953aa0a7b58e3d8bd7930121e7e7a74ebda1；临时分支已删除。
- [CI #49223020752](https://github.com/bruceblink/flash-shot/actions/runs/49223020752) 实际检出 5f085bc2c9e9a0395b9d6660e7b107cdfcf93bcb，success。
- [工件 16722722276](https://github.com/bruceblink/flash-shot/actions/runs/49223020752/artifacts/16722722276)，690179 字节，上传记录 SHA-256 4ef7f3dbf689ef668eaae144c8f2baca31d005517e7fb9468bc30122893a7269。未独立下载或重新解码工件。

默认工作区 712 项、全特性 863 项普通测试均通过，各显式忽略 11 项原生测试；拒绝无授权桌面访问及 11 项授权复验通过。新增精确请求归属回归在两组通过。Windows MSVC、严格 Clippy、真实 FFmpeg 9.1 支持检查、5344 字节合成 MP4 完整解码、四种录屏 Quit 专项及发布脚本通过。

此切片解决 Quit 后的迟到 UI 回调和忙状态恢复，不释放后台资源许可，不清除未确认资源故障。实际支持/音频查询进行中 Quit 的原生 UI 证据、永久未确认资源恢复与 B7 仍开放。未发布新版本。
