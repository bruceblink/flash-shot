# CP1a 截图与显示公共平台边界验收合同

基线：`b03cf1f7faca3dc6d2f4c71192e1250eeb36ad93`。仅提取截图、显示、物理像素拼接；不改变 Windows 系统捕获 API、录屏、设置格式或发布门禁。

- 新增内部不可发布的 `flash-shot-platform` crate，依赖 `flash-shot-domain` 与 `flash-shot-image`，本身不依赖 GPUI 或 Windows crate。Windows 与应用层均依赖该契约，不形成反向依赖。
- 复用原有 `DisplayInfo`、`DisplayRotation`、`DisplayProvider`、`CaptureBackend`、`CaptureOptions`、`DisplayCapture`、`VirtualDesktopCapture` 与不可变 `CaptureFrame`，保留 Windows 路径的兼容重导出；应用层显式引用公共类型及现有原生实现。
- Windows 捕获、显示枚举、光标合成及真实虚拟桌面捕获路径保持原有实现。共享按显示器捕获排序、验证和拼接仅替代重复的编排；原有原生桌面测试名称不移除。
- 公共编排拒绝空显示器集合、无效或不可表示的物理边界、错误的帧边界/尺寸及底层错误。稳定排序保持 top、left、id；拼接保留负坐标、间隙、BGRA 像素、源行填充及 copy count。新增尺寸一致性检查保护行索引。
- 取消检查发生在枚举和捕获调用之间，并拒绝部分帧集；不是原生调用的强制中断。Windows 现有包装保持原操作语义，不新增对用户操作时序的控制；生产 GPUI 生命周期仍使用现有会话/代次门禁。未实现光标捕获的后端明确 Unsupported。
- 本地 Linux：固定 Rust 1.100.1、workspace fmt 与 git diff 检查通过；公共库严格 Clippy 通过；domain/image/Windows non-native/platform 四库合计 187 项普通测试通过（67+39+75+6）。不读取真实桌面，也不等同 Windows MSVC/桌面验收。
- 合并门禁：采用现有 `acceptance/gpui-1-` 专项 CI 路径，要求 Windows 锁文件、格式、Clippy、默认/全特性普通测试、授权原生桌面测试、GPUI 原生窗口及 B4 Copy/Save/Cancel 精确像素回归通过；保留已有 S2a 和发布脚本门禁。核对候选及合并树，不用 Linux 测试代替 Windows。
- 尚未实现 macOS 捕获或宿主构建。应用仍存在 Windows 原生服务、录屏合成夹具及兼容依赖；CP1b 继续处理，Apple Silicon 原生验收仍待执行。

## 正式验收与合并（2026-12-18）

- PR [#61](https://github.com/bruceblink/flash-shot/pull/61)，候选 `7fa2a6b4878eaf700149316e61ac0c52569aec90`；验收树 `7236b1fe5b97fb340805fbdd3fd42e2ca3355009` 与 CI 原始日志 TREE 完全一致。
- [Windows CI 50219523954](https://github.com/bruceblink/flash-shot/actions/runs/50219523954) 通过：workspace 格式、锁文件、Clippy、默认/全特性测试与原生桌面门禁；授权原生测试 11 项全部通过（含虚拟桌面、按屏捕获和光标），未授权拒绝守卫按预期触发。负坐标回归、B4 Copy/Save/Cancel、GPUI、S2a 及发布脚本检查通过。
- Windows 目标静态 check 与全特性严格 Clippy 也在 Linux Sprite 通过，但不替代原生测试。
- [原生验收产物](https://github.com/bruceblink/flash-shot/actions/runs/50219523954/artifacts/17193014774)：9,770,949 字节，SHA-256 `96b097caaa67d9ac92ce62e0503460b357df120eef15b0ae158bcb43b7bdde2e`。已核对原始日志与产物元数据，未逐张复验截图。
- 已 Rebase 合并至 `5d6a1990982afd807949c91347660a95569aeff7`；候选与合并后全部 14 个变更文件 Blob SHA 一致。CP1a 已验收，CP1b Apple Silicon 原生宿主仍未验收。
