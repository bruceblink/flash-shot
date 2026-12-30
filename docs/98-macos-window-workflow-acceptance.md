# macOS 单窗口截图与本地工作流验收

验收日期为 2026-12-31。代码候选为 `43bc048a9eb3868d46dd3c1b7c4dfb8d6b7f07ec`，比较基线为 `72131a4`。本记录覆盖 Apple Silicon 截图工作流和本地开发包。历史证据见 [97 验收记录](97-macos-window-capture-acceptance.md)。

## 实现范围

- “焦点窗口”截图使用 ScreenCaptureKit 独立窗口过滤器。应用在采集前后核对窗口 ID、进程和边界。目标消失、尺寸变化或权限不足时返回错误，不回退到桌面截图。
- 单窗口图像在有标题栏的普通编辑窗口中打开。预览、选区和标注使用同一比例与坐标。打开图片时按主显示器缩放比例换算点尺寸，初始编辑窗口限制在 480×360 至 900×600 点。
- 菜单栏提供区域、全屏、“焦点窗口”、延时、打开图片、贴出剪贴板图片、图库、设置和退出入口。贴图支持置顶、缩放、透明度、鼠标穿透和恢复输入。窗口最小尺寸为 180×140 点。
- macOS 使用系统语言作为首次运行的默认语言。设置中的显式语言选择继续生效。贴图和选区的快捷键提示使用 Command。鼠标穿透可从设置的截图页恢复。
- 没有配置或发现 Tesseract 时，使用 Apple Vision 识别英文、简体中文和混合文字。显式指定的 Tesseract 路径失败时返回错误。识别在独立进程中执行，沿用超时、取消和输出限制。
- 截图历史和录屏目录通过 macOS 文件管理器接口打开。菜单栏启动时延迟创建设置窗口，首次打开后复用窗口。

## 环境与构建

本机为 Mac17,8，ARM64，macOS 27.2.1。使用 Xcode 27.3（27C47）、macOS SDK 27.3 和 Metal 32023.928。仓库固定 Rust 1.100.1，另核对 stable 1.101.0。完整 Xcode 已选为开发目录。无 SDK 参数的 `xcrun` 仍可能选到旧命令行工具，构建脚本为 Cargo 子进程显式设置 `SDKROOT`。

```sh
python3 .github/macos-host/probe.py
python3 -m unittest discover -s .github/macos-host -p 'test_*.py'
python3 scripts/test-build-local-macos.py
cargo fmt --all -- --check
cargo check --workspace --all-targets --all-features --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo build --workspace --locked
cargo test --workspace --locked
cargo test --workspace --all-features --locked
cargo test --workspace --all-targets --all-features --locked
cargo test --locked -p flash-shot-infra-macos --all-targets
SDKROOT="$(xcrun --sdk macosx --show-sdk-path)" MACOSX_DEPLOYMENT_TARGET=14.0 \
  python3 .github/macos-host/build_probe.py
python3 scripts/build-local-macos.py
```

宿主预检和全新临时目标目录的产品调试构建通过。48 项宿主测试、7 项本地构建脚本测试通过。格式、检查、严格 Clippy 和工作区构建通过。默认测试 825 项通过，全功能 969 项通过，全目标全功能 973 项通过。各组均为 0 失败、1 项跳过。测试组有重叠。跳过项需要已授权的外部可见窗口。macOS 基础设施全目标测试 15 项通过。

5 个原生 Objective-C 文件通过 ARM64 Clang 的 `-Werror -Wunguarded-availability -fsyntax-only` 检查。该检查使用 macOS 11.0 部署参数，只证明编译期检查通过。产品候选的 Mach-O 部署目标为 14.0。

## 单窗口与图像核验

本候选 `43bc048` 的验收只授权测试应用采集自身窗口。界面中的“焦点窗口”使用独立窗口采集。验收程序创建非激活的 240×160 点小窗口，使用当前进程的可共享窗口列表。程序不覆盖或采集整个桌面，不访问其他窗口内容。

可在授权本进程测试窗口后运行以下命令。输出路径位于新建临时目录，文件尚不存在。

```sh
SDKROOT="$(xcrun --sdk macosx --show-sdk-path)" MACOSX_DEPLOYMENT_TARGET=14.0 \
  cargo build --locked --release --target aarch64-apple-darwin \
  -p flash-shot-infra-macos --example macos_window_acceptance
TEST_DIR="$(mktemp -d)"
FLASH_SHOT_ALLOW_TEST_WINDOW_CAPTURE=1 \
  target/aarch64-apple-darwin/release/examples/macos_window_acceptance "$TEST_DIR/window.png"
```

