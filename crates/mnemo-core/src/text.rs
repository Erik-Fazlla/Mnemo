//! Guards against Whisper's known failure mode of looping on a phrase
//! ("Δημιθώ δημιθώ δημιθώ δημιθώ ...").

const MAX_NGRAM: usize = 6;
/// A phrase repeated this many times in a row is treated as a loop.
pub const LOOP_REPEATS: usize = 4;

fn words(text: &str) -> Vec<&str> {
    text.split_whitespace().collect()
}

fn key(w: &str) -> String {
    crate::search::normalize(w.trim_matches(|c: char| !c.is_alphanumeric()))
}

/// True when some 1..=6 word phrase repeats `LOOP_REPEATS` or more times consecutively.
pub fn has_repetition_loop(text: &str) -> bool {
    let keys: Vec<String> = words(text).iter().map(|w| key(w)).collect();
    for n in 1..=MAX_NGRAM {
        if keys.len() < n * LOOP_REPEATS {
            break;
        }
        let mut i = 0;
        while i + n <= keys.len() {
            let mut reps = 1;
            while i + (reps + 1) * n <= keys.len() && keys[i + reps * n..i + (reps + 1) * n] == keys[i..i + n] {
                reps += 1;
            }
            if reps >= LOOP_REPEATS && keys[i..i + n].iter().any(|k| !k.is_empty()) {
                return true;
            }
            i += 1;
        }
    }
    false
}

/// Collapse any phrase repeated 3+ times in a row down to a single occurrence.
pub fn collapse_repeats(text: &str) -> String {
    let ws = words(text);
    let keys: Vec<String> = ws.iter().map(|w| key(w)).collect();
    let mut out: Vec<&str> = Vec::with_capacity(ws.len());
    let mut i = 0;
    'outer: while i < ws.len() {
        for n in (1..=MAX_NGRAM).rev() {
            if i + 3 * n > ws.len() {
                continue;
            }
            let mut reps = 1;
            while i + (reps + 1) * n <= ws.len() && keys[i + reps * n..i + (reps + 1) * n] == keys[i..i + n] {
                reps += 1;
            }
            if reps >= 3 {
                out.extend_from_slice(&ws[i..i + n]);
                i += reps * n;
                continue 'outer;
            }
        }
        out.push(ws[i]);
        i += 1;
    }
    out.join(" ")
}

/// One dictionary entry: the right spelling, and what Whisper writes instead when it mishears it
/// ("Obsidian" heard as "Oxideon", "Οψίντιαν").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Correction<'a> {
    pub word: &'a str,
    pub heard: &'a [String],
}

/// Folded form of one character for matching: lower case, no accents, final sigma as sigma.
fn fold_char(c: char) -> String {
    let mut b = [0u8; 4];
    crate::search::normalize(c.encode_utf8(&mut b))
}

/// Replace misheard forms with the dictionary word. Matching ignores case and accents and only
/// takes whole words/phrases, so "Rust" fixes "αράστ" but never the middle of "trusted".
pub fn apply_corrections(text: &str, dict: &[Correction]) -> String {
    // Folded characters, each with the byte range of the original character it came from.
    let mut folded: Vec<(char, usize, usize)> = Vec::with_capacity(text.len());
    for (start, c) in text.char_indices() {
        let end = start + c.len_utf8();
        for f in fold_char(c).chars() {
            folded.push((f, start, end));
        }
    }
    let mut pairs: Vec<(Vec<char>, &str)> = dict
        .iter()
        .flat_map(|e| e.heard.iter().map(move |h| (crate::search::normalize(h.trim()).chars().collect::<Vec<_>>(), e.word)))
        .filter(|(h, w)| !h.is_empty() && !w.trim().is_empty())
        .collect();
    pairs.sort_by(|a, b| b.0.len().cmp(&a.0.len())); // longest phrase wins
    if pairs.is_empty() {
        return text.to_string();
    }
    let boundary = |i: Option<&(char, usize, usize)>| i.is_none_or(|(c, _, _)| !c.is_alphanumeric());
    let mut out = String::with_capacity(text.len());
    let mut copied = 0; // bytes of `text` already handled
    let mut i = 0;
    while i < folded.len() {
        let hit = (i == 0 || boundary(folded.get(i - 1)))
            .then(|| {
                pairs.iter().find(|(h, _)| {
                    folded.len() - i >= h.len()
                        && folded[i..i + h.len()].iter().map(|x| x.0).eq(h.iter().copied())
                        && boundary(folded.get(i + h.len()))
                })
            })
            .flatten();
        match hit {
            Some((h, word)) => {
                let (start, end) = (folded[i].1, folded[i + h.len() - 1].2);
                out.push_str(&text[copied..start]);
                out.push_str(word.trim());
                copied = end;
                i += h.len();
                while i < folded.len() && folded[i].1 < end {
                    i += 1;
                }
            }
            None => i += 1,
        }
    }
    out.push_str(&text[copied..]);
    out
}

