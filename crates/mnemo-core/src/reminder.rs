//! Spot spoken reminders in a transcript, in Greek or English, and work out when they are due:
//! "remind me tomorrow at 9 to call Nikos", "θύμισέ μου την Παρασκευή στις 5 να πληρώσω το
//! νοίκι", "remind me in 20 minutes", "υπενθύμιση σε μισή ώρα".
//!
//! Rule-based on purpose: offline, instant and predictable. It only acts when the memo asks for
//! a reminder ("remind me", "θύμισέ μου", "υπενθύμιση"...), so ordinary memos that merely
//! mention a time never get one. Anything it cannot read can be set by hand in the app.

use crate::search::normalize;
use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime, NaiveTime};

/// Normalized (accent-free, lower-case) phrases that ask for a reminder.
const TRIGGERS: [&str; 12] = [
    "remind me",
    "reminder",
    "set a reminder",
    "θυμισε μου",
    "θυμησε μου",
    "θυμισε με",
    "θυμησε με",
    "θυμιζε μου",
    "υπενθυμιση",
    "υπενθυμισε μου",
    "να μου θυμισεισ",
    "μου θυμιζεισ",
];

/// Default times for a day without a time, and for parts of the day.
const MORNING: (u32, u32) = (9, 0);
const NOON: (u32, u32) = (13, 0);
const AFTERNOON: (u32, u32) = (17, 0);
const EVENING: (u32, u32) = (20, 0);

pub fn asks_for_reminder(text: &str) -> bool {
    let n = normalize(text);
    TRIGGERS.iter().any(|t| contains_phrase(&n, t))
}

fn contains_phrase(hay: &str, phrase: &str) -> bool {
    hay.match_indices(phrase).any(|(i, _)| {
        let before = hay[..i].chars().next_back();
        let after = hay[i + phrase.len()..].chars().next();
        !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
    })
}

/// Split into words, keeping clock times like "9:30" / "9.30" as one token.
fn tokens(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let chars: Vec<char> = text.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        let joins_time = (c == ':' || c == '.')
            && cur.chars().all(|d| d.is_ascii_digit())
            && !cur.is_empty()
            && chars.get(i + 1).is_some_and(|d| d.is_ascii_digit());
        if c.is_alphanumeric() || joins_time || (c == '\'' && cur == "o") {
            cur.push(c);
        } else if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    // "9pm" / "9:30am" -> "9", "pm"
    let mut split = Vec::with_capacity(out.len());
    for t in out {
        let lower = t.as_str();
        let digits_end = lower.find(|c: char| !(c.is_ascii_digit() || c == ':' || c == '.')).unwrap_or(lower.len());
        if digits_end > 0 && digits_end < lower.len() && matches!(&lower[digits_end..], "am" | "pm") {
            split.push(lower[..digits_end].to_string());
            split.push(lower[digits_end..].to_string());
        } else {
            split.push(t);
        }
    }
    split
}

fn number(word: &str) -> Option<i64> {
    if let Ok(n) = word.parse::<i64>() {
        return Some(n);
    }
    Some(match word {
        "a" | "an" | "one" | "ενα" | "μια" | "ενασ" => 1,
        "two" | "δυο" | "δυω" => 2,
        "three" | "τρεισ" | "τρια" => 3,
        "four" | "τεσσερισ" | "τεσσερα" => 4,
        "five" | "πεντε" => 5,
        "six" | "εξι" => 6,
        "seven" | "εφτα" | "επτα" => 7,
        "eight" | "οχτω" | "οκτω" => 8,
        "nine" | "εννια" | "εννεα" => 9,
        "ten" | "δεκα" => 10,
        "eleven" | "εντεκα" => 11,
        "twelve" | "δωδεκα" => 12,
        "fifteen" | "δεκαπεντε" => 15,
        "twenty" | "εικοσι" => 20,
        "thirty" | "τριαντα" => 30,
        "forty" | "σαραντα" => 40,
        "fifty" | "πενηντα" => 50,
        _ => return None,
    })
}

/// Minutes per unit word.
fn unit_minutes(word: &str) -> Option<i64> {
    Some(match word {
        "minute" | "minutes" | "min" | "mins" | "λεπτο" | "λεπτα" => 1,
        "hour" | "hours" | "ωρα" | "ωρεσ" => 60,
        "day" | "days" | "μερα" | "μερεσ" | "ημερα" | "ημερεσ" => 24 * 60,
        "week" | "weeks" | "εβδομαδα" | "εβδομαδεσ" => 7 * 24 * 60,
        _ => return None,
    })
}

