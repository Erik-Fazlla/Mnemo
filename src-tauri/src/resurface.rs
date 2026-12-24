//! Resurfacing old thoughts: the weekly digest (in the app and as a Sunday notification) and
//! "Remember this?" (memos from about a week, a month and a year ago).

use crate::commands::{err, memo_dtos, CmdResult, MemoDto};
use crate::state::{lock, now_ms, AppState};
use chrono::{Datelike, Duration as Days, Local, NaiveDate, TimeZone};
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_notification::NotificationExt;

const DAY: i64 = 86_400_000;
/// Topics shown in the digest.
const TOPICS: usize = 6;
/// Older memos still open shown in the digest.
const STILL_OPEN: i64 = 4;
/// When the weekly notification is due: Sunday, this hour (local time).
const DIGEST_HOUR: u32 = 18;

/// Local midnight of `date` as Unix ms (the earliest valid time that day, for DST gaps).
fn midnight(date: NaiveDate) -> i64 {
    let naive = date.and_hms_opt(0, 0, 0).unwrap_or_default();
    Local
        .from_local_datetime(&naive)
        .earliest()
        .map(|d| d.timestamp_millis())
        .unwrap_or_else(|| naive.and_utc().timestamp_millis())
}

/// Monday 00:00 of the week `offset` weeks before the one containing `now` (local time).
fn week_start(now: i64, offset: i64) -> NaiveDate {
    let today = Local.timestamp_millis_opt(now).earliest().map(|d| d.date_naive()).unwrap_or_default();
    today - Days::days(today.weekday().num_days_from_monday() as i64) - Days::weeks(offset)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Topic {
    word: String,
    memos: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Digest {
    /// Monday 00:00 and the next Monday 00:00, Unix ms.
    from: i64,
    to: i64,
    count: usize,
    /// Total length of the recordings.
    spoken_ms: i64,
    /// Memos per day, Monday first.
    days: [usize; 7],
    topics: Vec<Topic>,
    /// Open memos of the week that have a reminder.
    reminders: Vec<MemoDto>,
    /// Memos marked as done during the week, whenever they were recorded.
    done: i64,
    /// The latest memos from before the week that are still open.
    still_open: Vec<MemoDto>,
}

fn digest_for(st: &AppState, offset: i64) -> CmdResult<Digest> {
    let monday = week_start(now_ms(), offset.max(0));
    let (from, to) = (midnight(monday), midnight(monday + Days::weeks(1)));
    let (memos, done, open) = {
        let store = lock(&st.store);
        (
            store.in_range(from, to).map_err(err)?,
            store.count_completed(from, to).map_err(err)?,
            store.open_before(from, STILL_OPEN).map_err(err)?,
        )
    };
    let mut days = [0usize; 7];
    for m in &memos {
        if let Some(d) = Local.timestamp_millis_opt(m.started_at).single() {
            days[d.weekday().num_days_from_monday() as usize] += 1;
        }
    }
    let texts: Vec<&str> = memos.iter().filter_map(|m| m.transcript.as_deref()).collect();
    let topics = mnemo_core::topics::topics(&texts, TOPICS).into_iter().map(|(word, memos)| Topic { word, memos }).collect();
    let spoken_ms = memos.iter().filter_map(|m| m.duration_ms).sum();
    let count = memos.len();
    let all = memo_dtos(st, memos)?;
    let reminders = all.into_iter().filter(|m| m.reminder.is_some() && m.completed_at.is_none()).collect();
    Ok(Digest { from, to, count, spoken_ms, days, topics, reminders, done, still_open: memo_dtos(st, open)? })
}

/// The digest of this week (`weekOffset` 0) or an earlier one.
#[tauri::command]
pub fn get_digest(st: State<AppState>, week_offset: Option<i64>) -> CmdResult<Digest> {
    digest_for(&st, week_offset.unwrap_or(0))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Resurfaced {
    /// "A week ago", "A month ago", "A year ago".
    label: &'static str,
    memo: MemoDto,
}

/// How far back each "Remember this?" slot looks, and how wide its window is.
const SLOTS: [(&str, i64, i64); 3] = [("A week ago", 7, 1), ("A month ago", 30, 3), ("A year ago", 365, 7)];

/// Memos from about a week, a month and a year ago (missing ones are left out).
#[tauri::command]
pub fn get_remember(st: State<AppState>) -> CmdResult<Vec<Resurfaced>> {
    if !lock(&st.settings).remember_this {
        return Ok(Vec::new());
    }
    let now = now_ms();
    let mut found = Vec::new();
    {
        let store = lock(&st.store);
        for (label, days, window) in SLOTS {
            if let Some(m) = store.nearest(now - days * DAY, window * DAY).map_err(err)? {
                // The same memo can't fill two slots (only possible with a very wide window).
                if !found.iter().any(|(_, f): &(&str, mnemo_core::store::Memo)| f.id == m.id) {
                    found.push((label, m));
                }
            }
        }
    }
    let labels: Vec<&'static str> = found.iter().map(|(l, _)| *l).collect();
    let dtos = memo_dtos(&st, found.into_iter().map(|(_, m)| m).collect())?;
    Ok(labels.into_iter().zip(dtos).map(|(label, memo)| Resurfaced { label, memo }).collect())
}

/// The setting was seen off since the last summary check.
static OFF_SEEN: AtomicBool = AtomicBool::new(false);
/// Last summarised week (Monday), also kept here in case the marker file can't be written.
static LAST_SENT: Mutex<Option<NaiveDate>> = Mutex::new(None);

/// File in the data folder holding the Monday (YYYY-MM-DD) of the last week a summary was shown.
fn sent_marker(st: &AppState) -> std::path::PathBuf {
    st.paths.data.join("digest-sent.txt")
}

/// Shows the weekly notification once per week: from Sunday 18:00, or at the next start if the
/// PC was off then. Weeks with no memos are skipped silently.
fn maybe_notify(app: &AppHandle) {
    let st = app.state::<AppState>();
    if !lock(&st.settings).weekly_digest {
        // Turned on later: start counting from then, not with a summary of some old week.
        OFF_SEEN.store(true, Ordering::SeqCst);
        return;
    }
    let now = now_ms();
    let monday = week_start(now, 0);
    let due = midnight(monday + Days::days(6)) + DIGEST_HOUR as i64 * 3_600_000;
    // The latest week whose summary is due: this one from Sunday 18:00, else last week.
    let (week, offset) = if now >= due { (monday, 0) } else { (monday - Days::weeks(1), 1) };
    let marker = sent_marker(&st);
    let on_disk = std::fs::read_to_string(&marker).ok().and_then(|s| s.trim().parse::<NaiveDate>().ok());
    let mut in_memory = LAST_SENT.lock().unwrap_or_else(|p| p.into_inner());
    let last = on_disk.max(*in_memory);
    if last.is_some_and(|l| l >= week) {
        return;
    }
    // Remember it first (in memory too, should the file fail), so it never repeats every tick.
    *in_memory = Some(week);
    drop(in_memory);
    if let Err(e) = std::fs::write(&marker, week.to_string()) {
        log::warn!("weekly digest marker: {e}");
    }
    if OFF_SEEN.swap(false, Ordering::SeqCst) || (last.is_none() && offset == 1) {
        // Just switched on (or first run): no summary of a week that ended before that.
        return;
    }
    let d = match digest_for(&st, offset) {
        Ok(d) => d,
        Err(e) => {
            log::warn!("weekly digest: {e}");
            return;
        }
    };
    if d.count == 0 {
        return;
    }
    let title = if offset == 0 { "Your week in Mnemo" } else { "Last week in Mnemo" };
    let mut body = format!("{} memo{}", d.count, if d.count == 1 { "" } else { "s" });
    if d.done > 0 {
        body.push_str(&format!(", {} done", d.done));
    }
    if !d.topics.is_empty() {
        let words: Vec<&str> = d.topics.iter().take(3).map(|t| t.word.as_str()).collect();
        body.push_str(&format!(". Topics: {}", words.join(", ")));
    }
    if !d.reminders.is_empty() {
        body.push_str(&format!(". {} with a reminder", d.reminders.len()));
    }
    body.push('.');
    if let Err(e) = app.notification().builder().title(title).body(&body).show() {
        log::warn!("weekly digest notification: {e}");
    }
}

pub fn spawn(app: AppHandle) {
    let _ = std::thread::Builder::new().name("digest".into()).spawn(move || loop {
        maybe_notify(&app);
        std::thread::sleep(Duration::from_secs(600));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weeks_start_on_monday_midnight() {
        // Wednesday 10 Dec 2026, 15:00 local.
        let wed = Local.with_ymd_and_hms(2026, 12, 10, 15, 0, 0).unwrap().timestamp_millis();
        assert_eq!(week_start(wed, 0), NaiveDate::from_ymd_opt(2026, 12, 7).unwrap());
        assert_eq!(week_start(wed, 1), NaiveDate::from_ymd_opt(2026, 11, 30).unwrap());
        let mon = Local.with_ymd_and_hms(2026, 12, 7, 0, 0, 0).unwrap().timestamp_millis();
        assert_eq!(week_start(mon, 0), NaiveDate::from_ymd_opt(2026, 12, 7).unwrap());
        let sun = Local.with_ymd_and_hms(2026, 12, 13, 23, 59, 0).unwrap().timestamp_millis();
        assert_eq!(week_start(sun, 0), NaiveDate::from_ymd_opt(2026, 12, 7).unwrap());
        assert_eq!(midnight(week_start(wed, 0)), mon);
    }
}
