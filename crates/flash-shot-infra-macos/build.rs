//! 编译 macOS 截图桥接代码，并链接系统框架。
fn main() {
    #[cfg(target_os = "macos")]
    {
        println!("cargo:rerun-if-changed=native/capture.m");
        println!("cargo:rerun-if-changed=native/acceptance_ui.m");
        cc::Build::new()
            .file("native/capture.m")
            .file("native/acceptance_ui.m")
            .flag("-fobjc-arc")
            .flag("-fblocks")
            .compile("flash_shot_macos_capture");
        for framework in ["Foundation", "AppKit", "CoreGraphics", "ScreenCaptureKit"] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
    }
}
