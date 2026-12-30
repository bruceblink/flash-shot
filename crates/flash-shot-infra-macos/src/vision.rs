//! macOS 本地文字识别。调用方负责限制识别任务的运行时间。

/// 支持的文字识别语言。混合模式优先识别简体中文。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Language {
    English,
    SimplifiedChinese,
    ChineseAndEnglish,
}

use std::{
    ffi::{CString, c_char, c_int, c_void},
    io,
    os::unix::ffi::OsStrExt,
    path::Path,
    ptr,
};

const MAX_TEXT_BYTES: usize = 8 * 1024 * 1024;

unsafe extern "C" {
    fn fs_vision_supports(language: c_int) -> c_int;
    fn fs_vision_recognize(path: *const c_char, language: c_int, data: *mut *const c_void)
    -> c_int;
    fn CFDataGetLength(data: *const c_void) -> isize;
    fn CFDataGetBytePtr(data: *const c_void) -> *const u8;
    fn CFRelease(data: *const c_void);
}

fn language_code(language: Language) -> c_int {
    match language {
        Language::English => 0,
        Language::SimplifiedChinese => 1,
        Language::ChineseAndEnglish => 2,
    }
}

fn path_argument(path: &Path) -> io::Result<CString> {
    CString::new(path.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid image path"))
}

fn status_error(status: c_int) -> io::Error {
    let (kind, message) = match status {
        1 => (
            io::ErrorKind::Unsupported,
            "local text recognition is unavailable",
        ),
        2 => (io::ErrorKind::InvalidData, "invalid PNG image"),
        3 => (
            io::ErrorKind::InvalidData,
            "image or recognized text exceeds the limit",
        ),
        _ => (io::ErrorKind::Other, "local text recognition failed"),
    };
    io::Error::new(kind, message)
}

/// 查询当前系统的 Vision 识别模型是否支持所选语言。
pub fn supports(language: Language) -> io::Result<bool> {
    // SAFETY: 语言值由本模块转换，原生函数不接收指针。
    match unsafe { fs_vision_supports(language_code(language)) } {
        0 => Ok(false),
        1 => Ok(true),
        -1 => Err(status_error(1)),
        _ => Err(status_error(4)),
    }
}

struct OwnedData(*const c_void);

impl Drop for OwnedData {
    fn drop(&mut self) {
        // SAFETY: 成功的原生调用返回一个拥有的 CFData 引用。
        unsafe { CFRelease(self.0) };
    }
}

/// 从 PNG 文件执行本地识别。错误不包含路径或识别内容。
pub fn recognize_png(path: &Path, language: Language) -> io::Result<String> {
    let path = path_argument(path)?;
    let mut data = ptr::null();
    // SAFETY: 路径以 NUL 结尾，输出地址在调用期间有效。
    let status = unsafe { fs_vision_recognize(path.as_ptr(), language_code(language), &mut data) };
    if status != 0 {
        return Err(status_error(status));
    }
    if data.is_null() {
        return Err(status_error(4));
    }
    let data = OwnedData(data);
    // SAFETY: data 持有 CFData，字节在复制结束前有效。
    let (length, bytes) = unsafe { (CFDataGetLength(data.0), CFDataGetBytePtr(data.0)) };
    if length < 0 || length as usize > MAX_TEXT_BYTES || (length > 0 && bytes.is_null()) {
        return Err(status_error(3));
    }
    if length == 0 {
        return Ok(String::new());
    }
    // SAFETY: CFData 提供长度为 length 的有效字节，且上面已核对边界。
    let bytes = unsafe { std::slice::from_raw_parts(bytes, length as usize) };
    String::from_utf8(bytes.to_vec()).map_err(|_| status_error(4))
}

#[cfg(test)]
mod tests {
    use super::{Language, language_code, path_argument, status_error};
    use std::{io, path::Path};

    #[test]
    fn language_codes_are_distinct() {
        assert_eq!(language_code(Language::English), 0);
        assert_eq!(language_code(Language::SimplifiedChinese), 1);
        assert_eq!(language_code(Language::ChineseAndEnglish), 2);
    }

    #[test]
    fn paths_preserve_unicode_and_spaces() {
        let path = Path::new("/tmp/窗口 截图.png");
        assert_eq!(
            path_argument(path).unwrap().to_bytes(),
            "/tmp/窗口 截图.png".as_bytes()
        );
    }

    #[test]
    fn errors_do_not_expose_paths_or_image_content() {
        assert_eq!(
            path_argument(Path::new("bad\0path")).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        assert_eq!(status_error(2).kind(), io::ErrorKind::InvalidData);
        assert_eq!(status_error(3).kind(), io::ErrorKind::InvalidData);
        assert_eq!(status_error(1).kind(), io::ErrorKind::Unsupported);
        assert_eq!(status_error(4).kind(), io::ErrorKind::Other);
    }
}