fn weekday(word: &str) -> Option<u32> {
    // Days from Monday (0) to Sunday (6).
    Some(match word {
        "monday" | "δευτερα" => 0,
        "tuesday" | "τριτη" => 1,
        "wednesday" | "τεταρτη" => 2,
        "thursday" | "πεμπτη" => 3,
        "friday" | "παρασκευη" => 4,
        "saturday" | "σαββατο" => 5,
        "sunday" | "κυριακη" => 6,
        _ => return None,
    })
}

/// Words that may come right before a weekday ("on Friday", "την Παρασκευή"). Greek weekday
/// names double as ordinals ("τρίτη" = third), so a bare one is not taken as a date.
fn weekday_lead(word: &str) -> bool {
    matches!(
        word,
        "on" | "next" | "this" | "by" | "την" | "τη" | "το" | "αυτη" | "αυτην" | "αυτο" | "επομενη" | "ερχομενη" | "ερχομενο" | "μεχρι"
    )
}

#[derive(Default, Debug)]
struct Found {
    delta_min: Option<i64>,
    day_offset: Option<i64>,
    weekday: Option<u32>,
    time: Option<(u32, u32)>,
    pm: Option<bool>,
    part: Option<(u32, u32)>,
}

fn clock(token: &str) -> Option<(u32, u32)> {
    let (h, m) = match token.split_once([':', '.']) {
        Some((h, m)) => (h.parse().ok()?, m.parse().ok()?),
        None => (number(token)? as u32, 0),
    };
    (h <= 24 && m < 60).then_some((h % 24, m))
}

fn scan(t: &[String]) -> Found {
    let mut f = Found::default();
    let w = |i: usize| t.get(i).map(String::as_str).unwrap_or("");
    let mut i = 0;
    while i < t.len() {
        let cur = w(i);
        match cur {
            // Relative: "in 20 minutes", "σε 2 ώρες", "in half an hour", "σε μισή ώρα".
            "in" | "σε" | "μετα" | "after" => {
                let half_of = match (w(i + 1), w(i + 2), w(i + 3)) {
                    ("μιση" | "half", u, _) if unit_minutes(u).is_some() => unit_minutes(u),
                    ("half", "a" | "an", u) => unit_minutes(u),
                    _ => None,
                };
                if let Some(u) = half_of {
                    f.delta_min = Some(u / 2);
                } else if matches!(w(i + 1), "ενα" | "a" | "an") && matches!(w(i + 2), "τεταρτο" | "quarter") {
                    f.delta_min = Some(15);
                } else if let (Some(n), Some(u)) = (number(w(i + 1)), unit_minutes(w(i + 2))) {
                    f.delta_min = Some(n * u);
                }
            }
            "today" | "σημερα" => f.day_offset = Some(0),
            "tonight" | "αποψε" => {
                f.day_offset = Some(0);
                f.part.get_or_insert(EVENING);
            }
            "tomorrow" | "αυριο" => {
                if !(w(i.wrapping_sub(1)) == "after" && w(i.wrapping_sub(2)) == "day") {
                    f.day_offset = Some(1);
                }
                if w(i + 1) == "morning" || w(i + 1) == "πρωι" {
                    f.part = Some(MORNING);
                }
            }
            "μεθαυριο" => f.day_offset = Some(2),
            "day" if w(i + 1) == "after" && w(i + 2) == "tomorrow" => f.day_offset = Some(2),
            // Clock times: "at 9", "at 9:30", "στις 5", "στισ πεντε και μιση".
            "at" | "στισ" | "στη" | "στην" | "για" | "around" | "γυρω" => {
                let mut j = i + 1;
                if matches!(w(j), "around" | "about" | "τισ" | "κατα") {
                    j += 1;
                }
                if let Some((h, mut m)) = clock(w(j)) {
                    let mut h = h as i64;
                    match (w(j + 1), w(j + 2), w(j + 3)) {
                        ("και", "μιση", _) | ("and", "a", "half") => m = 30,
                        ("και", "τεταρτο", _) => m = 15,
                        ("παρα", "τεταρτο", _) => {
                            h -= 1;
                            m = 45;
                        }
                        _ => {}
                    }
                    if w(j + 1) == "και" && number(w(j + 2)).is_some_and(|n| n < 60) && w(j + 3) == "λεπτα" {
                        m = number(w(j + 2)).unwrap_or(0) as u32;
                    }
                    f.time = Some((h.rem_euclid(24) as u32, m));
                    i = j;
                } else if matches!(w(j), "noon" | "midday") {
                    f.time = Some((12, 0));
                } else if w(j) == "midnight" {
                    f.time = Some((23, 59));
                }
            }
            "am" | "πμ" => f.pm = Some(false),
            "pm" | "μμ" => f.pm = Some(true),
            "o'clock" | "oclock" => {}
            "noon" | "midday" if f.time.is_none() => f.time = Some((12, 0)),
            "morning" | "πρωι" => f.part = Some(MORNING),
            "μεσημερι" => f.part = Some(NOON),
            "afternoon" | "απογευμα" => f.part = Some(AFTERNOON),
            "evening" | "night" | "βραδυ" => f.part = Some(EVENING),
            _ => {
                if let Some(d) = weekday(cur) {
                    // English names are never ordinals; Greek ones need "την"/"το"/... before them.
                    if cur.is_ascii() || weekday_lead(w(i.wrapping_sub(1))) {
                        f.weekday = Some(d);
                    }
                }
                // A bare clock right after a date word: "tomorrow 9:30", "αύριο 10".
                if f.time.is_none() && cur.contains([':', '.']) {
                    if let Some(c) = clock(cur) {
                        f.time = Some(c);
                    }
                }
            }
        }
        i += 1;
    }
    f
}

