# S2c 风险矩阵归档与收尾（2026-12-18）

基线：`6306c4425d411a9a954e0726c4c45935e44655b2`。目的：关闭主线计划中的 S2c-R 证据归档切片，而非关闭 S2b/S2c 整体。复核现有验收记录、最新生产编排与 Windows 质量脚本；本次不重新执行物理捕获、不修改代码、门禁或版本。

## 已有证据及剩余边界

- **准备/取消：** `native_audio.rs::run_session` 在准备前、准备后及子进程创建后检查取消。确定性 `s2b_native_recording_prepare_spawn_and_start_fail_cleanup` 覆盖预先取消及 Prepare/Spawn/Start 故障；[不可用端点](78-s2c-unavailable-endpoint-startup-retry-acceptance-2026-12-17.md) 是真实 GetDevice 失败、目标保护和合成重试，不是物理设备拔出。准备或启动期间的真实设备阻塞及 UI 取消时序留 S2b-W2/S2c-W3。
- **进程创建失败：** [创建失败验收](82-s2c-ffmpeg-spawn-failure-acceptance-2026-12-17.md) 覆盖管道已准备、可执行文件不存在、有/无目标、唯一 Failed、资源回收及健康重试。
- **已创建进程提前退出：** [提前退出合同](83-s2c-ffmpeg-early-exit-contract.md) 的四种实际 FFmpeg 零/非零退出码、有/无目标场景已通过 [PR #59](https://github.com/bruceblink/flash-shot/pull/59) 对应 [CI #50192616010](https://github.com/bruceblink/flash-shot/actions/runs/50192616010)，Rebase 合并为 `3bb9406b5c85eff236fa3d11684ccd58b70750aa`。本次重新读取 CI 原生质量步骤成功、工件 17181580005 元数据与 head `9036b717235062b822df78844e23cd30f74d163c` 一致；摘要 `sha256:d50d837de4852854138ab392467bfdae49113c9244741ddd6118899ee12316eb`，未重新下载解包。当前主线与该合并提交仅有 Markdown 差异。并发 Start/子进程错误由 `s2c_start_failure_retains_concurrent_child_exit_error` 保护。
- **Start 与活动读取故障：** [Start 失败](80-s2c-native-audio-start-failure-retry-acceptance-2026-12-17.md)、[已有目标保护](81-s2c-native-audio-start-failure-existing-destination-acceptance-2026-12-17.md) 和 [读取故障](76-s2c-native-audio-read-failure-retry-acceptance-2026-12-17.md) 覆盖合成 PCM 注入与真实 FFmpeg，已有文件不变、无成功回执、资源清理、同路径或隔离目录健康重试。真实 WASAPI Start、已禁用端点和录制途中设备断开仍待 S2c-W3。
- **停止/排空：** [EOF 停止](74-s2b-native-recording-eof-stop-acceptance-2026-12-17.md) 已验证合成媒体及自然 EOF；确定性 drain/EOF 超时、失败回执、缺失正视频进度拒绝成功仍由 `s2b_native_recording_drain_timeout_cleanup_and_finalization_failures` 与 `s2b_native_recording_eof_timeout_and_failed_receipt_after_exit_are_rejected` 覆盖。禁止发送 q 替代自然 EOF。真实音画、非零增益、带音频暂停/恢复由 S2b-W1/W2。
- **未确认清理/终止事件：** `execute_session` 先 abort、释放子进程，再等待实际音频 join。外部独立等待有界；未知或未确认资源保留所有权与 staging，不宣称成功或强制解除准入。参见 [B6b2 探测清理重试](24-b6b2-probe-cleanup-retry-acceptance-2026-12-14.md) 和 [B7 终止状态恢复](25-b7-terminal-recovery-acceptance-2026-12-14.md)；它们是既有生命周期与终止状态的证据，不替代原生 COM 永久阻塞或实际硬件异常。真实异步取消、实际设备故障、默认录制 UI、真实音画增益与同步统一留阶段 3。

## 后续动作与判定

现有合成范围内没有为重复故障分类新增代码的必要；未覆盖的真实设备/默认产品路径不能用进一步合成变体代替。按 [实际音频操作者验收](33-s2b-operator-audio-acceptance.md) 与主线 S2b-W1/W2、S2c-W3、S2-Q 继续。若缺物理设备或授权，保持 BLOCKED；不修改既有授权、零增益和 EOF 规则。

S2c-R 的证据归档及风险分配完成。S2b/S2c 仍为部分验收；不新增版本或将合成测试宣传为全量音频验收。下一切片 CP1a（平台截图/显示公共边界）不依赖物理音频。
