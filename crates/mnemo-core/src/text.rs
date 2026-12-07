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

#[cfg(test)]
mod tests {
    use super::*;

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
