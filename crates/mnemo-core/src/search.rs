//! Text normalization for search, applied to stored transcripts and to queries alike,
//! so accent marks, case and final sigma never block a match (σκεψη finds Σκέψη).

use unicode_normalization::char::is_combining_mark;
use unicode_normalization::UnicodeNormalization;

pub fn normalize(text: &str) -> String {
    let stripped: String = text
        .nfd()
        .filter(|c| !is_combining_mark(*c))
        .flat_map(char::to_lowercase)
        .map(|c| if c == 'ς' { 'σ' } else { c })
        .collect();
    stripped.nfc().collect()
}

/// The normalized words of a search query (letters and digits only, so they are safe to put
/// inside FTS5 quotes and LIKE patterns).
pub fn terms(input: &str) -> Vec<String> {
    normalize(input)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .collect()
}

/// Build an FTS5 MATCH expression from free user input: every word must match, each as a prefix.
/// Quotes every token so user punctuation can never become FTS5 syntax.
pub fn fts_query(input: &str) -> Option<String> {
    let terms: Vec<String> = normalize(input)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(|t| format!("\"{t}\"*"))
        .collect();
    if terms.is_empty() { None } else { Some(terms.join(" ")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_greek_tonos_and_lowercases() {
        assert_eq!(normalize("Σκέψη"), "σκεψη");
        assert_eq!(normalize("ΙΔΈΑ"), "ιδεα");
    }

    #[test]
    fn final_sigma_becomes_sigma() {
        assert_eq!(normalize("Ιδέες"), "ιδεεσ");
        assert_eq!(normalize("ιδεεσ"), normalize("ιδέες"));
    }

    #[test]
    fn strips_dialytika() {
        assert_eq!(normalize("Ϊ ϋ ΰ ΐ"), "ι υ υ ι");
    }

    #[test]
    fn handles_mixed_greek_english() {
        assert_eq!(normalize("Το Deadline της Παρασκευής"), "το deadline τησ παρασκευησ");
    }

    #[test]
    fn latin_accents_also_fold() {
        assert_eq!(normalize("Café naïve"), "cafe naive");
    }

    #[test]
    fn fts_query_quotes_and_prefixes_terms() {
        assert_eq!(fts_query("Σκέψη app").as_deref(), Some("\"σκεψη\"* \"app\"*"));
    }

    #[test]
    fn fts_query_neutralizes_operators() {
        assert_eq!(fts_query("a\" OR (b").as_deref(), Some("\"a\"* \"or\"* \"b\"*"));
    }

    #[test]
    fn fts_query_empty_input_is_none() {
        assert_eq!(fts_query("  ,.; "), None);
    }
}
