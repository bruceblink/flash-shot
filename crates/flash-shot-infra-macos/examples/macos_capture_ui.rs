//! 显式点击后运行的独立截图验收应用入口。

#[cfg(target_os = "macos")]
fn main() {
    ui::run();
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("macOS capture acceptance requires macOS");
    std::process::exit(1);
}

#[cfg(target_os = "macos")]
mod ui {
    use flash_shot_infra_macos::{SystemCaptureBackend, SystemDisplayProvider};
    use flash_shot_platform::{capture::CaptureBackend, display::DisplayProvider};
    use sha2::{Digest, Sha256};
    use std::{
        ffi::{CStr, c_char},
        fs::OpenOptions,
        io::{self, Write},
        path::PathBuf,
        time::{SystemTime, UNIX_EPOCH},
    };

    unsafe extern "C" {
        fn fs_acceptance_ui_run(
            capture: extern "C" fn() -> i32,
            permission: extern "C" fn(bool, bool, bool),
            stage: extern "C" fn(*const c_char),
        ) -> i32;
    }

    /// AppKit 在主线程运行。回调和日志仅属于本次隔离验收应用。
    pub fn run() {
        // SAFETY: 回调为静态函数，AppKit 事件循环在调用期间持有它们。
        let result = unsafe { fs_acceptance_ui_run(capture, permission, stage) };
        if result != 0 {
            std::process::exit(result);
        }
    }

    fn record(value: serde_json::Value) -> io::Result<()> {
        let root = root()?;
        let mut log = OpenOptions::new()
            .create(true)
            .append(true)
            .open(root.join("diagnostics.jsonl"))?;
        serde_json::to_writer(&mut log, &value).map_err(io::Error::other)?;
        log.write_all(b"\n")?;
        log.flush()
    }

    fn root() -> io::Result<PathBuf> {
        std::env::var_os("FLASH_SHOT_CAPTURE_UI_DIR")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute() && path.is_dir())
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "isolated output directory required",
                )
            })
    }

    extern "C" fn permission(before: bool, requested: bool, after: bool) {
        let _ = record(serde_json::json!({"stage": "permission", "before": before,
            "request_result": requested, "after": after}));
    }

    extern "C" fn stage(name: *const c_char) {
        // SAFETY: AppKit 仅传入调用期间有效的静态 C 字符串。
        let name = unsafe { CStr::from_ptr(name) }.to_string_lossy();
        let _ = record(serde_json::json!({"stage": name}));
    }

    extern "C" fn capture() -> i32 {
        let result = std::panic::catch_unwind(run_capture)
            .unwrap_or_else(|_| Err(io::Error::other("capture panic")));
        match result {
            Ok(()) => {
                let _ = record(serde_json::json!({"stage": "complete"}));
                0
            }
            Err(error) => {
                let _ = record(
                    serde_json::json!({"stage": "capture_failed", "kind": format!("{:?}", error.kind())}),
                );
                1
            }
        }
    }

    /// 每次点击创建独立目录，保留原始截图与尺寸摘要供核对。
    fn run_capture() -> io::Result<()> {
        let root = root()?;
        let displays = SystemDisplayProvider.displays()?;
        let display = &displays[0];
        let frame = SystemCaptureBackend.capture(display.physical_bounds)?;
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_nanos();
        let output = root.join(format!("capture-{stamp}"));
        std::fs::create_dir(&output)?;
        let png = output.join("capture.png");
        frame.save_png(&png)?;
        let decoded = flash_shot_platform::capture::CaptureFrame::open_png(&png)?;
        if decoded.width != frame.width
            || decoded.height != frame.height
            || decoded.pixels != frame.pixels
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "PNG round trip mismatch",
            ));
        }
        let metadata = serde_json::json!({"display_id": display.platform_id,
            "width": frame.width, "height": frame.height, "stride": frame.stride,
            "scale_factor": display.scale_factor, "format": "BGRA8",
            "pixel_sha256": format!("{:x}", Sha256::digest(&frame.pixels)), "png_decode_matches": true});
        std::fs::write(
            output.join("metadata.json"),
            serde_json::to_vec_pretty(&metadata).map_err(io::Error::other)?,
        )
    }
}
