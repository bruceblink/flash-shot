//! 显式启动的 macOS 单窗口验收。普通测试不会创建窗口或读取屏幕。

#[cfg(any(target_os = "macos", test))]
fn output_path(
    authorization: Option<&std::ffi::OsStr>,
    arguments: &[std::ffi::OsString],
) -> std::io::Result<std::path::PathBuf> {
    use std::{io, path::PathBuf};

    if authorization != Some(std::ffi::OsStr::new("1")) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "set FLASH_SHOT_ALLOW_TEST_WINDOW_CAPTURE=1 to authorize the test window",
        ));
    }
    let [argument] = arguments else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "provide one absolute PNG path",
        ));
    };
    let path = PathBuf::from(argument);
    if !path.is_absolute()
        || !path.extension().is_some_and(|extension| extension == "png")
        || !path.parent().is_some_and(|parent| parent.is_dir())
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "provide a new absolute PNG path",
        ));
    }
    match std::fs::symlink_metadata(&path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(path),
        Err(error) => Err(error),
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "output already exists",
        )),
    }
}

#[cfg(target_os = "macos")]
fn main() {
    let authorization = std::env::var_os("FLASH_SHOT_ALLOW_TEST_WINDOW_CAPTURE");
    let arguments = std::env::args_os().skip(1).collect::<Vec<_>>();
    let path = match output_path(authorization.as_deref(), &arguments) {
        Ok(path) => path,
        Err(error) => {
            eprintln!("单窗口验收未启动，{error}");
            std::process::exit(1);
        }
    };
    std::process::exit(ui::run(path));
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("单窗口验收仅支持 macOS");
    std::process::exit(1);
}

#[cfg(target_os = "macos")]
mod ui {
    use flash_shot_domain::domain::geometry::PhysicalPoint;
    use flash_shot_infra_macos::{WindowTarget, capture_window};
    use flash_shot_platform::capture::{CaptureFrame, CaptureOptions};
    use std::{
        io::{self, Write},
        path::PathBuf,
        sync::OnceLock,
    };

    static OUTPUT: OnceLock<PathBuf> = OnceLock::new();
    const COLORS: [u32; 16] = [
        0xff0000, 0xff8000, 0x80ff00, 0x00ff00, 0xff00ff, 0xffffff, 0x808080, 0x00ffff, 0x8000ff,
        0x202020, 0xc0c0c0, 0x0080ff, 0x0000ff, 0x004080, 0x808000, 0xffff00,
    ];

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct TestWindow {
        window_id: u32,
        owner_pid: u32,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        scale: f64,
    }

    unsafe extern "C" {
        fn fs_macos_window_acceptance_run(callback: extern "C" fn(TestWindow) -> i32) -> i32;
    }

    pub(super) fn run(path: PathBuf) -> i32 {
        if OUTPUT.set(path).is_err() {
            return 1;
        }
        // SAFETY: AppKit 在主线程运行，静态回调在事件循环期间有效。
        unsafe { fs_macos_window_acceptance_run(callback) }
    }

    /// 核对窗口本地尺寸、行序和色块中心像素。
    fn verify(frame: &CaptureFrame, window: TestWindow) -> io::Result<()> {
        frame.validate()?;
        if frame.bounds.left != 0
            || frame.bounds.top != 0
            || frame.bounds.width() != frame.width
            || frame.bounds.height() != frame.height
            || (f64::from(frame.width) - window.width * window.scale).abs() > 1.0
            || (f64::from(frame.height) - window.height * window.scale).abs() > 1.0
        {
            return Err(io::Error::other("窗口尺寸不匹配"));
        }
        for (index, rgb) in COLORS.iter().enumerate() {
            let x = ((index % 4) as u32 * 2 + 1) * frame.width / 8;
            let y = ((index / 4) as u32 * 2 + 1) * frame.height / 8;
            let pixel = frame
                .pixel_at(PhysicalPoint {
                    x: x as i32,
                    y: y as i32,
                })
                .ok_or_else(|| io::Error::other("色块坐标超出窗口"))?;
            let expected = [(rgb >> 16) as u8, (rgb >> 8) as u8, *rgb as u8];
            let actual = [pixel.red, pixel.green, pixel.blue];
            if actual.iter().zip(expected).any(|(a, b)| a.abs_diff(b) > 16) || pixel.alpha != 255 {
                return Err(io::Error::other(format!("色块 {index} 不匹配")));
            }
        }
        Ok(())
    }

