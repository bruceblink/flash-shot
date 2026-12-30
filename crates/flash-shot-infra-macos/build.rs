//! 编译 macOS 截图桥接代码，并链接系统框架。
fn main() {
    #[cfg(target_os = "macos")]
    {
        println!("cargo:rerun-if-changed=native/capture.m");
        println!("cargo:rerun-if-changed=native/window.m");
        println!("cargo:rerun-if-changed=native/acceptance_ui.m");
        println!("cargo:rerun-if-changed=native/window_acceptance.m");
        cc::Build::new()
            .file("native/capture.m")
            .file("native/window.m")
            .file("native/acceptance_ui.m")
            .file("native/window_acceptance.m")
            .flag("-fobjc-arc")
            .flag("-fblocks")
            .compile("flash_shot_macos_capture");
        for framework in ["Foundation", "AppKit", "CoreGraphics", "ScreenCaptureKit"] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
    }
}
