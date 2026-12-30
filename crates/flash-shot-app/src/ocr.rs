//! Lazily invoked local OCR through Tesseract or macOS Vision.

use std::{
    ffi::OsString,
    fs::{self, OpenOptions},
    io,
    path::{Path, PathBuf},
    process::{Command, Output},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use crate::platform::capture::CaptureFrame;

mod command;
pub(crate) use command::{OcrCancellation, OcrCancellationSource};
#[cfg(target_os = "macos")]
mod vision;
#[cfg(all(test, target_os = "macos"))]
#[path = "ocr/vision_tests.rs"]
mod vision_tests;

const TESSERACT_PATH_ENV: &str = "FLASH_SHOT_TESSERACT";
const TESSERACT_LANGUAGE_ENV: &str = "FLASH_SHOT_OCR_LANGUAGE";
const OCR_COMMAND_TIMEOUT: Duration = Duration::from_secs(20);

#[cfg(windows)]
const WINDOWS_TESSERACT_PATHS: [&str; 2] = [
    r"C:\Program Files\Tesseract-OCR\tesseract.exe",
    r"C:\Program Files (x86)\Tesseract-OCR\tesseract.exe",
];

/// Read-only local OCR readiness information used before the user begins a capture workflow.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OcrSupport {
    version: String,
    language: String,
    language_available: bool,
    apple_vision: bool,
}

impl OcrSupport {
    pub fn version(&self) -> &str {
        &self.version
    }

    pub fn language(&self) -> &str {
        &self.language
    }

    pub const fn language_available(&self) -> bool {
        self.language_available
    }

    pub const fn uses_apple_vision(&self) -> bool {
        self.apple_vision
    }
}

/// Checks the selected local engine and language without creating an image.
pub fn check_support(configured_language: Option<&str>) -> io::Result<OcrSupport> {
    check_support_cancellable(configured_language, &OcrCancellation::default())
}

pub(crate) fn check_support_cancellable(
    configured_language: Option<&str>,
    cancellation: &OcrCancellation,
) -> io::Result<OcrSupport> {
    cancellation.check()?;
    let language = configured_language.unwrap_or(&language()).to_owned();
    #[cfg(target_os = "macos")]
    let executable = match vision::engine(std::env::var_os(TESSERACT_PATH_ENV)) {
        vision::Engine::Tesseract(executable) => executable,
        vision::Engine::Vision => return vision::check_support(&language, cancellation),
    };
    #[cfg(not(target_os = "macos"))]
    let executable = executable_path();
    let version_output = run_tesseract_command_with_executable(
        executable.clone(),
        vec![OsString::from("--version")],
        cancellation,
    )?;
    if !version_output.status.success() {
        return Err(ocr_command_error("--version", &version_output));
    }
    let languages_output = run_tesseract_command_with_executable(
        executable,
        vec![OsString::from("--list-langs")],
        cancellation,
    )?;
    if !languages_output.status.success() {
        return Err(ocr_command_error("--list-langs", &languages_output));
    }
    cancellation.check()?;
    let languages = listed_languages(&languages_output.stdout);
    Ok(OcrSupport {
        version: tesseract_version(&version_output.stdout),
        language_available: language
            .split('+')
            .all(|requested| languages.iter().any(|available| available == requested)),
        language,
        apple_vision: false,
    })
}

/// Runs the local OCR executable only when the user explicitly requests text recognition.
pub fn recognize(frame: &CaptureFrame) -> io::Result<String> {
    recognize_with_language(frame, None)
}

/// Runs local OCR with a saved language preset, falling back to the environment for legacy setups.
pub fn recognize_with_language(
    frame: &CaptureFrame,
    configured_language: Option<&str>,
) -> io::Result<String> {
    recognize_cancellable(frame, configured_language, &OcrCancellation::default())
}

