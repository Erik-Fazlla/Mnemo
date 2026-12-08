//! Reminders: read from what you said ("remind me tomorrow at 9…", «θύμισέ μου αύριο στις 9…»)
//! or set by hand, then shown as a Windows notification when due. A reminder that came due while
//! the PC was off or Mnemo was closed is shown at the next start, marked as missed.

use crate::state::{lock, now_ms, AppState};
use chrono::{Local, LocalResult, NaiveDateTime, TimeZone};
use mnemo_core::store::Store;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_notification::NotificationExt;

const TICK: Duration = Duration::from_secs(15);
/// Later than this counts as "missed" in the notification title.
const LATE_MS: i64 = 10 * 60 * 1000;
const BODY_CHARS: usize = 180;
/// Windows' own "Reminder" notification sound (follows the user's sound scheme and volume).
const REMINDER_SOUND: &str = "Reminder";

fn to_ms(t: NaiveDateTime) -> Option<i64> {
    match Local.from_local_datetime(&t) {
        LocalResult::Single(d) => Some(d.timestamp_millis()),
        // DST change: the earlier of two, or skip a time that does not exist.
        LocalResult::Ambiguous(a, _) => Some(a.timestamp_millis()),
        LocalResult::None => Local.from_local_datetime(&(t + chrono::Duration::hours(1))).earliest().map(|d| d.timestamp_millis()),
    }
}

/// Re-read a memo's text for a reminder. A reminder set by hand is never touched; one read from
/// the text follows the text (edited away = removed). Times are read relative to when the memo
/// was recorded, so "in 20 minutes" means 20 minutes after recording, however often the text is
/// edited. Returns the due time when this call set or moved a reminder.
pub fn sync_from_text(store: &Store, memo_id: &str, text: &str) -> Option<i64> {
    let existing = store.reminder(memo_id).ok().flatten();
    if existing.as_ref().is_some_and(|r| r.source == "manual") {
        return None;
    }
    let anchor = store
        .get(memo_id)
        .ok()
        .flatten()
        .and_then(|m| Local.timestamp_millis_opt(m.started_at).single())
        .map(|d| d.naive_local())
        .unwrap_or_else(|| Local::now().naive_local());
    let due = mnemo_core::reminder::parse(text, anchor).and_then(to_ms);
    match (due, existing) {
        (None, Some(_)) => {
            let _ = store.clear_reminder(memo_id);
            None
        }
        (None, None) => None,
        (Some(d), Some(r)) if r.due_at == d => None,
        // A reminder that already fired stays as it is, so re-saving the text does not re-arm it.
        (Some(_), Some(r)) if r.fired_at.is_some() => None,
        // A time that has already passed (an old memo being edited) is not set.
        (Some(d), _) if d <= now_ms() => None,
        (Some(d), _) => match store.set_reminder(memo_id, d, "auto") {
            Ok(()) => Some(d),
            Err(e) => {
                log::warn!("set reminder: {e}");
                None
            }
        },
    }
}

pub fn spawn(app: AppHandle) {
    let _ = std::thread::Builder::new().name("reminders".into()).spawn(move || loop {
        fire_due(&app);
        std::thread::sleep(TICK);
    });
}

fn fire_due(app: &AppHandle) {
    let st = app.state::<AppState>();
    let now = now_ms();
    let due = match lock(&st.store).due_reminders(now) {
        Ok(d) => d,
        Err(e) => {
            log::warn!("due reminders: {e}");
            return;
        }
    };
    if due.is_empty() {
        return;
    }
    for (r, memo) in due {
        let text = memo.transcript.as_deref().map(str::trim).filter(|t| !t.is_empty()).unwrap_or("(voice memo)");
        let mut body: String = text.chars().take(BODY_CHARS).collect();
        if text.chars().count() > BODY_CHARS {
            body.push('…');
        }
        let title = if now - r.due_at > LATE_MS {
            let when = Local.timestamp_millis_opt(r.due_at).single().map(|d| d.format("%a %d %b, %H:%M").to_string());
            format!("Missed reminder ({})", when.unwrap_or_default())
        } else {
            "Mnemo reminder".to_string()
        };
        // Without a sound name the Windows toast is silent (notify-rust maps None to no audio).
        let shown = app.notification().builder().title(&title).body(&body).sound(REMINDER_SOUND).show();
        if let Err(e) = shown {
            log::warn!("reminder notification: {e}");
        }
        log::info!("reminder fired for {}", r.memo_id);
        let _ = lock(&st.store).mark_reminder_fired(&r.memo_id, now);
        let _ = app.emit("reminder-fired", r.memo_id.clone());
    }
    let _ = app.emit("memos-changed", ());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> Store {
        let s = Store::open_in_memory().unwrap();
        s.create_memo("a", now_ms(), "a.wav", None).unwrap();
        s
    }

    #[test]
    fn relative_times_count_from_the_recording_not_from_each_edit() {
        let s = store();
        sync_from_text(&s, "a", "remind me in 20 minutes to stretch");
        let first = s.reminder("a").unwrap().unwrap().due_at;
        std::thread::sleep(std::time::Duration::from_millis(20));
        sync_from_text(&s, "a", "Remind me in 20 minutes to stretch.");
        assert_eq!(s.reminder("a").unwrap().unwrap().due_at, first);
    }

    #[test]
    fn an_old_memo_never_gets_a_reminder_in_the_past() {
        let s = Store::open_in_memory().unwrap();
        s.create_memo("old", now_ms() - 3 * 24 * 3600 * 1000, "o.wav", None).unwrap();
        assert_eq!(sync_from_text(&s, "old", "remind me tomorrow at 9"), None);
        assert!(s.reminder("old").unwrap().is_none());
    }

    #[test]
    fn text_sets_moves_and_removes_an_auto_reminder() {
        let s = store();
        assert!(sync_from_text(&s, "a", "remind me in 20 minutes to stretch").is_some());
        let r = s.reminder("a").unwrap().unwrap();
        assert_eq!(r.source, "auto");
        assert!(r.due_at > now_ms());
        sync_from_text(&s, "a", "remind me in 2 hours to stretch");
        assert!(s.reminder("a").unwrap().unwrap().due_at > r.due_at + 60 * 60 * 1000);
        sync_from_text(&s, "a", "just a thought");
        assert!(s.reminder("a").unwrap().is_none(), "edited away = removed");
    }

    #[test]
    fn a_reminder_set_by_hand_wins_over_the_text() {
        let s = store();
        s.set_reminder("a", 42, "manual").unwrap();
        assert_eq!(sync_from_text(&s, "a", "remind me in 20 minutes"), None);
        sync_from_text(&s, "a", "nothing here");
        assert_eq!(s.reminder("a").unwrap().unwrap().due_at, 42);
    }

    #[test]
    fn a_fired_reminder_is_not_rearmed_by_saving_the_text_again() {
        let s = store();
        sync_from_text(&s, "a", "remind me in 20 minutes");
        s.mark_reminder_fired("a", now_ms()).unwrap();
        sync_from_text(&s, "a", "remind me in 20 minutes!");
        assert!(s.reminder("a").unwrap().unwrap().fired_at.is_some());
    }
}
