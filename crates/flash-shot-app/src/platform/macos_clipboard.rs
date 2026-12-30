//! macOS 剪贴板服务。PNG 编码完成后才清空系统剪贴板。

#[path = "macos_clipboard/decode.rs"]
mod decode;
#[path = "macos_clipboard/imageio.rs"]
mod imageio;
#[cfg(test)]
#[path = "macos_clipboard/native_tests.rs"]
mod native_tests;

use super::ClipboardCommitGate;
use flash_shot_platform::capture::CaptureFrame;
use objc2_app_kit::{
    NSBitmapImageFileType, NSBitmapImageRep, NSPasteboard, NSPasteboardTypePNG,
    NSPasteboardTypeString, NSPasteboardTypeTIFF,
};
use objc2_foundation::{NSArray, NSData, NSDictionary, NSString};
use std::io;

/// 将截图以 PNG 写入系统剪贴板。取消只在不可逆写入开始前生效。
pub(super) fn copy_image(
    frame: &CaptureFrame,
    gate: Option<&dyn ClipboardCommitGate>,
) -> io::Result<bool> {
    publish_image(frame, gate, |png| {
        let pasteboard = NSPasteboard::generalPasteboard();
        write_png(&pasteboard, png)
    })
}

fn write_png(pasteboard: &NSPasteboard, png: &[u8]) -> io::Result<()> {
    let data = NSData::with_bytes(png);
    // SAFETY: AppKit 的类型常量在进程生命周期内有效。
    let png_type = unsafe { NSPasteboardTypePNG };
    let types = NSArray::from_slice(&[png_type]);
    // SAFETY: 类型数组只包含 PNG，数据立即写入，无需延迟供给对象。
    unsafe { pasteboard.declareTypes_owner(&types, None) };
    if !pasteboard.setData_forType(Some(&data), png_type) {
        return Err(io::Error::other("could not write PNG to macOS pasteboard"));
    }
    Ok(())
}

/// 将文本写入系统剪贴板，保留 Unicode 和换行。
pub(super) fn copy_text(text: &str) -> io::Result<()> {
    write_text(&NSPasteboard::generalPasteboard(), text)
}

fn write_text(pasteboard: &NSPasteboard, text: &str) -> io::Result<()> {
    let text = NSString::from_str(text);
    // SAFETY: AppKit 的文本类型常量在进程生命周期内有效。
    let text_type = unsafe { NSPasteboardTypeString };
    let types = NSArray::from_slice(&[text_type]);
    // SAFETY: 文本会立即写入，无需延迟供给对象。
    unsafe { pasteboard.declareTypes_owner(&types, None) };
    if !pasteboard.setString_forType(&text, text_type) {
        return Err(io::Error::other("could not write text to macOS pasteboard"));
    }
    Ok(())
}

/// 仅在用户发起贴图请求时读取系统剪贴板。
pub(super) fn read_image() -> io::Result<CaptureFrame> {
    read_pasteboard_image(&NSPasteboard::generalPasteboard())
}

fn read_pasteboard_image(pasteboard: &NSPasteboard) -> io::Result<CaptureFrame> {
    // SAFETY: AppKit 的图片类型常量在进程生命周期内有效。
    let (png_type, tiff_type) = unsafe { (NSPasteboardTypePNG, NSPasteboardTypeTIFF) };
    if let Some(data) = pasteboard.dataForType(png_type) {
        return decode::decode_png(&bounded_bytes(&data)?);
    }
    let data = pasteboard.dataForType(tiff_type).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "macOS pasteboard contains no image",
        )
    })?;
    decode_tiff(&data)
}

fn bounded_bytes(data: &NSData) -> io::Result<Vec<u8>> {
    if data.len() > decode::MAX_IMAGE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "clipboard image exceeds the input limit",
        ));
    }
    Ok(data.to_vec())
}

fn decode_tiff(data: &NSData) -> io::Result<CaptureFrame> {
    if data.len() > decode::MAX_IMAGE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "clipboard image exceeds the input limit",
        ));
    }
    let (expected_width, expected_height) = imageio::dimensions(data)?;
    let bitmap = NSBitmapImageRep::imageRepWithData(data)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid clipboard TIFF"))?;
    let width = u32::try_from(bitmap.pixelsWide())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid TIFF width"))?;
    let height = u32::try_from(bitmap.pixelsHigh())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid TIFF height"))?;
    if (width, height) != (expected_width, expected_height) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "clipboard TIFF dimensions changed",
        ));
    }
    let properties = NSDictionary::new();
    // SAFETY: 空属性字典适用于 PNG 编码，尺寸已通过上限检查。
    let png = unsafe {
        bitmap.representationUsingType_properties(NSBitmapImageFileType::PNG, &properties)
    }
    .ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "could not convert clipboard TIFF",
        )
    })?;
    decode::decode_png(&bounded_bytes(&png)?)
}

