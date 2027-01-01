use serde::{Deserialize, Serialize};
use std::path::Path;

/// Microphone boost range, in dB.
pub const MIC_BOOST_DB: (i32, i32) = (-12, 30);
pub const DICT_MAX: usize = 300;

/// A dictionary word: how it should be written, and what Mnemo wrote instead when it misheard
/// it (optional). The words also prime the speech model to expect them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct DictWord {
    pub word: String,
    pub heard: Vec<String>,
}

pub const LANGUAGES: [&str; 3] = ["auto", "el", "en"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    /// Global hotkey, Tauri accelerator syntax, e.g. "Ctrl+Alt+Space".
    pub hotkey: String,
    /// Second global hotkey: types what you say into the app that has the cursor.
    /// Empty = off. Never the same as `hotkey`.
    pub dictation_hotkey: String,
    /// Also keep each dictation as a memo in the library.
    pub dictation_save: bool,
    /// "auto", "el" or "en".
    pub language: String,
    /// Save the foreground app/window title with each memo.
    pub capture_context: bool,
    /// Add pictures copied while a memo is being recorded (screenshots) to that memo.
    pub auto_screenshots: bool,
    /// Id from `model::MODELS`.
    pub model: String,
    /// Before 0.4: one comma-separated text box. Read once and moved into `dictionary`.
    #[serde(skip_serializing)]
    pub vocabulary: String,
    /// Names and terms Mnemo should know (Dictionary tab).
    pub dictionary: Vec<DictWord>,
    /// Input device name; empty = the Windows default microphone.
    pub mic_device: String,
    /// Extra gain for a quiet microphone, in dB.
    pub mic_boost_db: i32,
    /// Folder for Markdown notes (e.g. an Obsidian vault subfolder). Empty = export off.
    pub export_folder: String,
    /// Keep notes in sync automatically as memos are transcribed, edited or deleted.
    pub export_auto: bool,
    /// Copy the audio into `<export_folder>/audio` and embed it in the note.
    pub export_audio: bool,
    /// Play a short sound when recording starts and stops.
    pub chime: bool,
    /// Check GitHub for new versions (a small JSON file; nothing about memos is sent).
    pub check_updates: bool,
    /// After a memo is transcribed, replace its WAV with a ~10x smaller Opus file.
    pub compress_audio: bool,
    /// Sunday-evening Windows notification summing up the week.
    pub weekly_digest: bool,
    /// Show memos from a week, a month and a year ago above the list.
    pub remember_this: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            hotkey: "Ctrl+Alt+Space".into(),
            dictation_hotkey: "Ctrl+Shift+Space".into(),
            dictation_save: false,
            language: "auto".into(),
            capture_context: true,
            auto_screenshots: true,
            model: crate::model::DEFAULT_MODEL.into(),
            vocabulary: String::new(),
            dictionary: Vec::new(),
            mic_device: String::new(),
            mic_boost_db: 0,
            export_folder: String::new(),
            export_auto: true,
            export_audio: false,
            chime: true,
            check_updates: true,
            compress_audio: true,
            weekly_digest: false,
            remember_this: true,
        }
    }
}

/// Dictation hotkey used when the default one is already the record hotkey.
pub const DICTATION_SPARE: &str = "Ctrl+Alt+D";

/// Two hotkey strings name the same keys ("ctrl+alt+space" = "Alt+Ctrl+Space").
pub fn same_hotkey(a: &str, b: &str) -> bool {
    let norm = |s: &str| {
        let mut parts: Vec<String> = s.split('+').map(|p| p.trim().to_lowercase()).filter(|p| !p.is_empty()).collect();
        let key = parts.pop();
        parts.sort();
        parts.extend(key);
        parts
    };
    !a.trim().is_empty() && norm(a) == norm(b)
}

