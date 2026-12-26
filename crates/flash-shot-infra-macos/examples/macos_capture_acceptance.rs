//! 显式授权的单屏截图验收程序。应用包可通过 LSEnvironment 传入隔离输出目录。

#[cfg(target_os = "macos")]
fn main() {
    if let Err(error) = acceptance::run_with_diagnostics() {
        eprintln!("macOS screenshot acceptance failed: {error}");
        std::process::exit(1);
    }
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("macOS screenshot acceptance requires macOS");
    std::process::exit(1);
}

#[cfg(target_os = "macos")]
mod acceptance {
    use flash_shot_infra_macos::{SystemCaptureBackend, SystemDisplayProvider};
    use flash_shot_platform::{capture::CaptureBackend, display::DisplayProvider};
    use sha2::{Digest, Sha256};
    use std::{
        fs,
        io::{self, Seek, Write},
        path::PathBuf,
    };

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGPreflightScreenCaptureAccess() -> bool;
    }

    /// 诊断文件必须为隔离目录中的新文件，只记录阶段、权限预检和错误类型。
    pub fn run_with_diagnostics() -> io::Result<()> {
        let path = std::env::var_os("FLASH_SHOT_CAPTURE_DIAGNOSTIC_PATH")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "absolute diagnostic path is required",
                )
            })?;
        let mut diagnostic = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)?;
        diagnostic.write_all(b"{\"state\":\"started\"}\n")?;
        diagnostic.flush()?;
        let mut stage = "validate_request";
        let mut permission_before = None;
        let mut permission_after = None;
        let result = run(&mut stage, &mut permission_before, &mut permission_after);
        let record = match &result {
            Ok(()) => serde_json::json!({"state": "success", "stage": stage,
                "permission_before": permission_before, "permission_after": permission_after}),
            Err(error) => {
                serde_json::json!({"state": "failed", "stage": stage,
                    "permission_before": permission_before, "permission_after": permission_after,
                    "error_kind": format!("{:?}", error.kind())})
            }
        };
        diagnostic.set_len(0)?;
        diagnostic.rewind()?;
        serde_json::to_writer(&mut diagnostic, &record).map_err(io::Error::other)?;
        diagnostic.write_all(b"\n")?;
        diagnostic.flush()?;
        result
    }

    /// 失败时只清理本次新建的输出目录。已有目录始终拒绝覆盖。
    struct OutputDirectory {
        path: PathBuf,
        complete: bool,
    }

    impl Drop for OutputDirectory {
        fn drop(&mut self) {
            if !self.complete {
                let _ = fs::remove_dir_all(&self.path);
            }
        }
    }

    /// 只在明确允许后请求权限并获取一次完整屏幕，独立解码 PNG 核对像素。
    fn run(
        stage: &mut &'static str,
        permission_before: &mut Option<bool>,
        permission_after: &mut Option<bool>,
    ) -> io::Result<()> {
        if std::env::var("FLASH_SHOT_ALLOW_SCREEN_CAPTURE").as_deref() != Ok("1") {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "explicit capture permission is required",
            ));
        }
        let path = std::env::var_os("FLASH_SHOT_CAPTURE_ACCEPTANCE_DIR")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "absolute new output directory is required",
                )
            })?;
        if path.exists() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "output directory already exists",
            ));
        }
        *stage = "enumerate_displays";
        let displays = SystemDisplayProvider.displays()?;
        let display = &displays[0];
        // SAFETY: 仅在显式授权的验收请求中读取系统预检状态，不申请权限。
        *permission_before = Some(unsafe { CGPreflightScreenCaptureAccess() });
        *stage = "capture";
        let frame = SystemCaptureBackend.capture(display.physical_bounds);
        // SAFETY: 捕获结束后读取系统预检状态，用于区分授权变化与文件错误。
        *permission_after = Some(unsafe { CGPreflightScreenCaptureAccess() });
        let frame = frame?;
        *stage = "create_output_directory";
        fs::create_dir(&path)?;
        let mut output = OutputDirectory {
            path,
            complete: false,
        };
        let png = output.path.join("capture.png");
        *stage = "write_png";
        frame.save_png(&png)?;
        *stage = "verify_png";
        let decoded = flash_shot_platform::capture::CaptureFrame::open_png(&png)?;
        if decoded.width != frame.width
            || decoded.height != frame.height
            || decoded.pixels != frame.pixels
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "decoded PNG differs from captured pixels",
            ));
        }
        let metadata = serde_json::json!({
            "display_id": display.platform_id,
            "width": frame.width, "height": frame.height, "stride": frame.stride,
            "scale_factor": display.scale_factor, "format": "BGRA8",
            "pixel_sha256": format!("{:x}", Sha256::digest(&frame.pixels)),
            "png_sha256": format!("{:x}", Sha256::digest(fs::read(&png)?)),
            "png_decode_matches": true,
        });
        *stage = "write_metadata";
        fs::write(
            output.path.join("metadata.json"),
            serde_json::to_vec_pretty(&metadata).map_err(io::Error::other)?,
        )?;
        output.complete = true;
        *stage = "complete";
        println!(
            "macOS screenshot acceptance saved to {}",
            output.path.display()
        );
        Ok(())
    }
}
