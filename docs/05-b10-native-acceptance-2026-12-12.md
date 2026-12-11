# B10 导出临时文件所有权与清理 — 原生验收记录

验收归档日期：2026-12-12（北京时间）。CI 实际执行于北京时间 2026-12-12 00:02 至 00:16（UTC 2026-12-11）。

## 1. 已验收源码与交付

- 变更前 main：`8d75e85cda1d16dfe5b2af06f61683503f5a2976`。
- 候选提交：`127341b18ae521935556ff289e6fa18c19961153`。
- CI 实际检出合并提交：`f52200b2b58346f73d068bbb2660e7fab5f69c17`，父提交分别为变更前 main 与候选提交。
- 候选、CI 实际检出及最终 squash 合并的源码树均为 `3bee21e054c6203655d32746810368872e53699d`。
- 最终合并提交：[4b867a344a67e0e5af3ca4f597daf422a1101db5](https://github.com/bruceblink/flash-shot/commit/4b867a344a67e0e5af3ca4f597daf422a1101db5)；[PR #1](https://github.com/bruceblink/flash-shot/pull/1) 已关闭并合并，临时验收分支已删除。
- 通过的 [CI #48820451843](https://github.com/bruceblink/flash-shot/actions/runs/48820451843) 与 [作业 #150107540766](https://github.com/bruceblink/flash-shot/actions/runs/48820451843/job/150107540766)。所有作业步骤完成且结论为 success。
- 证据工件： [native-windows-validation](https://github.com/bruceblink/flash-shot/actions/runs/48820451843/artifacts/16542132462)，ID 16542132462，31,297 字节，保留 7 天。本记录从实际作业日志和工件元数据核验，不声称已下载并检查 ZIP 内部。历史日志、PR 审计说明与本记录提供长期追溯。
- [合并前最终验收评注](https://github.com/bruceblink/flash-shot/pull/1#issuecomment-7635107467)。

## 2. 实现和测试边界

在 [export_file.rs](../crates/flash-shot-image/src/export_file.rs) 统一单文件导出临时路径、独占创建、最多 32 次冲突重试、写入和同步、关闭句柄后替换、仅清理本次创建的临时文件及清理失败诊断。PNG 保留流式编码；JPEG/WebP 与独立标注文档复用相同语义。不增加第三方依赖、不改文件格式或版本。

确定性测试覆盖预存临时文件、并发独占预约、部分写入、同步、最终替换、清理错误、重试和回读；Unix 符号链接冲突测试在 Linux 运行。Windows 回归真实打开不允许删除共享的目标文件，核验替换失败、原始字节及预存临时文件不变、无本次临时文件残留、解除占用后重试成功。图像覆盖 PNG/JPG/JPEG/WebP，标注文档验证 JSON 反序列化回读。

本切片只处理普通 I/O 失败与单文件临时所有权，不承诺进程崩溃时两个项目成员整体原子更新，不改变 B8 最终目标覆盖授权。管理目录中的设置及历史索引持久化不在本切片。

## 3. 实际 Windows 验收

GitHub 托管 Windows Server 2025，日志 OS Microsoft Windows NT 10.0.26100.0。Rust stable 1.100.1（20ddd0171），宿主 x86_64-pc-windows-msvc；MSVC 14.52.37025，Windows SDK 10.0.26100.0，CMake 已定位。单一 PowerShell 进程初始化 MSVC x64 并确认实际 cl.exe/link.exe 路径。

| 检查 | 实际结果 |
| --- | --- |
| rustfmt | 通过 |
| workspace all-targets all-features locked check，显式 MSVC 目标 | 通过 |
| workspace all-targets all-features locked Clippy -D warnings，显式 MSVC 目标 | 通过 |
| domain/image 全特性 locked 测试 | 67 + 40 通过 |
| app 全特性定向 annotation_document / quick_save / editable_project | 5 + 13 + 1 通过 |
| 默认特性 workspace locked 测试 | 13 + 434 + 67 + 1 + 40 + 62 = 617 通过 |
| 安装包 ValidateOnly、Inno 语言获取、打包、manifest、tag、资产验证与 Release 验证脚本、Python 发布说明测试 | 通过 |

定向 126 次与默认工作区 617 次合计 743 次测试通过，有重复测试，不代表 743 个唯一用例。所有上述 Rust 测试命令均为退出码 0，未报告失败或 ignored。全特性完整 workspace tests 并未执行。

实际作业日志确认以下三项测试在全特性定向测试中均执行并通过；默认特性工作区测试也再次执行并通过：

- `export_file::tests::windows_destination_without_delete_sharing_is_preserved_and_retryable`
- `image::tests::windows_image_exports_preserve_locked_destination_and_retry`
- `app::workflow::tests::annotation_document_save_preserves_locked_destination_and_retry`

首轮 [CI #48820114144](https://github.com/bruceblink/flash-shot/actions/runs/48820114144) 在 PowerShell host 校验失败，未执行源码测试，不计作通过。修正 host 匹配后，第二轮完整成功。作业日志提示若干既有 Actions Node.js 20 运行时弃用，非本次失败；留待既定工程治理阶段处理。

## 4. 独立证据与限制

Sprite `flash-shot-b10-20261211` 的先前 Linux 定向 124 次测试、核心库严格 Clippy 及 Windows MSVC 核心库交叉检查均通过。随后同一候选使用 Rust stable 1.100.1 重新执行领域 67、图像 39 项 Linux 测试与严格 Clippy、格式检查，全部通过；核对 5 个 Rust 文件 SHA-256 与 CI 工作流内容，实际候选一致。Linux 原工作区全特性检查仍有既有 Windows 专用 dev-tools 编译问题；没有将 Linux 交叉检查当作原生执行。

本轮不声称完成 B3 保存对话框、真实窗口取消/重试、多屏、高 DPI、真实音频或 Release 打包发行验收。未创建标签、未发布新版本。B10 合并成功后，仅更新计划与本验收文档；下一未完成切片为 B3。主线后续 CI 与各切片验收独立记录。
