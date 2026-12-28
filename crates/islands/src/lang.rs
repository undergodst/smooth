//! Clawd speaks English and Russian. The words of Smooth itself are in `smooth-core`, in many more languages.
pub fn t(en: &'static str, ru: &'static str) -> &'static str {
    if smooth_core::i18n::language_code() == "ru" {
        ru
    } else {
        en
    }
}
