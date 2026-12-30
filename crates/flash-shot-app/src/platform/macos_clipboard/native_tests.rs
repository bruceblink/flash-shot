//! 使用独立命名剪贴板，不读取或改写用户的通用剪贴板。

use super::{
    NSBitmapImageFileType, NSBitmapImageRep, NSData, NSDictionary, NSPasteboard,
    NSPasteboardTypeString, NSPasteboardTypeTIFF, decode_tiff, read_pasteboard_image, write_png,
    write_text,
};
use std::io;

struct NamedPasteboard(objc2::rc::Retained<NSPasteboard>);

impl NamedPasteboard {
    fn new() -> Self {
        Self(NSPasteboard::pasteboardWithUniqueName())
    }
}

impl Drop for NamedPasteboard {
    fn drop(&mut self) {
        // SAFETY: releaseGlobally 释放本测试创建的独立命名剪贴板。
        let _: () = unsafe { objc2::msg_send![&*self.0, releaseGlobally] };
    }
}

fn png() -> Vec<u8> {
    let mut encoded = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut encoded, 2, 2);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&[1, 2, 3, 255, 10, 20, 30, 128, 4, 5, 6, 255, 7, 8, 9, 255])
            .unwrap();
    }
    encoded
}

#[test]
fn text_round_trip_and_missing_image() {
    let board = NamedPasteboard::new();
    let text = "截图文字\n第二行 🖼️";
    write_text(&board.0, text).unwrap();
    // SAFETY: 系统文本类型常量有效。
    let stored = board
        .0
        .stringForType(unsafe { NSPasteboardTypeString })
        .unwrap();
    assert_eq!(stored.to_string(), text);
    assert_eq!(
        read_pasteboard_image(&board.0).unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
}

#[test]
fn png_round_trip_preserves_orientation_and_alpha() {
    let board = NamedPasteboard::new();
    write_png(&board.0, &png()).unwrap();
    let frame = read_pasteboard_image(&board.0).unwrap();
    assert_eq!((frame.width, frame.height), (2, 2));
    assert_eq!(
        &*frame.pixels,
        &[3, 2, 1, 255, 30, 20, 10, 128, 6, 5, 4, 255, 9, 8, 7, 255]
    );
}

#[test]
fn tiff_is_read_from_named_pasteboard() {
    let board = NamedPasteboard::new();
    let bitmap = NSBitmapImageRep::imageRepWithData(&NSData::with_bytes(&png())).unwrap();
    // SAFETY: 空属性字典适用于 TIFF 编码。
    let tiff = unsafe {
        bitmap.representationUsingType_properties(NSBitmapImageFileType::TIFF, &NSDictionary::new())
    }
    .unwrap();
    // SAFETY: 系统 TIFF 类型常量有效。
    let tiff_type = unsafe { NSPasteboardTypeTIFF };
    let types = objc2_foundation::NSArray::from_slice(&[tiff_type]);
    // SAFETY: 测试立即写入数据，无需延迟供给对象。
    unsafe { board.0.declareTypes_owner(&types, None) };
    assert!(board.0.setData_forType(Some(&tiff), tiff_type));
    let frame = read_pasteboard_image(&board.0).unwrap();
    assert_eq!((frame.width, frame.height), (2, 2));
    assert_eq!(&frame.pixels[..4], &[3, 2, 1, 255]);
}

#[test]
fn malformed_tiff_is_rejected() {
    assert!(decode_tiff(&NSData::with_bytes(b"not a TIFF")).is_err());
}