    /// 只写入已核对的测试窗口。创建失败时不覆盖已有文件。
    fn save_and_verify(frame: &CaptureFrame, window: TestWindow) -> io::Result<()> {
        let path = OUTPUT
            .get()
            .ok_or_else(|| io::Error::other("缺少输出路径"))?;
        let bytes = frame.encode_png()?;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)?;
        let result = (|| {
            file.write_all(&bytes)?;
            drop(file);
            let decoded = CaptureFrame::open_png(path)?;
            verify(&decoded, window)?;
            if decoded.pixels != frame.pixels {
                return Err(io::Error::other("PNG 回读像素不匹配"));
            }
            Ok(())
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(path);
        }
        result
    }

    fn check(window: TestWindow) -> io::Result<()> {
        if window.owner_pid != std::process::id()
            || window.window_id == 0
            || !window.scale.is_finite()
            || window.scale <= 0.0
        {
            return Err(io::Error::other("测试窗口身份或缩放无效"));
        }
        let target = WindowTarget {
            window_id: window.window_id,
            owner_pid: window.owner_pid,
            x: window.x,
            y: window.y,
            width: window.width,
            height: window.height,
        };
        // 同一窗口的错误宽度必须被拒绝，之后才捕获正确目标。
        let invalid = WindowTarget {
            width: target.width + 20.0,
            ..target
        };
        match capture_window(invalid, CaptureOptions::default()) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(io::Error::other(format!(
                    "错误几何返回 {:?}，预期 NotFound",
                    error.kind()
                )));
            }
            Ok(_) => return Err(io::Error::other("错误窗口几何被接受")),
        }
        let frame = capture_window(target, CaptureOptions::default())?;
        verify(&frame, window)?;
        save_and_verify(&frame, window)?;
        println!(
            "单窗口验收通过，错误宽度返回 NotFound，{}×{} 像素，缩放 {}，16 个色块和 PNG 回读通过",
            frame.width, frame.height, window.scale
        );
        Ok(())
    }

    extern "C" fn callback(window: TestWindow) -> i32 {
        match std::panic::catch_unwind(|| check(window)) {
            Ok(Ok(())) => 0,
            Ok(Err(error)) => {
                eprintln!("单窗口验收失败，{error}");
                1
            }
            Err(_) => {
                eprintln!("单窗口验收发生异常");
                1
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::output_path;
    use std::{
        ffi::{OsStr, OsString},
        io::ErrorKind,
    };

    #[test]
    fn requires_explicit_authorization_before_path_validation() {
        for authorization in [None, Some(OsStr::new("0")), Some(OsStr::new("true"))] {
            assert_eq!(
                output_path(authorization, &[]).unwrap_err().kind(),
                ErrorKind::PermissionDenied
            );
        }
    }

    #[test]
    fn rejects_missing_relative_and_non_png_paths() {
        let authorization = Some(OsStr::new("1"));
        assert_eq!(
            output_path(authorization, &[]).unwrap_err().kind(),
            ErrorKind::InvalidInput
        );
        for path in ["relative.png", "relative.txt"] {
            assert_eq!(
                output_path(authorization, &[OsString::from(path)])
                    .unwrap_err()
                    .kind(),
                ErrorKind::InvalidInput
            );
        }
        let path = std::env::current_dir()
            .unwrap()
            .join("window-check-invalid.txt");
        assert_eq!(
            output_path(authorization, &[path.into_os_string()])
                .unwrap_err()
                .kind(),
            ErrorKind::InvalidInput
        );
    }

    #[test]
    fn refuses_existing_paths_and_accepts_new_absolute_png() {
        let authorization = Some(OsStr::new("1"));
        let directory = std::env::temp_dir();
        let path = directory.join(format!(
            "flash-shot-window-check-{}.png",
            std::process::id()
        ));
        assert!(!path.exists());
        assert_eq!(
            output_path(authorization, &[path.clone().into_os_string()]).unwrap(),
            path
        );
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        let result = output_path(authorization, &[path.clone().into_os_string()]);
        drop(file);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(result.unwrap_err().kind(), ErrorKind::AlreadyExists);
        let directory_path = directory.join(".");
        assert!(output_path(authorization, &[directory_path.into_os_string()]).is_err());
    }

    #[test]
    fn rejects_extra_arguments_and_missing_parent() {
        let authorization = Some(OsStr::new("1"));
        let path = std::env::temp_dir()
            .join(format!("missing-window-check-{}", std::process::id()))
            .join("result.png");
        assert_eq!(
            output_path(authorization, &[path.into_os_string()])
                .unwrap_err()
                .kind(),
            ErrorKind::InvalidInput
        );
        assert_eq!(
            output_path(authorization, &["a.png".into(), "b.png".into()])
                .unwrap_err()
                .kind(),
            ErrorKind::InvalidInput
        );
    }
}