/// When the reminder in `text` is due, or None when the memo does not ask for one or gives no
/// time at all. `now` is local time. The result is always in the future.
pub fn parse(text: &str, now: NaiveDateTime) -> Option<NaiveDateTime> {
    let norm = normalize(text);
    if !TRIGGERS.iter().any(|t| contains_phrase(&norm, t)) {
        return None;
    }
    let f = scan(&tokens(&norm));
    let today = now.date();

    // Hour of a spoken clock time, adjusted for am/pm and the part of the day.
    let resolved_time = f.time.map(|(h, m)| {
        let h = match (f.pm, f.part) {
            (Some(true), _) if h < 12 => h + 12,
            (Some(false), _) if h == 12 => 0,
            (Some(_), _) => h,
            (None, Some(p)) if p.0 >= 13 && h < 12 => h + 12,
            (None, Some(_)) => h,
            // "at 5" with nothing else: 1-7 o'clock almost always means the afternoon.
            (None, None) if (1..=7).contains(&h) => h + 12,
            (None, None) => h,
        };
        (h, m)
    });

    if let Some(d) = f.delta_min {
        // "in 2 days at 9" keeps the clock time; "in 20 minutes" is relative to now.
        if d >= 24 * 60 {
            if let Some((h, m)) = resolved_time.or(f.part) {
                return at(today + Duration::days(d / (24 * 60)), h, m).filter(|t| *t > now);
            }
        }
        return Some(now + Duration::minutes(d.max(1)));
    }

    let date = if let Some(off) = f.day_offset {
        Some(today + Duration::days(off))
    } else {
        f.weekday.map(|wd| {
            let ahead = (wd as i64 - today.weekday().num_days_from_monday() as i64).rem_euclid(7);
            today + Duration::days(if ahead == 0 { 7 } else { ahead })
        })
    };

    let (h, m) = match (resolved_time, f.part, date) {
        (Some(t), _, _) => t,
        (None, Some(p), _) => p,
        (None, None, Some(_)) => MORNING,
        (None, None, None) => return None, // "remind me to call Nikos": no time given
    };
    let due = match date {
        Some(d) => at(d, h, m)?,
        None => {
            let t = at(today, h, m)?;
            if t > now { t } else { t + Duration::days(1) }
        }
    };
    (due > now).then_some(due)
}