本机 ARM64 优化版输出 480×320 像素，缩放为 2 倍。16 个色块采样全部通过，通道最大误差为 5。PNG 的 SHA-256 为 `e92587e89a6f6003b0f28e8809f093ce1513b98f316fab418dea2cf0a01baa48`。无授权时程序拒绝运行，目标宽度不匹配时返回 NotFound，已有输出不会被覆盖。

离线验收程序使用产品图像和历史记录接口，将样图中心裁为 240×160 像素。红线改变 1429 个像素，标注范围外像素保持一致。独立 PNG 解码核对了 38400 个像素，历史重开后找到该记录，原图未改变。

## 菜单、设置和识别

- 原生 NSMenu 离屏核对了 10 个操作的中英文标题、顺序、3 个分隔符和事件分发。隐藏 NSWindow 的贴图尺寸、透明度、鼠标穿透和居中恢复检查通过。
- `macos-settings-lifecycle` 开发工具验证无窗口时应用实体仍存活。重复请求只绑定一扇隐藏且未取得焦点的设置窗口。程序请求正常退出后返回 0。已有配置目录会被拒绝。
- 5 项目录测试覆盖中文、空格、相对路径、无效路径和系统拒绝。测试拦截打开动作，未实际打开 Finder。
- 独立命名剪贴板验证了中文文本复制与回读、PNG 读写和 TIFF 读取。本候选测试未读写系统通用剪贴板。
- 截图控制增加辅助功能标签，截图失败后允许重试。本候选未执行前台按钮点击。
- 普通签名包运行 Vision 识别进程，完成英文、简体中文、两种语言顺序和空白样图的 5 组测试。带 `dev-tools` 的优化构建还运行 `recognition-acceptance`。无效图片、未知语言和无效的显式 Tesseract 路径按预期失败。没有发起翻译请求。20 秒是产品识别上限，超时回收和取消测试使用较短期限的合成子进程。

隐藏设置窗口检查可使用独立的新配置路径运行。程序将结果写入该路径。

```sh
SDKROOT="$(xcrun --sdk macosx --show-sdk-path)" MACOSX_DEPLOYMENT_TARGET=14.0 \
  cargo build --locked --release --target aarch64-apple-darwin -p flash-shot --features dev-tools
TEST_DIR="$(mktemp -d)"
FLASH_SHOT_DEV_TOOL=macos-settings-lifecycle FLASH_SHOT_PROFILE_DIR="$TEST_DIR/profile" \
  target/aarch64-apple-darwin/release/flash-shot
```

菜单、隐藏贴图、导出和历史记录、资源采样使用本次临时离线工具。上面的命令和本地构建脚本由仓库提供。

## 启动和资源

签名应用从 ZIP 解压后，使用隔离配置并关闭全局快捷键启动。重复实例返回 0，首实例继续运行。脚本停止自己创建的进程后重新启动，配置保持不变。两次服务就绪耗时分别为 114.86 和 103.20 毫秒。样本数不足以计算稳定的第 95 百分位。

使用 `proc_pid_rusage` 在服务就绪后第 3 至 7 秒和第 30 至 34 秒各采样 5 次。基线 `075083a` 在后一期的常驻内存为 100.94 MiB。候选为 74.67 MiB，全部样本最高 74.88 MiB，低于 80 MiB 目标。候选后一期物理占用约 15.30 MiB，平均单核 CPU 为 0.001%。这些数据仅代表本机启动后空闲状态。

优化版开发工具对每组图像执行 30 次。4K 图像的 4 项标注合成第 95 百分位为 5.41 毫秒。1440×6000 长图 PNG 编码第 95 百分位为 44.39 毫秒，解码像素一致。导出准备复用原像素，没有额外 CPU 像素拷贝。该结果不代表真实界面帧率或快捷键延迟。

## 本地应用包

本地构建脚本生成纯 ARM64 应用及 ZIP。完整应用使用 ad hoc 签名。签名检查、解压后复验、资源逐文件比对和 SHA-256 校验均通过。候选 ZIP 的 SHA-256 为 `d127a372b7a5459b57887d7253da7abb9af244fdedff6173778d96f0225f936f`。

脚本保留已有输出目录，记录源码提交和工作区状态。候选从干净提交构建。该包未公证，未创建正式版本标签或发布记录。

## 未验证范围

- 外部窗口的辅助功能和录屏授权、权限撤销后的重试、真实菜单点击、贴图手势、系统通用剪贴板和实体快捷键仍需单独授权验收。
- 尚未验证多屏、混合缩放、旧版 macOS 或 Windows 真机。本次未轮询远程 CI。14.0 是构建候选目标，前台窗口接口需要 14.2，自身窗口验收接口需要 14.4。实际最低系统版本仍待验证。
- macOS 录屏和音频、正式分发签名与公证仍未完成验收。
