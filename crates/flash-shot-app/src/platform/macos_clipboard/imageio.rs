//! 通过 ImageIO 读取图片元数据，在 AppKit 解码前限制像素尺寸。

use super::decode::image_size;
use objc2_foundation::NSData;
use std::{ffi::c_void, io, ptr};

type Ref = *const c_void;

#[link(name = "ImageIO", kind = "framework")]
unsafe extern "C" {
    fn CGImageSourceCreateWithData(data: Ref, options: Ref) -> Ref;
    fn CGImageSourceGetCount(source: Ref) -> usize;
    fn CGImageSourceCopyPropertiesAtIndex(source: Ref, index: usize, options: Ref) -> Ref;
    static kCGImagePropertyPixelWidth: Ref;
    static kCGImagePropertyPixelHeight: Ref;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFDictionaryGetValue(dictionary: Ref, key: Ref) -> Ref;
    fn CFGetTypeID(value: Ref) -> usize;
    fn CFNumberGetTypeID() -> usize;
    fn CFNumberGetValue(number: Ref, number_type: isize, value: *mut c_void) -> bool;
    fn CFRelease(value: Ref);
}

struct Owned(Ref);

impl Owned {
    fn new(value: Ref) -> io::Result<Self> {
        if value.is_null() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid clipboard image metadata",
            ));
        }
        Ok(Self(value))
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: 此对象只保存 Create 或 Copy 返回的非空拥有引用。
        unsafe { CFRelease(self.0) };
    }
}

fn dimension(properties: &Owned, key: Ref) -> io::Result<u32> {
    let mut value = 0_i64;
    // SAFETY: properties 是 ImageIO 返回的字典，key 是系统属性常量。
    let ok = unsafe {
        let number = CFDictionaryGetValue(properties.0, key);
        !number.is_null()
            && CFGetTypeID(number) == CFNumberGetTypeID()
            && CFNumberGetValue(number, 4, (&mut value as *mut i64).cast())
    };
    if !ok {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "missing clipboard image dimensions",
        ));
    }
    u32::try_from(value).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid clipboard image dimensions",
        )
    })
}

/// NSData 与 CFData 可互用。只接受单张图片，避免解码未检查的其他帧。
pub(super) fn dimensions(data: &NSData) -> io::Result<(u32, u32)> {
    // SAFETY: NSData 与 CFData 可互用，空 options 表示使用系统默认值。
    let source = Owned::new(unsafe {
        CGImageSourceCreateWithData((data as *const NSData).cast(), ptr::null())
    })?;
    // SAFETY: source 在本函数中保持有效。
    if unsafe { CGImageSourceGetCount(source.0) } != 1 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "clipboard image must contain one frame",
        ));
    }
    // SAFETY: 已检查图片数量，索引 0 有效。
    let properties =
        Owned::new(unsafe { CGImageSourceCopyPropertiesAtIndex(source.0, 0, ptr::null()) })?;
    // SAFETY: 这两个系统属性常量在进程生命周期内有效。
    let (width, height) = unsafe {
        (
            dimension(&properties, kCGImagePropertyPixelWidth)?,
            dimension(&properties, kCGImagePropertyPixelHeight)?,
        )
    };
    image_size(width, height)?;
    Ok((width, height))
}
