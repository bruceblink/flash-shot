//! 编译 macOS 截图桥接代码，并链接系统框架。
#[cfg(target_os = "macos")]
fn link_clang_runtime(compiler: &cc::Tool) {
    // 低版本部署目标的 @available 检查可能引用 Clang 的版本检查实现。
    let output = compiler
        .to_command()
        .arg("-print-file-name=libclang_rt.osx.a")
        .output()
        .expect("could not locate the macOS Clang runtime");
    assert!(output.status.success(), "Clang runtime lookup failed");
    let path = std::path::PathBuf::from(
        std::str::from_utf8(&output.stdout)
            .expect("Clang runtime path must be UTF-8")
            .trim(),
    );
    assert!(
        path.is_file(),
        "Clang runtime not found: {}",
        path.display()
    );
    let directory = path
        .parent()
        .expect("Clang runtime must have a parent directory");
    println!("cargo:rustc-link-search=native={}", directory.display());
    println!("cargo:rustc-link-lib=static:-bundle=clang_rt.osx");
}

fn main() {
    #[cfg(target_os = "macos")]
    {
        println!("cargo:rerun-if-changed=native/capture.m");
        println!("cargo:rerun-if-changed=native/window.m");
        println!("cargo:rerun-if-changed=native/acceptance_ui.m");
        println!("cargo:rerun-if-changed=native/window_acceptance.m");
        println!("cargo:rerun-if-changed=native/vision.m");
        println!("cargo:rerun-if-env-changed=MACOSX_DEPLOYMENT_TARGET");
        // Apple Silicon 的 Rust 默认部署版本为 11.0。保留 14.0、14.2 和 14.4 的检查。
        let deployment =
            std::env::var("MACOSX_DEPLOYMENT_TARGET").unwrap_or_else(|_| "11.0".to_owned());
        let deployment_flag = format!("-mmacosx-version-min={deployment}");
        let mut bridge = cc::Build::new();
        bridge
            .file("native/capture.m")
            .file("native/window.m")
            .file("native/acceptance_ui.m")
            .file("native/window_acceptance.m")
            .file("native/vision.m")
            .flag(&deployment_flag)
            .flag("-fobjc-arc")
            .flag("-fblocks");
        let compiler = bridge.get_compiler();
        bridge.compile("flash_shot_macos_capture");
        link_clang_runtime(&compiler);
        for framework in [
            "Foundation",
            "AppKit",
            "CoreGraphics",
            "ImageIO",
            "ScreenCaptureKit",
            "Vision",
        ] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
    }
}