pub(crate) fn recognize_cancellable(
    frame: &CaptureFrame,
    configured_language: Option<&str>,
    cancellation: &OcrCancellation,
) -> io::Result<String> {
    cancellation.check()?;
    let image_path = temporary_image_path()?;
    let temporary = TemporaryImage::create(image_path)?;
    frame.save_png(temporary.path())?;
    cancellation.check()?;

    let language = configured_language.unwrap_or(&language()).to_owned();
    #[cfg(target_os = "macos")]
    let executable = match vision::engine(std::env::var_os(TESSERACT_PATH_ENV)) {
        vision::Engine::Tesseract(executable) => executable,
        vision::Engine::Vision => {
            return vision::recognize(temporary.path(), &language, cancellation);
        }
    };
    #[cfg(not(target_os = "macos"))]
    let executable = executable_path();
    let output = run_tesseract_command_with_executable(
        executable,
        command_arguments(temporary.path(), &language),
        cancellation,
    )?;
    cancellation.check()?;
    if !output.status.success() {
        let diagnostic = String::from_utf8_lossy(&output.stderr);
        return Err(io::Error::other(format!(
            "local OCR exited with {}{}",
            output.status,
            diagnostic
                .lines()
                .next()
                .map(|line| format!(": {line}"))
                .unwrap_or_default()
        )));
    }
    String::from_utf8(output.stdout)
        .map(|text| text.trim().to_owned())
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

fn run_tesseract_command_with_executable(
    executable: OsString,
    arguments: Vec<OsString>,
    cancellation: &OcrCancellation,
) -> io::Result<Output> {
    let mut child = Command::new(executable);
    child.args(arguments);
    command::run(&mut child, OCR_COMMAND_TIMEOUT, cancellation)
}

/// Selects an explicit executable override, common Windows install paths, or PATH lookup.
#[cfg(not(target_os = "macos"))]
fn executable_path() -> OsString {
    if let Some(configured) = std::env::var_os(TESSERACT_PATH_ENV).filter(|value| !value.is_empty())
    {
        return configured;
    }
    #[cfg(windows)]
    if let Some(installed) = WINDOWS_TESSERACT_PATHS
        .iter()
        .map(Path::new)
        .find(|path| path.is_file())
    {
        return installed.as_os_str().to_owned();
    }
    OsString::from("tesseract")
}

/// Dispatches the private worker before the desktop application initializes.
#[cfg(target_os = "macos")]
pub fn run_vision_worker_from_args() -> Option<i32> {
    vision::run_worker(std::env::args_os().skip(1))
}

fn language() -> String {
    std::env::var(TESSERACT_LANGUAGE_ENV).unwrap_or_else(|_| "eng".to_owned())
}

fn ocr_command_error(arguments: &str, output: &std::process::Output) -> io::Error {
    io::Error::other(format!(
        "Tesseract {arguments} exited with {}{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
            .lines()
            .next()
            .map(|line| format!(": {line}"))
            .unwrap_or_default()
    ))
}

fn tesseract_version(output: &[u8]) -> String {
    String::from_utf8_lossy(output)
        .lines()
        .next()
        .unwrap_or("unknown version")
        .trim()
        .to_owned()
}

fn listed_languages(output: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(output)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("List of available languages"))
        .map(str::to_owned)
        .collect()
}

fn command_arguments(image_path: &Path, language: &str) -> Vec<OsString> {
    vec![
        image_path.as_os_str().to_owned(),
        OsString::from("stdout"),
        OsString::from("--psm"),
        OsString::from("6"),
        OsString::from("-l"),
        OsString::from(language),
    ]
}

fn temporary_image_path() -> io::Result<PathBuf> {
    let directory = std::env::temp_dir().join("flash-shot-ocr");
    fs::create_dir_all(&directory)?;
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    Ok(directory.join(format!("ocr-{}-{timestamp}.png", std::process::id())))
}

struct TemporaryImage {
    path: PathBuf,
}

impl TemporaryImage {
    fn create(path: PathBuf) -> io::Result<Self> {
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?;
        Ok(Self { path })
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TemporaryImage {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::{
        OCR_COMMAND_TIMEOUT, TemporaryImage, command_arguments, listed_languages,
        temporary_image_path,
    };
    use std::{ffi::OsString, path::Path, time::Duration};

    #[test]
    fn ocr_commands_have_a_bounded_timeout() {
        assert_eq!(OCR_COMMAND_TIMEOUT, Duration::from_secs(20));
    }

    #[cfg(windows)]
    #[test]
    fn common_windows_tesseract_paths_are_absolute_and_executable_named() {
        assert!(super::WINDOWS_TESSERACT_PATHS.iter().all(|path| {
            let path = Path::new(path);
            path.is_absolute()
                && path
                    .file_name()
                    .is_some_and(|name| name.eq_ignore_ascii_case("tesseract.exe"))
        }));
    }

    #[test]
    fn tesseract_uses_stdout_without_a_persistent_output_file() {
        let arguments = command_arguments(Path::new("selection.png"), "eng+chi_sim");

        assert_eq!(
            arguments,
            [
                OsString::from("selection.png"),
                OsString::from("stdout"),
                OsString::from("--psm"),
                OsString::from("6"),
                OsString::from("-l"),
                OsString::from("eng+chi_sim"),
            ]
        );
    }

    #[test]
    fn temporary_ocr_image_is_removed_when_the_task_finishes() {
        let path = temporary_image_path().unwrap();
        let image = TemporaryImage::create(path.clone()).unwrap();

        assert!(path.is_file());
        drop(image);
        assert!(!path.exists());
    }

    // Ordinary tests never invoke an external installation. The explicit
    // B5 acceptance invocation requires an actual executable and pass marker.
    #[test]
    fn b5_ocr_real_tesseract_support_when_requested() {
        if std::env::var_os("FLASH_SHOT_B5_OCR_REAL_REQUIRED").as_deref()
            != Some(std::ffi::OsStr::new("1"))
        {
            return;
        }
        let exe =
            std::env::var_os(super::TESSERACT_PATH_ENV).expect("explicit Tesseract executable");
        assert!(Path::new(&exe).is_file(), "Tesseract executable must exist");
        let support = super::check_support(Some("eng")).unwrap();
        assert!(
            support
                .version()
                .to_ascii_lowercase()
                .starts_with("tesseract ")
        );
        assert_eq!(support.language(), "eng");
        assert!(support.language_available(), "English tessdata is required");
        println!(
            "B5_OCR_REAL_SUPPORT_PASS version={} language={} available=true",
            support.version(),
            support.language()
        );
    }

    #[test]
    fn language_listing_skips_the_tesseract_header() {
        assert_eq!(
            listed_languages(
                b"List of available languages in C:\\tessdata/ (3):\nchi_sim\neng\nosd\n"
            ),
            ["chi_sim", "eng", "osd"]
        );
    }
}