impl Settings {
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str::<Settings>(&s).ok())
            .map(Settings::sanitized)
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self).expect("settings serialize"))?;
        std::fs::rename(tmp, path)
    }

    /// Replace invalid values with defaults so a hand-edited file can't break startup.
    pub fn sanitized(mut self) -> Self {
        let d = Settings::default();
        if !LANGUAGES.contains(&self.language.as_str()) {
            self.language = d.language;
        }
        if crate::model::find(&self.model).is_none() {
            self.model = d.model;
        }
        if self.hotkey.trim().is_empty() {
            self.hotkey = d.hotkey;
        }
        self.dictation_hotkey = self.dictation_hotkey.trim().to_string();
        if same_hotkey(&self.dictation_hotkey, &self.hotkey) {
            // Usually the memo key fell back to the dictation default: use the spare default.
            self.dictation_hotkey =
                if same_hotkey(DICTATION_SPARE, &self.hotkey) { String::new() } else { DICTATION_SPARE.into() };
        }
        if !self.vocabulary.trim().is_empty() && self.dictionary.is_empty() {
            self.dictionary = self
                .vocabulary
                .split([',', ';', '\n'])
                .map(|w| DictWord { word: w.trim().to_string(), heard: Vec::new() })
                .collect();
        }
        self.vocabulary.clear();
        let clip = |s: &str| s.trim().chars().take(80).collect::<String>();
        let mut seen = std::collections::HashSet::new();
        self.dictionary = std::mem::take(&mut self.dictionary)
            .into_iter()
            .map(|d| DictWord {
                word: clip(&d.word),
                heard: d.heard.iter().map(|h| clip(h)).filter(|h| !h.is_empty()).take(20).collect(),
            })
            .filter(|d| !d.word.is_empty() && seen.insert(d.word.to_lowercase()))
            .take(DICT_MAX)
            .collect();
        self.mic_boost_db = self.mic_boost_db.clamp(MIC_BOOST_DB.0, MIC_BOOST_DB.1);
        self
    }

    /// The dictionary words as Whisper's initial prompt (it only reads the last ~220 tokens, so
    /// keep it short; the first words win).
    pub fn prompt(&self) -> String {
        let mut p = String::new();
        for d in &self.dictionary {
            if p.chars().count() + d.word.chars().count() > 400 {
                break;
            }
            if !p.is_empty() {
                p.push_str(", ");
            }
            p.push_str(&d.word);
        }
        if !p.is_empty() {
            p.push('.');
        }
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_gives_defaults() {
        assert_eq!(Settings::load(Path::new("Z:/nope/settings.json")), Settings::default());
    }

    #[test]
    fn round_trip_and_partial_files() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        let s = Settings { language: "el".into(), ..Default::default() };
        s.save(&p).unwrap();
        assert_eq!(Settings::load(&p), s);
        std::fs::write(&p, r#"{"hotkey":"Ctrl+Shift+M"}"#).unwrap();
        let l = Settings::load(&p);
        assert_eq!(l.hotkey, "Ctrl+Shift+M");
        assert_eq!(l.language, "auto");
    }

    #[test]
    fn invalid_values_are_replaced() {
        let s = Settings { language: "fr".into(), model: "x".into(), hotkey: " ".into(), ..Default::default() }
            .sanitized();
        assert_eq!(s, Settings::default());
    }

    #[test]
    fn old_vocabulary_moves_into_the_dictionary() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        std::fs::write(&p, r#"{"vocabulary":"Claude, Obsidian;Tauri\n ,claude"}"#).unwrap();
        let s = Settings::load(&p);
        let words: Vec<&str> = s.dictionary.iter().map(|d| d.word.as_str()).collect();
        assert_eq!(words, ["Claude", "Obsidian", "Tauri"]);
        assert_eq!(s.prompt(), "Claude, Obsidian, Tauri.");
        s.save(&p).unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(!text.contains("vocabulary"), "{text}");
        assert_eq!(Settings::load(&p), s);
    }

    #[test]
    fn dictation_hotkey_defaults_on_and_never_clashes() {
        let d = Settings::default();
        assert_eq!(d.dictation_hotkey, "Ctrl+Shift+Space");
        assert!(!d.dictation_save);
        let s = Settings { dictation_hotkey: "alt+ctrl+space".into(), ..Default::default() }.sanitized();
        assert_eq!(s.dictation_hotkey, DICTATION_SPARE, "same keys as the memo hotkey: use the spare key");
        let s = Settings { dictation_hotkey: " Ctrl+Alt+D ".into(), ..Default::default() }.sanitized();
        assert_eq!(s.dictation_hotkey, "Ctrl+Alt+D");
        let s = Settings { hotkey: "Ctrl+Shift+Space".into(), ..Default::default() }.sanitized();
        assert_eq!(s.dictation_hotkey, DICTATION_SPARE);
        let s = Settings { hotkey: "Ctrl+Alt+D".into(), dictation_hotkey: "alt+ctrl+d".into(), ..Default::default() }.sanitized();
        assert_eq!(s.dictation_hotkey, "");
        let s = Settings { dictation_hotkey: "".into(), ..Default::default() }.sanitized();
        assert_eq!(s.dictation_hotkey, "", "turned off stays off");
        assert!(same_hotkey("Ctrl+Shift+Space", "shift+ctrl+Space"));
        assert!(!same_hotkey("Ctrl+Shift+Space", "Ctrl+Space"));
        assert!(!same_hotkey("", ""));
    }

    #[test]
    fn mic_boost_is_clamped() {
        assert_eq!(Settings { mic_boost_db: 99, ..Default::default() }.sanitized().mic_boost_db, 30);
        assert_eq!(Settings { mic_boost_db: -99, ..Default::default() }.sanitized().mic_boost_db, -12);
    }

    #[test]
    fn corrupt_file_gives_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        std::fs::write(&p, "{not json").unwrap();
        assert_eq!(Settings::load(&p), Settings::default());
    }
}
