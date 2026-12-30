use super::vision::{Engine, parse_language, select_engine};
use flash_shot_infra_macos::vision::Language;
use std::{ffi::OsString, path::PathBuf};

#[test]
fn explicit_tesseract_wins_even_when_the_path_is_invalid() {
    let configured = OsString::from("/missing/tesseract");
    let discovered = PathBuf::from("/opt/homebrew/bin/tesseract");
    assert!(matches!(
        select_engine(Some(configured.clone()), Some(discovered)),
        Engine::Tesseract(path) if path == configured
    ));
}

#[test]
fn discovered_tesseract_precedes_the_system_engine() {
    let discovered = PathBuf::from("/opt/homebrew/bin/tesseract");
    assert!(matches!(
        select_engine(None, Some(discovered.clone())),
        Engine::Tesseract(path) if path == discovered
    ));
    assert!(matches!(select_engine(None, None), Engine::Vision));
}

#[test]
fn only_supported_language_combinations_are_accepted() {
    assert_eq!(parse_language("eng"), Some(Language::English));
    assert_eq!(parse_language("chi_sim"), Some(Language::SimplifiedChinese));
    for language in ["eng+chi_sim", "chi_sim+eng"] {
        assert_eq!(parse_language(language), Some(Language::ChineseAndEnglish));
    }
    for language in ["", "fra", "eng+fra", "eng+eng", "chi_tra"] {
        assert_eq!(parse_language(language), None);
    }
}
