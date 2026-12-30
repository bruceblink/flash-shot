//! macOS 本地文字识别的引擎选择和独立工作进程。

use super::{OCR_COMMAND_TIMEOUT, OcrCancellation, OcrSupport, command};
use flash_shot_infra_macos::vision::{self, Language};
use std::{
    ffi::{OsStr, OsString},
    io::{self, Write},
    path::{Path, PathBuf},
    process::Command,
};

const WORKER: &str = "--flash-shot-vision-worker";

pub(super) enum Engine {
    Tesseract(OsString),
    Vision,
}

/// 显式配置优先，即使路径无效也由 Tesseract 返回错误。
pub(super) fn select_engine(configured: Option<OsString>, discovered: Option<PathBuf>) -> Engine {
    if let Some(path) = configured.filter(|path| !path.is_empty()) {
        Engine::Tesseract(path)
    } else if let Some(path) = discovered {
        Engine::Tesseract(path.into_os_string())
    } else {
        Engine::Vision
    }
}

fn executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

/// Finder 启动时 PATH 可能不包含 Homebrew 的默认位置。
pub(super) fn engine(configured: Option<OsString>) -> Engine {
    if configured.as_ref().is_some_and(|path| !path.is_empty()) {
        return select_engine(configured, None);
    }
    let path = std::env::var_os("PATH")
        .into_iter()
        .flat_map(|paths| std::env::split_paths(&paths).collect::<Vec<_>>())
        .map(|directory| directory.join("tesseract"))
        .chain(
            [
                "/opt/homebrew/bin/tesseract",
                "/usr/local/bin/tesseract",
                "/opt/local/bin/tesseract",
            ]
            .into_iter()
            .map(PathBuf::from),
        )
        .find(|path| executable_file(path));
    select_engine(configured, path)
}

pub(super) fn parse_language(language: &str) -> Option<Language> {
    match language {
        "eng" => Some(Language::English),
        "chi_sim" => Some(Language::SimplifiedChinese),
        "eng+chi_sim" | "chi_sim+eng" => Some(Language::ChineseAndEnglish),
        _ => None,
    }
}

fn language_argument(language: Language) -> &'static str {
    match language {
        Language::English => "eng",
        Language::SimplifiedChinese => "chi_sim",
        Language::ChineseAndEnglish => "chi_sim+eng",
    }
}

fn worker_command(action: &str, language: Language) -> io::Result<Command> {
    let mut command = Command::new(std::env::current_exe()?);
    command.args([WORKER, action, language_argument(language)]);
    Ok(command)
}

pub(super) fn check_support(
    language: &str,
    cancellation: &OcrCancellation,
) -> io::Result<OcrSupport> {
    cancellation.check()?;
    let available = match parse_language(language) {
        None => false,
        Some(language) => {
            let output = command::run(
                &mut worker_command("probe", language)?,
                OCR_COMMAND_TIMEOUT,
                cancellation,
            )?;
            cancellation.check()?;
            if !output.status.success() {
                return Err(io::Error::other("Apple Vision support check failed"));
            }
            match output.stdout.as_slice() {
                b"1" => true,
                b"0" => false,
                _ => return Err(io::Error::other("invalid Apple Vision support response")),
            }
        }
    };
    Ok(OcrSupport {
        version: "Apple Vision".to_owned(),
        language: language.to_owned(),
        language_available: available,
        apple_vision: true,
    })
}

pub(super) fn recognize(
    path: &Path,
    language: &str,
    cancellation: &OcrCancellation,
) -> io::Result<String> {
    cancellation.check()?;
    let language = parse_language(language).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::Unsupported,
            "unsupported Apple Vision language",
        )
    })?;
    let mut command = worker_command("recognize", language)?;
    command.arg(path);
    let output = command::run(&mut command, OCR_COMMAND_TIMEOUT, cancellation)?;
    cancellation.check()?;
    if !output.status.success() {
        return Err(io::Error::other("Apple Vision recognition failed"));
    }
    String::from_utf8(output.stdout)
        .map(|text| text.trim().to_owned())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid Apple Vision response"))
}

/// 只在二进制入口识别工作进程参数，避免初始化界面和应用服务。
pub(super) fn run_worker(args: impl Iterator<Item = OsString>) -> Option<i32> {
    let mut args = args;
    if args.next().as_deref() != Some(OsStr::new(WORKER)) {
        return None;
    }
    let result = worker_result(args);
    match result {
        Ok(bytes) if io::stdout().lock().write_all(&bytes).is_ok() => Some(0),
        _ => {
            let _ = writeln!(io::stderr().lock(), "Apple Vision worker failed");
            Some(1)
        }
    }
}

fn worker_result(mut args: impl Iterator<Item = OsString>) -> io::Result<Vec<u8>> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidInput, "invalid worker arguments");
    let action = args.next().ok_or_else(invalid)?;
    let language = args
        .next()
        .and_then(|value| value.into_string().ok())
        .and_then(|value| parse_language(&value))
        .ok_or_else(invalid)?;
    match action.to_str() {
        Some("probe") if args.next().is_none() => Ok(if vision::supports(language)? {
            b"1"
        } else {
            b"0"
        }
        .to_vec()),
        Some("recognize") => {
            let path = args.next().map(PathBuf::from).ok_or_else(invalid)?;
            if !path.is_absolute() || args.next().is_some() {
                return Err(invalid());
            }
            vision::recognize_png(&path, language).map(String::into_bytes)
        }
        _ => Err(invalid()),
    }
}

#[cfg(test)]
#[path = "vision_worker_tests.rs"]
mod tests;
