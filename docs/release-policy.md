# Flash Shot Release 规范

生效日期：2026-12-13。适用于所有后续正式版本。本文为发布顺序、门禁和证据的唯一规范；[Windows 分发与部署手册](windows-distribution.md) 负责操作命令，[主线开发计划](01-development-plan.md) 负责发布阻塞事项，[CHANGELOG](../CHANGELOG.md) 负责变更记录。

当前只分发 Windows x86_64 便携 ZIP 与 Inno Setup 安装器；没有容器镜像发布流程。源码版本 0.2.1 不表示最新主线已重新发布。现有正式标签不得移动、重用或覆盖。本规范不自动批准新版本或签名策略变更。未来 macOS 发行范围仅为经原生验收的 Apple Silicon（ARM64），不包括 Intel Mac 或 Universal Binary；最低系统版本、发行渠道和签名/公证策略仍需另行确定。此处只记录目标范围，不修改现行 Windows 发布门禁。

## 1. 版本准备与主线 CI

1. 明确版本号、发布范围、阻塞项和签名策略。稳定版本采用 SemVer 格式 vMAJOR.MINOR.PATCH；根 Cargo.toml 的 workspace 版本、继承版本的 crate、Cargo.lock、CHANGELOG 版本条目、README 版本信息及部署手册必须一致。
2. 完成相关开发切片与真实平台验收，更新 README（中英文）、CHANGELOG、开发计划、部署手册。将 Unreleased 的本次发布内容迁移至目标版本；未完成事项继续标注。开发计划中的 B6a、B6b 与 B7 必要验收未关闭前不得发布新的稳定版本。
3. 独立创建版本准备提交，使用 release/chore 提交标题；通过 PR 必要门禁后合并 main。记录完整 SHA、源码树、版本、验收记录、签名模式及是否涉及镜像。若有未提交内容、冲突或其他并行发布者，停止。
4. 只认可该版本准备提交在 main 上的 CI：工作流 ci.yml、main、push 事件、准确完整 head SHA、completed/success。PR CI、旧提交 CI、正在运行、失败、取消、跳过、缺失均不满足。若随后发生修改，重新确定版本准备提交并验收。文档独立提交不触发 CI，不能拿旧 SHA 的 CI 给它打 Tag；版本准备变更须包含实际版本变更；修正后的最新提交同样必须触发并通过 CI。 CI 使用构建输入白名单（包含 Cargo.toml/Cargo.lock、rust-toolchain.toml、源码、资源、安装器和 CI/发布脚本）；仅文档变更不触发 CI。新增构建输入目录时同步白名单。
5. 版本准备 CI 必须验证锁文件、格式、全目标/全特性检查、严格 Clippy、计划规定的普通与原生测试及打包脚本。Q1a、Q1b 已验收；工具链与 Release 构建须一致。

## 2. 创建正式 Tag

操作者先运行 [Tag 前检查](../scripts/verify-release-ready.py)，它只读核对干净工作区、准确远程 main、Cargo 版本/锁文件、CHANGELOG、目标 Tag 未存在及该提交的主线 CI 及必需的 Windows CI 作业/步骤。CI 工作流的作业或步骤名称变更时同步更新门禁与测试，缺失或跳过均拒绝。记录输出的完整 SHA、CI URL 和版本。检查通过只是必要条件，仍须核对第 1 节人工验收证据和签名决策。

只有全部前提通过才创建带说明的 annotated Tag，明确指向已验收完整提交 SHA。推荐签名 Tag（具备可信签名密钥时）；已要求签名的 Tag 必须执行 git verify-tag 并核对可信身份。无密钥时记录未签名 Tag，不把 annotated 当作签名。检查本地与远程均无目标 Tag；禁止 force push、删除后重建或使用浮动 HEAD。推送前再次核对 main 和已验收 SHA，推送后解析远程 Tag 的 peeled commit。

现有 Release 工作流由 Tag 推送或对既有 Tag 的 workflow_dispatch 触发，不能替代 Tag 前检查；目前没有仓库端自动禁止直接推送 Tag 的机制。仅经过本规范批准的操作者可创建 Tag。Q1b 已将同一准确主线 CI 门禁接入 Release 构建及 Draft 创建前后。它不能证明 Tag 推送时间，操作者仍须先执行 Tag 前门禁；尚未执行真实发布工作流。Tag 已存在但未发布时，只允许在同一提交上诊断或重试。

