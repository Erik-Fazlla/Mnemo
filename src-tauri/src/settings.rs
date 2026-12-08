use serde::{Deserialize, Serialize};
use std::path::Path;

pub const LANGUAGES: [&str; 3] = ["auto", "el", "en"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    /// Global hotkey, Tauri accelerator syntax, e.g. "Ctrl+Alt+Space".
    pub hotkey: String,
    /// "auto", "el" or "en".
    pub language: String,
    /// Save the foreground app/window title with each memo.
    pub capture_context: bool,
    /// Id from `model::MODELS`.
    pub model: String,
    /// Names and terms that help recognition (fed to Whisper as the initial prompt).
    pub vocabulary: String,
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
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            hotkey: "Ctrl+Alt+Space".into(),
            language: "auto".into(),
            capture_context: true,
            model: crate::model::DEFAULT_MODEL.into(),
            vocabulary: String::new(),
            export_folder: String::new(),
            export_auto: true,
            export_audio: false,
            chime: true,
            check_updates: true,
            compress_audio: true,
        }
    }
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
        self.vocabulary = self.vocabulary.chars().take(500).collect();
        self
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
    fn corrupt_file_gives_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        std::fs::write(&p, "{not json").unwrap();
        assert_eq!(Settings::load(&p), Settings::default());
    }
}
