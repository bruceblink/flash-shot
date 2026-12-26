//! Windows Copy 批量验收入口及平台无关的参数测试。
#[cfg(any(windows, test))]
#[path = "overlay-copy-batch/portable.rs"]
mod portable;

#[cfg(windows)]
#[path = "overlay-copy-batch/native.rs"]
mod native;

/// 非 Windows 平台不执行依赖真实 Windows 输入的验收。
pub(super) fn entrypoint() {
    #[cfg(windows)]
    native::entrypoint();
    #[cfg(not(windows))]
    {
        eprintln!("overlay Copy batch requires Windows");
        std::process::exit(1);
    }
}
