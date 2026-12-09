//! "Main topics" of a set of memos (the weekly digest): the words that come up in the most
//! memos, ignoring accents, case, Greek and English stopwords and spoken filler. Deterministic
//! and offline; no model needed.

use crate::search::normalize;
use std::collections::{HashMap, HashSet};

/// Greek and English words too common to be a topic, written already folded (no accents,
/// lowercase, final sigma as σ) so they compare against `normalize`d words.
const STOPWORDS: &[&str] = &[
    // English
    "the", "and", "for", "that", "this", "with", "you", "your", "are", "was", "were", "have", "has",
    "had", "but", "not", "can", "could", "should", "would", "will", "just", "about", "from", "they",
    "them", "then", "than", "there", "their", "what", "when", "where", "which", "who", "how", "why",
    "all", "any", "some", "more", "most", "very", "also", "into", "out", "our", "its", "it's", "i'm",
    "don't", "dont", "need", "want", "like", "really", "maybe", "think", "know", "get", "got", "make",
    "going", "gonna", "thing", "things", "something", "one", "two", "today", "tomorrow", "yesterday",
    "now", "later", "remind", "remember", "okay", "yeah", "well", "so", "um", "uh", "let", "lets",
    "let's", "did", "does", "doing", "been", "being", "here", "only", "after", "before", "because",
    "time", "idea", "note", "again", "still", "other", "same", "these", "those", "his", "her", "she",
    "him", "too", "way", "see", "say", "said", "use", "new", "good", "much", "many", "each", "every",
    "monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday", "morning", "evening",
    "tonight", "minutes", "hours", "week", "next", "last",
    // Greek (folded)
    "και", "του", "της", "των", "τον", "την", "στο", "στη", "στην", "στον", "στα", "στισ", "στουσ",
    "για", "που", "πωσ", "οτι", "αλλα", "οχι", "ναι", "θελω", "πρεπει", "μπορω", "μπορει", "ειναι",
    "ηταν", "εχω", "εχει", "εχουμε", "κανω", "κανει", "αυτο", "αυτη", "αυτοσ", "αυτα", "αυτεσ",
    "ενα", "μια", "ενασ", "μιασ", "ενοσ", "απο", "μετα", "πριν", "μου", "σου", "μασ", "σασ", "τουσ",
    "τισ", "τα", "τη", "το", "οι", "με", "σε", "θα", "να", "δεν", "μην", "πιο", "πολυ", "λιγο",
    "τωρα", "μετα", "αυριο", "σημερα", "χθεσ", "χτεσ", "λοιπον", "δηλαδη", "οποτε", "επισησ",
    "κατι", "τιποτα", "ολα", "ολοι", "καθε", "οταν", "εδω", "εκει", "ποιο", "ποια", "ποιοσ", "γιατι",
    "θυμισε", "θυμισου", "θυμησου", "ιδεα", "σκεψη", "ωρα", "ωρεσ", "λεπτα", "εβδομαδα", "πρωι",
    "βραδυ", "αποψε", "μεθαυριο", "δευτερα", "τριτη", "τεταρτη", "πεμπτη", "παρασκευη", "σαββατο",
    "κυριακη", "ακομα", "ακομη", "παλι", "μονο", "ετσι", "εναν", "αυτον", "αυτην", "εμενα", "εσυ",
    "εγω", "εμεισ", "εσεισ", "αυτοι", "ειπα", "λεω", "λεει", "πω", "παω", "παει", "ειμαι", "εισαι",
];

/// Topics of `texts`, most frequent first: (word as usually written, number of memos with it).
/// A word must appear in at least two memos and be at least three letters long.
pub fn topics(texts: &[&str], max: usize) -> Vec<(String, usize)> {
    let stop: HashSet<&str> = STOPWORDS.iter().copied().collect();
    // folded word -> (memo count, spellings seen and how often)
    let mut seen: HashMap<String, (usize, HashMap<String, usize>)> = HashMap::new();
    for text in texts {
        let mut in_memo: HashSet<String> = HashSet::new();
        for word in text.split(|c: char| !(c.is_alphanumeric() || c == '\'')) {
            let word = word.trim_matches('\'');
            if word.chars().count() < 3 || word.chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            let folded = normalize(word);
            if stop.contains(folded.as_str()) {
                continue;
            }
            let entry = seen.entry(folded.clone()).or_default();
            *entry.1.entry(display_form(word)).or_default() += 1;
            if in_memo.insert(folded) {
                entry.0 += 1;
            }
        }
    }
    let mut out: Vec<(String, usize, usize)> = seen
        .into_values()
        .filter(|(n, _)| *n >= 2)
        .map(|(n, spellings)| {
            let mentions: usize = spellings.values().sum();
            let word = spellings.into_iter().max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0))).map(|s| s.0).unwrap_or_default();
            (word, n, mentions)
        })
        .collect();
    // Most memos first, then most mentions, then alphabetical (ignoring case).
    out.sort_by(|a, b| b.1.cmp(&a.1).then(b.2.cmp(&a.2)).then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase())));
    out.into_iter().take(max).map(|(w, n, _)| (w, n)).collect()
}

/// Lowercase, except words that are written capitalised mid-sentence (names: Nikos, Obsidian)
/// keep their capital.
fn display_form(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) if first.is_uppercase() && chars.clone().all(|c| !c.is_uppercase()) => word.to_string(),
        _ => word.to_lowercase(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_memos_not_mentions_and_ignores_accents_and_stopwords() {
        let memos = [
            "Η τιμολόγηση για τον πελάτη, και πάλι η τιμολόγηση",
            "Πρέπει να δω την τιμολογηση και το dashboard",
            "The dashboard needs a better chart",
            "Buy milk",
        ];
        let t = topics(&memos, 5);
        assert_eq!(t[0], ("τιμολόγηση".to_string(), 2));
        assert_eq!(t[1], ("dashboard".to_string(), 2));
        assert_eq!(t.len(), 2, "single-memo words are not topics: {t:?}");
    }

    #[test]
    fn keeps_names_capitalised_and_skips_filler_and_numbers() {
        let memos = ["Call Nikos about the 2026 budget", "Nikos said the budget is fine, okay", "λοιπόν, 2026 ξανά"];
        let t = topics(&memos, 5);
        assert_eq!(t, vec![("budget".to_string(), 2), ("Nikos".to_string(), 2)]);
    }

    #[test]
    fn empty_input_gives_no_topics() {
        assert!(topics(&[], 5).is_empty());
    }
}