## 3. 构建与 Draft GitHub Release

- 受控 Windows MSVC 环境检出 Tag 指向的准确提交，记录完整提交、源码树、Rust/MSVC/SDK 和构建 Run ID。不得用其他分支构建；使用锁定依赖及一致工具链。仍须满足第 1 节的版本准备及其他功能验收条件。
- 构建 Release 可执行文件、便携 ZIP、安装器，完成实际启动、安装/卸载和适用功能烟测。核对 flash-shot.exe、安装器、清单、SHA-256 边车和文件名版本。不得使用旧构建或 dev-tools 二进制作为分发产物。
- 产物校验后才创建 Draft GitHub Release，审核发布说明与 CHANGELOG；核对 Tag 提交、资产精确清单、大小与 SHA-256。不得覆盖已公开 Release 的资产。草稿重试不得混用不同构建。Q1b 已将只读构建与仅 Draft 作业的写权限分离，用完整文件清单、SHA-256 和准确源码/CI 身份交接；已存在的草稿或公开 Release 均拒绝自动修改，由操作者独立检查。
- 工作流成功只表示 Draft 交付，不表示公开发布。

## 4. 签名与镜像

**Windows Authenticode：** 现有 GitHub 流程有意生成未签名资产，不使用生产签名密钥。每次发布前明确采用已批准的未签名模式或签名模式。对安装器、便携 ZIP 中的 flash-shot.exe、安装后读回的 flash-shot.exe 实际检查 Get-AuthenticodeSignature。未签名模式须记录 NotSigned，并保留 README/Release 的未知发布者与 SmartScreen 风险说明；SHA-256 不是数字签名。签名模式要求可信证书和时间戳，三个实际 EXE 均须 Valid，核对签名者身份及指纹，运行对应 -RequireSignature 门禁。失败、异常证书或无可信环境均阻塞签名发布；不得静默降级。禁止将密钥或 PFX 放入仓库、工件和日志。

**容器镜像：** 当前无 Dockerfile/镜像发布目标，标记 N/A，不构建或推送虚构镜像。未来明确包含镜像时，从同一已验收源码生成候选，记录平台和 digest，按 digest 拉取运行烟测，生成并校验 SBOM/provenance；按批准策略完成 Cosign 签名并验证身份、issuer 和 digest。候选验收通过后才将同一 digest 提升为版本镜像；核对正式镜像实际 digest 一致，不以可变 Tag 或重构建替代已验证内容。关联镜像 digest、签名证据与 Release。

## 5. 发布前后回读

在隔离 Windows 环境下载实际 Draft 的完整资产，执行部署手册的 verify-github-release.ps1 -RequireDraft（签名模式追加 -RequireSignature）。核对 Release 标题、Tag、draft/prerelease、远程 Tag peeled commit、清单及校验值。按第 4 节核验签名，完成安装/卸载及功能场景。记录资产名称、长度、SHA-256、签名结果、手工验收及 CI 证据。

全部通过且发布范围获批准后，才公开同一 Draft（稳定版本显式设为 Latest）。再次读取 GitHub Release，确认不再为 Draft 或 Prerelease，Tag 未变；下载资产 SHA-256 和签名状态与发布前一致；有镜像时按 digest 再次复核。记录 Release URL、ID、版本、时间、Tag 对象/提交、源码树、CI/构建 Run、资产 SHA-256、签名/镜像结论、验收范围及未覆盖事项。不把有保留期限的工件链接当作永久证据。

## 6. 失败与回滚

Tag 前失败：修复并重新提交/验收，不创建 Tag。Tag 后 Draft 前失败：保留原 Tag 与诊断，只重试同一提交。若必须改源码，按新版本重新走完整门禁。Draft 验收失败：保持草稿，不公开；候选和产物身份明确后再复验。已发布版本有问题：保留历史证据，按风险标记问题、停止推荐并发布修复版本，不静默替换公开资产或重打旧 Tag。

证据缺失记为未验收。发布规范建立不等于发布完成。