/// What a dictation types: the transcript, trimmed, with one trailing space so dictations in a
/// row don't run together. None when nothing was said (Whisper's silence placeholders included).
pub fn dictation_text(transcript: &str) -> Option<String> {
    let t = transcript.trim();
    let placeholder = t.starts_with('[') && t.ends_with(']') || t.starts_with('(') && t.ends_with(')');
    if t.is_empty() || placeholder {
        return None;
    }
    Some(format!("{t} "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dictation_text_trims_and_adds_one_space() {
        assert_eq!(dictation_text("  Hello there. 
"), Some("Hello there. ".to_string()));
        assert_eq!(dictation_text("Γεια σου"), Some("Γεια σου ".to_string()));
        assert_eq!(dictation_text("   "), None);
        assert_eq!(dictation_text("[BLANK_AUDIO]"), None);
        assert_eq!(dictation_text("(music)"), None);
    }

    fn fix(text: &str, word: &str, heard: &[&str]) -> String {
        let h: Vec<String> = heard.iter().map(|s| s.to_string()).collect();
        apply_corrections(text, &[Correction { word, heard: &h }])
    }

    #[test]
    fn corrections_replace_whole_words_ignoring_case_and_accents() {
        assert_eq!(fix("Το Oxideon βόλτ μου", "Obsidian", &["oxideon"]), "Το Obsidian βόλτ μου");
        assert_eq!(fix("για αράστ και ταύρι", "Rust", &["αραστ"]), "για Rust και ταύρι");
        assert_eq!(fix("ΑΡΆΣΤ.", "Rust", &["αράστ"]), "Rust.");
        assert_eq!(fix("trusted rust", "Rust", &["rust"]), "trusted Rust");
        assert_eq!(fix("Obsidian vault", "Obsidian vault", &["oxideon βολτ", "obsidian βολτ"]), "Obsidian vault");
        assert_eq!(fix("Οψίντιαν βόλτ εδώ", "Obsidian vault", &["οψιντιαν βολτ"]), "Obsidian vault εδώ");
        assert_eq!(fix("nothing here", "X", &[""]), "nothing here");
        assert_eq!(fix("", "X", &["a"]), "");
    }

    #[test]
    fn detects_single_word_loop() {
        assert!(has_repetition_loop("Δημιθώ να στείλω. Δημιθώ δημιθώ δημιθώ δημιθώ."));
    }

    #[test]
    fn detects_phrase_loop() {
        assert!(has_repetition_loop(
            "That is my phone. That is my phone. That is my phone. That is my phone."
        ));
    }

    #[test]
    fn normal_speech_is_not_a_loop() {
        assert!(!has_repetition_loop("Θέλω να φτιάξω ένα dashboard για το project, πριν το deadline."));
        assert!(!has_repetition_loop("no no no, I said three times"));
    }

    #[test]
    fn collapse_removes_loops_but_keeps_double_words() {
        assert_eq!(collapse_repeats("ok ok fine"), "ok ok fine");
        assert_eq!(collapse_repeats("γεια δημιθώ δημιθώ δημιθώ δημιθώ τέλος"), "γεια δημιθώ τέλος");
        assert_eq!(collapse_repeats("I want it. I want it. I want it. done"), "I want it. done");
    }

    #[test]
    fn collapse_of_empty_is_empty() {
        assert_eq!(collapse_repeats("   "), "");
    }
}
