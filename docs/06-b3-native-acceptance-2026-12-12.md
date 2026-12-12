# B3 可编辑项目完整保存 — 原生验收记录

验收归档日期：2026-12-12。最终 CI 实际执行于 2026-12-12 UTC 01:57 至 02:11 左右，详见作业时间戳。

## 1. 源码与交付身份

- 变更前 main：`b837c2f04978c2e7c9535acf855724c39df6ed59`。
- 验收候选：`e82f5c937376b21619fcffc5337d03e6cc90260b`。
- CI 检出：`af1cd5b5eb42fb668eae6d4405efdc085efe51ce`，父提交分别为上述 main 和候选。
- 候选、CI 检出与最终 squash 合并的源码树一致：`dd7c6b15650598eba1b1b22bfddfdc0a924cd1a0`。
- [PR #2](https://github.com/bruceblink/flash-shot/pull/2) 已合并并关闭；[最终合并提交](https://github.com/bruceblink/flash-shot/commit/9100624db53d0b172ca184af83d57331fabeda04) 为 `9100624db53d0b172ca184af83d57331fabeda04`；临时验收分支已删除。
- [最终 CI #48916144652](https://github.com/bruceblink/flash-shot/actions/runs/48916144652)；[实际作业 #150443511390](https://github.com/bruceblink/flash-shot/actions/runs/48916144652/job/150443511390)；[合并前审计评注](https://github.com/bruceblink/flash-shot/pull/2#issuecomment-7642066810)。所有作业步骤均成功。

## 2. 实现范围

2026-11-14 未提交补丁未能恢复。本次基于 B10 重新实现 [project_save.rs](../crates/flash-shot-app/src/app/workflow/file_io/project_save.rs)。两个新成员先写入独占暂存目录，复用 B10 的单文件同步和临时所有权语义。旧 PNG 经同步备份后发布；附属文件替换失败时恢复旧 PNG 或删除本次新建 PNG。恢复失败保留原始备份并报告路径。保留既有 PNG 和 JSON schema 1、坐标与覆盖确认交互，不新增依赖。进程内保存序列化不能代替跨应用锁；不承诺进程崩溃期间双文件整体原子性。B8 扩展名改写和成组覆盖授权仍独立待完成。

## 3. 自动化验收

Windows Server 2025（NT 10.0.26100.0），Rust stable 1.100.1、x86_64-pc-windows-msvc，MSVC 14.52.37025，Windows SDK 10.0.26100.0。Rustfmt、全工作区全目标全特性 locked check、严格 Clippy -D warnings、显式 MSVC 目标构建和 Release dev-tools 构建均通过。

| 范围 | 通过 |
| --- | ---: |
| domain + image 全特性 | 67 + 40 |
| annotation_document | 5 |
| quick_save | 13 |
| editable_project | 13 |
| open_image_project | 1 |
| annotation_project | 2 |
| 默认特性 workspace | 626 |

141 次定向及 626 次默认工作区测试合计 767 次通过（有重复）。全特性完整 workspace tests 未执行。真实锁定附属文件测试 `editable_project_windows_locked_sidecar_restores_png_and_retries` 在两组测试中均实际执行并通过。新增文件名、覆盖确认规则及参数权限测试在全特性定向组实际执行。B10 原生回归、既有安装包 ValidateOnly、Inno 语言、打包、manifest、tag、资产、Release 验证及 Python 发布说明测试全部通过。未创建发布标签。

此前独立 Linux 135 次定向及相关回归通过；后续 9 项 editable_project 重跑和精确源码规则独立探针通过。Linux dev-tools 完整工作区不作为 Windows 验收替代。

## 4. 实际原生桌面验收

GitHub 托管交互会话 2（UserInteractive=True），English/dark，单屏 1024×768、96 DPI / 100%。Release 二进制 SHA-256：`88c39c2ca268199dc39c5653bb02baa89d05d062265cc316bd1b623fcd6c4273`，21,119,488 字节。源图为 960×600 黑白棋盘，标注文档含红色线段（ID 1，从 (80,80) 到 (360,180)）。只使用本次隔离项目，不使用系统剪贴板。

- 真实 Save As 取消：原始项目逐字节不变；编辑窗口与标注保留。
- Confirm Save As 拒绝覆盖（No）后取消：原始项目逐字节不变；编辑器保留。
- Confirm Save As 确认覆盖（Yes），附属文件持有不含删除共享的真实 Windows 句柄：应用显示 Access is denied (os error 5)，原文件逐字节恢复，无暂存残留。
- 解除句柄后同一编辑窗口再次确认覆盖：保存成功，源 PNG 与目标 PNG 像素完全一致，标注文档完全一致。
- 关闭并经生产历史图像读取路径重新打开目标：选区与标注一致，实际回读像素完全一致。
- 清理：会话 idle，overlay_count=0、pinned_count=0、visible_process_windows=0，无待处理 teardown，capture_preflight_ready=true，输入释放，进程 8968 退出码 0。

机器报告 schema_version=35，status=passed，所有 project_save 必要布尔值均为 true。保存与重开像素指纹 `868d97350a4f5325` 一致。本轮独立解压并重新解码归档中的 source.png 和 target.png（960×600），两个 PNG 原始字节、像素均一致，SHA-256 `238ee065a86fbd09505a8ca246bb4ad03fb3ed402c8e10f0dfc44bc465151cde`。两份 JSON 原始字节、schema、标注内容一致，SHA-256 `3a39b0c53d105253b874b2e133fbd6dff75c7ef5a23e61e0bee3e5bbde54251c`。

## 5. 工件与历史失败

[完整原生验收工件](https://github.com/bruceblink/flash-shot/actions/runs/48916144652/artifacts/16591797166)，ID 16591797166，737,980 字节，保留 7 天。下载 ZIP SHA-256 `7fd6ea801cafa93964509286e0f51c4847766dc624b1b66bb2616dac8906a323` 与 CI 一致，64 个成员 CRC 检查通过。包含 report.json、binary-identity.txt、desktop-preflight.txt、process-exit.txt、ui-status.txt、实际产物、诊断及 21 张截图。已查看关键截图，包括 01、02、03、05、06、08、09、11、12、13（文件名见 report.json）。拒绝、错误、成功和重开均有实际窗口证据。

历史验收 [48880216513](https://github.com/bruceblink/flash-shot/actions/runs/48880216513) 通过文件系统自动化；[48884439331](https://github.com/bruceblink/flash-shot/actions/runs/48884439331) 因验收代码 Clippy 失败；[48907192560](https://github.com/bruceblink/flash-shot/actions/runs/48907192560) 因文件名隐藏扩展名识别失败；[48914139218](https://github.com/bruceblink/flash-shot/actions/runs/48914139218) 因覆盖确认提示正文不可通过 HWND 文本枚举获取而中断。后续修复限定在验收工具、日志和识别规则；最终 CI 重新实际执行完整门禁，不沿用历史失败作为成功证据。

专项桌面验证由 `acceptance/b3-` 同仓库 PR 触发，必须是隔离交互式 GitHub 托管 Windows 桌面，保留严格窗口归属、输入授权和目标路径回读。主线普通 CI 不重复运行该专项；后续 B8 需增加其自身实际覆盖授权场景。此记录不证明高 DPI、多屏、中文 shell、所有主题、音频或发布验收。既有工程治理 Q1a/Q1b 未整体关闭。

## 6. 合并后主线复验

[主线 CI #48917660823](https://github.com/bruceblink/flash-shot/actions/runs/48917660823) 于 2026-12-12 UTC 实际执行并成功结束；[作业 #150448606832](https://github.com/bruceblink/flash-shot/actions/runs/48917660823/job/150448606832) 全部步骤为 success。

实际检出提交为 `9100624db53d0b172ca184af83d57331fabeda04`，源码树为 `dd7c6b15650598eba1b1b22bfddfdc0a924cd1a0`，与合并前通过完整桌面验收的源码树完全一致。Rust 1.100.1 x64 MSVC、MSVC 14.52.37025、Windows SDK 10.0.26100.0。全特性 locked check、严格 Clippy、141 次定向测试、626 次默认特性工作区测试和安装包及发布脚本检查均通过；合计 767 次 Rust 测试执行（存在重复）。日志确认 B3 锁定附属文件测试在定向组和默认工作区组均实际执行并通过，文件名及覆盖确认规则测试也通过。

[主线自动化验收工件](https://github.com/bruceblink/flash-shot/actions/runs/48917660823/artifacts/16591459045)，ID 16591459045，21,777 字节，CI 日志记录 ZIP SHA-256 为 `9717b58c1729609211ad52630205f8b8b917960ad000aa5e5f812251eca0fe00`。本节结果基于实际作业日志和工件元数据。主线普通 CI 未重复运行 B3 专项桌面交互；真实桌面通过证据仍为第 4 节中同一源码树的验收 PR。

主线后续 `e932c8780c142bb4649f4c93df59b5ee67e39e4f` 相对合并提交仅新增或修改三份文档；没有运行时源码、依赖或工作流变更。验收 PR 已合并，验收分支已删除；核查时唯一远端分支为 main，开放 PR 为 0。B3 验收交付闭环完成。B8 为下一独立切片，不重复合并 B3。