/// 将编码和取消检查与实际写入分开，允许测试不访问系统剪贴板。
fn publish_image(
    frame: &CaptureFrame,
    gate: Option<&dyn ClipboardCommitGate>,
    publish: impl FnOnce(&[u8]) -> io::Result<()>,
) -> io::Result<bool> {
    if gate.is_some_and(ClipboardCommitGate::is_cancelled) {
        return Ok(false);
    }
    let png = frame.encode_png()?;
    if let Some(gate) = gate
        && (gate.is_cancelled() || !gate.begin_clipboard_commit())
    {
        return Ok(false);
    }
    let result = publish(&png);
    if let Some(gate) = gate {
        gate.finish_clipboard_commit();
    }
    result.map(|()| true)
}

#[cfg(test)]
mod tests {
    use super::{ClipboardCommitGate, publish_image};
    use flash_shot_domain::domain::geometry::PhysicalRect;
    use flash_shot_platform::capture::{CaptureFrame, PixelFormat};
    use std::{
        io::{self, Cursor},
        sync::atomic::{AtomicUsize, Ordering},
        time::Duration,
    };

    struct Gate {
        cancelled: bool,
        allow_commit: bool,
        started: AtomicUsize,
        finished: AtomicUsize,
    }

    impl ClipboardCommitGate for Gate {
        fn is_cancelled(&self) -> bool {
            self.cancelled
        }

        fn begin_clipboard_commit(&self) -> bool {
            self.started.fetch_add(1, Ordering::SeqCst);
            self.allow_commit
        }

        fn finish_clipboard_commit(&self) {
            self.finished.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn gate(cancelled: bool, allow_commit: bool) -> Gate {
        Gate {
            cancelled,
            allow_commit,
            started: AtomicUsize::new(0),
            finished: AtomicUsize::new(0),
        }
    }

    fn frame() -> CaptureFrame {
        CaptureFrame {
            bounds: PhysicalRect {
                left: 0,
                top: 0,
                right: 2,
                bottom: 1,
            },
            width: 2,
            height: 1,
            stride: 8,
            format: PixelFormat::Bgra8,
            pixels: vec![3, 2, 1, 255, 30, 20, 10, 128].into(),
            capture_duration: Duration::ZERO,
            cpu_copy_count: 0,
        }
    }

    #[test]
    fn publishes_png_with_rgba_channels_without_using_pasteboard() {
        let gate = gate(false, true);
        let result = publish_image(&frame(), Some(&gate), |bytes| {
            let mut reader = png::Decoder::new(Cursor::new(bytes)).read_info().unwrap();
            let mut buffer = vec![0; reader.output_buffer_size().unwrap()];
            let info = reader.next_frame(&mut buffer).unwrap();
            assert_eq!((info.width, info.height), (2, 1));
            assert_eq!(info.color_type, png::ColorType::Rgba);
            assert_eq!(
                &buffer[..info.buffer_size()],
                &[1, 2, 3, 255, 10, 20, 30, 128]
            );
            Ok(())
        });
        assert!(result.unwrap());
        assert_eq!(gate.started.load(Ordering::SeqCst), 1);
        assert_eq!(gate.finished.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn cancelled_or_rejected_commit_never_publishes() {
        for gate in [gate(true, true), gate(false, false)] {
            assert!(
                !publish_image(&frame(), Some(&gate), |_| panic!("unexpected publish")).unwrap()
            );
            assert_eq!(gate.finished.load(Ordering::SeqCst), 0);
        }
    }

    #[test]
    fn encoding_failure_does_not_claim_and_publish_failure_releases_commit() {
        let gate = gate(false, true);
        let mut invalid = frame();
        invalid.stride = 1;
        assert!(publish_image(&invalid, Some(&gate), |_| panic!("unexpected publish")).is_err());
        assert_eq!(gate.started.load(Ordering::SeqCst), 0);
        let error = publish_image(&frame(), Some(&gate), |_| {
            Err(io::Error::other("pasteboard busy"))
        });
        assert_eq!(error.unwrap_err().to_string(), "pasteboard busy");
        assert_eq!(gate.started.load(Ordering::SeqCst), 1);
        assert_eq!(gate.finished.load(Ordering::SeqCst), 1);
    }
}
