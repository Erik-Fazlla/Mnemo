//! Markdown export of a memo, for Obsidian / Notion / any notes folder.

use crate::store::{Context, Memo};

/// A memo's start time in the user's local time zone, already formatted by the caller.
pub struct LocalStamp<'a> {
    /// "2026-12-07"
    pub date: &'a str,
    /// "17:35:12"
    pub time: &'a str,
}

/// Where the audio is, as the note should reference it.
pub enum AudioLink<'a> {
    /// Copied inside the notes folder: embedded with an Obsidian wikilink, path relative to the folder.
    Embedded(&'a str),
    /// Left in Mnemo's data folder: a plain file link.
    External(&'a str),
    None,
}

/// A file attached to the memo, as the note should reference it.
pub enum NoteFile {
    /// Copied inside the notes folder (path relative to it) and embedded.
    Image(String),
    /// Left in Mnemo's data folder: a plain file link.
    Link { name: String, path: String },
}

/// A file name that is safe inside an Obsidian `![[...]]` embed.
pub fn embed_name(name: &str) -> String {
    name.chars().map(|c| if "[]#^|".contains(c) { '_' } else { c }).collect()
}

/// "2026-12-07 17.35.12.md": sortable, unique per second, no characters Windows forbids.
pub fn file_name(stamp: &LocalStamp) -> String {
    format!("{} {}.md", stamp.date, stamp.time.replace(':', "."))
}

fn yaml_str(s: &str) -> String {
    let escaped: String = s
        .chars()
        .flat_map(|c| match c {
            '"' => vec!['\\', '"'],
            '\\' => vec!['\\', '\\'],
            c if c.is_control() => vec![' '],
            c => vec![c],
        })
        .collect();
    format!("\"{escaped}\"")
}

fn duration(ms: Option<i64>) -> String {
    let s = (ms.unwrap_or(0) + 500) / 1000;
    format!("{}:{:02}", s / 60, s % 60)
}

fn file_url(path: &str) -> String {
    let p = path.replace('\\', "/");
    let encoded: String = p
        .chars()
        .map(|c| match c {
            ' ' => "%20".to_string(),
            '%' => "%25".to_string(),
            '#' => "%23".to_string(),
            '(' => "%28".to_string(),
            ')' => "%29".to_string(),
            c => c.to_string(),
        })
        .collect();
    format!("file:///{}", encoded.trim_start_matches('/'))
}

pub fn render(memo: &Memo, ctx: Option<&Context>, stamp: &LocalStamp, audio: AudioLink, files: &[NoteFile]) -> String {
    let mut fm = vec![
        format!("mnemo_id: {}", memo.id),
        format!("created: {}T{}", stamp.date, stamp.time),
    ];
    if memo.duration_ms.is_some() {
        fm.push(format!("duration: {}", yaml_str(&duration(memo.duration_ms))));
    }
    if let Some(l) = &memo.language {
        fm.push(format!("language: {}", yaml_str(l)));
    }
    if let Some(c) = ctx {
        if let Some(app) = &c.app_exe {
            let app = app.strip_suffix(".exe").or_else(|| app.strip_suffix(".EXE")).unwrap_or(app);
            fm.push(format!("app: {}", yaml_str(app)));
        }
        if let Some(w) = &c.window_title {
            fm.push(format!("window: {}", yaml_str(w)));
        }
    }
    if memo.edited_at.is_some() {
        fm.push("edited: true".into());
    }
    if memo.completed_at.is_some() {
        fm.push("done: true".into());
    }
    fm.push("tags: [mnemo]".into());

    let mut out = format!("---\n{}\n---\n\n", fm.join("\n"));
    let text = memo.transcript.as_deref().unwrap_or("").trim();
    if text.is_empty() && !files.is_empty() && memo.audio_path.is_empty() {
        // A typed note that is only a picture or a file.
    } else if text.is_empty() {
        out.push_str("_(no speech detected)_\n");
    } else {
        out.push_str(text);
        out.push('\n');
    }
    match audio {
        AudioLink::Embedded(rel) => out.push_str(&format!("\n![[{}]]\n", rel.replace('\\', "/"))),
        AudioLink::External(abs) => out.push_str(&format!("\n[Audio]({})\n", file_url(abs))),
        AudioLink::None => {}
    }
    for f in files {
        match f {
            NoteFile::Image(rel) => out.push_str(&format!("\n![[{}]]\n", rel.replace('\\', "/"))),
            NoteFile::Link { name, path } => {
                let label = name.replace('[', "\\[").replace(']', "\\]");
                out.push_str(&format!("\n[{label}]({})\n", file_url(path)));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Status;

    fn memo() -> Memo {
        Memo {
            id: "01ABC".into(),
            started_at: 0,
            duration_ms: Some(41_400),
            audio_path: "audio/2026/12/01ABC.wav".into(),
            status: Status::Done,
            transcript: Some("  Θέλω να φτιάξω ένα dashboard.  ".into()),
            transcript_raw: None,
            language: Some("el".into()),
            engine: None,
            error: None,
            attempts: 1,
            edited_at: None,
            deleted_at: None,
            peaks: None,
            completed_at: None,
        }
    }

    const STAMP: LocalStamp = LocalStamp { date: "2026-12-07", time: "17:35:12" };

    #[test]
    fn file_name_is_sortable_and_windows_safe() {
        assert_eq!(file_name(&STAMP), "2026-12-07 17.35.12.md");
    }

    #[test]
    fn renders_front_matter_transcript_and_embed() {
        let ctx = Context { app_exe: Some("Code.exe".into()), window_title: Some("say \"hi\" \\ there".into()) };
        let md = render(&memo(), Some(&ctx), &STAMP, AudioLink::Embedded("audio\\01ABC.wav"), &[]);
        assert_eq!(
            md,
            "---\nmnemo_id: 01ABC\ncreated: 2026-12-07T17:35:12\nduration: \"0:41\"\nlanguage: \"el\"\n\
             app: \"Code\"\nwindow: \"say \\\"hi\\\" \\\\ there\"\ntags: [mnemo]\n---\n\n\
             Θέλω να φτιάξω ένα dashboard.\n\n![[audio/01ABC.wav]]\n"
        );
    }

    #[test]
    fn external_audio_link_is_a_file_url() {
        let md = render(&memo(), None, &STAMP, AudioLink::External(r"C:\Users\me\App Data\a (1).wav"), &[]);
        assert!(md.ends_with("[Audio](file:///C:/Users/me/App%20Data/a%20%281%29.wav)\n"), "{md}");
        let md = render(&memo(), None, &STAMP, AudioLink::External(r"D:\100% #1\a.wav"), &[]);
        assert!(md.ends_with("[Audio](file:///D:/100%25%20%231/a.wav)\n"), "{md}");
    }

    #[test]
    fn typed_note_without_audio_or_duration() {
        let mut m = memo();
        m.duration_ms = None;
        m.transcript = Some(String::new());
        m.edited_at = Some(5);
        assert!(!render(&m, None, &STAMP, AudioLink::None, &[]).contains("done:"));
        m.completed_at = Some(6);
        let md = render(&m, None, &STAMP, AudioLink::None, &[]);
        assert!(!md.contains("duration"));
        assert!(md.contains("edited: true\ndone: true\n"));
        assert!(md.ends_with("_(no speech detected)_\n"));
    }

    #[test]
    fn attached_images_are_embedded_and_other_files_linked() {
        let files = [
            NoteFile::Image(format!("attachments/1 {}", embed_name("shot [1]#.png"))),
            NoteFile::Link { name: "offer [v2].pdf".into(), path: r"C:\d\offer [v2].pdf".into() },
        ];
        let md = render(&memo(), None, &STAMP, AudioLink::None, &files);
        assert!(
            md.ends_with("dashboard.\n\n![[attachments/1 shot _1__.png]]\n\n[offer \\[v2\\].pdf](file:///C:/d/offer%20[v2].pdf)\n"),
            "{md}"
        );
        let mut m = memo();
        m.transcript = None;
        m.audio_path = String::new();
        assert!(!render(&m, None, &STAMP, AudioLink::None, &files).contains("no speech"));
    }

    #[test]
    fn newlines_in_window_titles_cannot_break_yaml() {
        let ctx = Context { app_exe: None, window_title: Some("a\nb: c\u{1b}\0d".into()) };
        let md = render(&memo(), Some(&ctx), &STAMP, AudioLink::None, &[]);
        assert!(md.contains("window: \"a b: c  d\"\n"), "{md}");
    }
}
