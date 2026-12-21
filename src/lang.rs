//! Language codes as the files and servers write them (ISO 639-2 in its "B" and "T" forms, ISO 639-1, with a region
//! such as `pt-BR`), and the names Settings offers.

/// Name, 639-2/B (the canonical form here), 639-2/T, 639-1.
pub const LANGS: &[(&str, &str, &str, &str)] = &[
    ("Английский", "eng", "eng", "en"),
    ("Французский", "fre", "fra", "fr"),
    ("Немецкий", "ger", "deu", "de"),
    ("Испанский", "spa", "spa", "es"),
    ("Итальянский", "ita", "ita", "it"),
    ("Португальский", "por", "por", "pt"),
    ("Нидерландский", "dut", "nld", "nl"),
    ("Русский", "rus", "rus", "ru"),
    ("Японский", "jpn", "jpn", "ja"),
    ("Корейский", "kor", "kor", "ko"),
    ("Китайский", "chi", "zho", "zh"),
    ("Арабский", "ara", "ara", "ar"),
    ("Хинди", "hin", "hin", "hi"),
    ("Шведский", "swe", "swe", "sv"),
    ("Датский", "dan", "dan", "da"),
    ("Норвежский", "nor", "nob", "no"),
    ("Финский", "fin", "fin", "fi"),
    ("Польский", "pol", "pol", "pl"),
    ("Турецкий", "tur", "tur", "tr"),
    ("Чешский", "cze", "ces", "cs"),
    ("Венгерский", "hun", "hun", "hu"),
    ("Греческий", "gre", "ell", "el"),
    ("Иврит", "heb", "heb", "he"),
    ("Тайский", "tha", "tha", "th"),
    ("Украинский", "ukr", "ukr", "uk"),
    ("Румынский", "rum", "ron", "ro"),
];

/// The 639-2/B code of `code` when it is a known language, else the code in lower case. "" for none or "und".
pub fn canon(code: &str) -> String {
    let c = code.split(['-', '_']).next().unwrap_or("").trim().to_lowercase();
    if c == "und" || c == "zxx" || c == "mis" {
        return String::new();
    }
    let c = if c == "nb" || c == "nn" { "no".to_string() } else { c };
    match LANGS.iter().find(|l| [l.1, l.2, l.3].contains(&c.as_str())) {
        Some(l) => l.1.to_string(),
        None => c,
    }
}

/// "French" for any form of its code, the code in capitals for a language not listed, "" for none.
pub fn name(code: &str) -> String {
    let c = canon(code);
    match LANGS.iter().find(|l| l.1 == c) {
        Some(l) => l.0.to_string(),
        None => c.to_uppercase(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_form_of_a_code_is_one_language() {
        for c in ["fre", "fra", "fr", "FR", "fr-CA", "fra_FR"] {
            assert_eq!(canon(c), "fre", "{c}");
        }
        assert_eq!(canon("nb"), "nor");
        assert_eq!(canon("und"), "");
        assert_eq!(canon(""), "");
        assert_eq!(canon("tlh"), "tlh");
        assert_eq!(name("deu"), "Немецкий");
        assert_eq!(name("tlh"), "TLH");
        assert_eq!(name("und"), "");
    }
}