fn at(d: NaiveDate, h: u32, m: u32) -> Option<NaiveDateTime> {
    NaiveTime::from_hms_opt(h, m, 0).map(|t| d.and_time(t))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Wednesday 2026-12-09, 10:15.
    fn now() -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 12, 9).unwrap().and_hms_opt(10, 15, 0).unwrap()
    }
    fn on(day: u32, h: u32, m: u32) -> Option<NaiveDateTime> {
        Some(NaiveDate::from_ymd_opt(2026, 12, day).unwrap().and_hms_opt(h, m, 0).unwrap())
    }
    fn p(s: &str) -> Option<NaiveDateTime> {
        parse(s, now())
    }

    #[test]
    fn english() {
        assert_eq!(p("Remind me tomorrow at 9 to call Nikos."), on(10, 9, 0));
        assert_eq!(p("remind me tomorrow at 9:30pm about the bins"), on(10, 21, 30));
        assert_eq!(p("Remind me at 5 to pick up the kids"), on(9, 17, 0));
        assert_eq!(p("Remind me in 20 minutes to check the oven"), Some(now() + Duration::minutes(20)));
        assert_eq!(p("remind me in two hours"), Some(now() + Duration::minutes(120)));
        assert_eq!(p("remind me in half an hour"), Some(now() + Duration::minutes(30)));
        assert_eq!(p("Remind me on Friday to pay rent"), on(11, 9, 0));
        assert_eq!(p("remind me next monday at 10am"), on(14, 10, 0));
        assert_eq!(p("Remind me tonight to send the invoice"), on(9, 20, 0));
        assert_eq!(p("remind me tomorrow morning"), on(10, 9, 0));
        assert_eq!(p("remind me the day after tomorrow at noon"), on(11, 12, 0));
        assert_eq!(p("Set a reminder for Saturday evening"), on(12, 20, 0));
        assert_eq!(p("remind me at 9 to stretch"), on(10, 9, 0), "9:00 already passed today -> tomorrow");
        assert_eq!(p("remind me in 3 days at 8am"), on(12, 8, 0));
    }

    #[test]
    fn greek() {
        assert_eq!(p("Θύμισέ μου αύριο στις 9 να πάρω τον Νίκο."), on(10, 9, 0));
        assert_eq!(p("θύμισέ μου την Παρασκευή στις 5 να πληρώσω το νοίκι"), on(11, 17, 0));
        assert_eq!(p("Θύμισέ μου σε 20 λεπτά να κλείσω τον φούρνο"), Some(now() + Duration::minutes(20)));
        assert_eq!(p("υπενθύμιση σε μισή ώρα"), Some(now() + Duration::minutes(30)));
        assert_eq!(p("θύμισέ μου σε δύο ώρες"), Some(now() + Duration::minutes(120)));
        assert_eq!(p("Θύμισέ μου απόψε να στείλω το τιμολόγιο"), on(9, 20, 0));
        assert_eq!(p("θύμισέ μου μεθαύριο το πρωί"), on(11, 9, 0));
        assert_eq!(p("θύμισέ μου αύριο στις πέντε και μισή"), on(10, 17, 30));
        assert_eq!(p("θύμισέ μου στις 11 και τέταρτο"), on(9, 11, 15));
        assert_eq!(p("θύμισέ μου το Σάββατο το απόγευμα"), on(12, 17, 0));
        assert_eq!(p("θύμισε μου αύριο 10:30 το ραντεβού"), on(10, 10, 30));
        assert_eq!(p("θύμισέ μου την Τρίτη στις 8 το βράδυ"), on(15, 20, 0));
    }

    #[test]
    fn mixed_language() {
        assert_eq!(p("Θύμισέ μου tomorrow at 3 να κάνω το deploy"), on(10, 15, 0));
        assert_eq!(p("remind me αύριο στις 10 για το meeting"), on(10, 10, 0));
    }

    #[test]
    fn no_reminder_without_a_request_or_a_time() {
        assert_eq!(p("Meeting tomorrow at 9 with Nikos"), None, "a time alone is not a request");
        assert_eq!(p("Αύριο στις 9 έχω ραντεβού"), None);
        assert_eq!(p("Remind me to call Nikos"), None, "no time given");
        assert_eq!(p("Η τρίτη ιδέα είναι καλύτερη, θύμισέ μου"), None, "ordinal τρίτη is not Tuesday");
        assert_eq!(p("the reminders feature needs work"), None, "'reminders' is not 'reminder'");
    }

    #[test]
    fn detects_requests() {
        assert!(asks_for_reminder("Θύμισέ μου κάτι"));
        assert!(asks_for_reminder("REMIND ME later"));
        assert!(!asks_for_reminder("I remember that"));
    }
}
