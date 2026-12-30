//! Reads the preferred macOS UI language for a new settings profile.

use objc2_foundation::NSLocale;

/// Returns the first preferred language, matching the Windows selection policy.
pub(super) fn preferred_language() -> Option<String> {
    NSLocale::preferredLanguages()
        .firstObject()
        .map(|language| language.to_string())
}
