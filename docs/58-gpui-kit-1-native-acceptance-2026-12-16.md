# GPUI Kit 1.0.0 Windows 原生验收记录（2026-12-16）

- [PR #42](https://github.com/bruceblink/flash-shot/pull/42) 已 Rebase 合并至 main b2d3aada39863c6de9eb81c395d7753458fdb743，合并树 20e9e00004cd760943551c7db7aab3dcfb656449 与最终 CI checkout 971d32b1bf5ba5475583d9ed84c46859a68247dc 一致。
- [最终 CI #49698280672](https://github.com/bruceblink/flash-shot/actions/runs/49698280672)：790 项默认、958 项全特性普通测试、11 项未授权拦截、11 项授权原生测试、依赖树、check/clippy/fmt、发布校验全部通过。
- Kit/Base/Component 1.0.0，官方 GPUI/Platform 0.3.0。首轮 S2a 的旧测试夹具格式与严格 DirectShow 解析器不一致，第二轮 B4 的 Win32 夹具等待未确认可见性；分别修复后全量复验通过，未放宽解析器或验收断言。
- B3 原生保存/异常恢复；S2a 两语言各 9 次增益操作、10 次音源切换、4 次重启切换与独立配置哈希；B4 彩色/稀疏白底 Cancel/Copy/Save 与 GPUI Copy/Pin/Scroll 生命周期均实际通过。两帧 594×380、重叠 92 行、拼接 594×668；稀疏源图、复制 PNG、保存 PNG 摘要一致，DIB 像素报告精确，窗口清理确认。
- 工件 16955635384，SHA-256 0695fb6330faabb4bc6e3e6a426af99aa2d87f538bf77ba6156667676790ad1e；EXE SHA-256 50a328da38eb86589e6325371f747c36c1324e9e3f7a162c37f60bc55d727f91，24204288 字节。身份、报告、PNG 和合并树已独立核查。
- 不扩大到物理音频设备、多屏、高 DPI、其他平台或真实音画同步；不发布新版本。恢复 S2b 原有顺序。
