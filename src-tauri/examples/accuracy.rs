//! Accuracy check: transcribe a set of clips with several model / audio settings and compare
//! with what was really said.
//!
//!   cargo run --release --features cuda --example accuracy -- <clips.json> <models dir> [out.md]
//!
//! clips.json: [{ "file": "D:/x/a.wav", "reference": "what was said", "label": "el" }, ...]
//! ("reference" may be empty: then only the outputs are listed side by side.)
//! Audio may be WAV or Ogg Opus. Every model file found in <models dir> is tried, each on the
//! original audio and on the same audio after Opus compression (what Mnemo stores).

use mnemo_app::transcriber::{Options, Transcriber, Whisper};
use mnemo_core::search::normalize;
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(serde::Deserialize)]
struct Clip {
    file: PathBuf,
    #[serde(default)]
    reference: String,
    #[serde(default)]
    label: String,
}

fn words(s: &str) -> Vec<String> {
    normalize(s).split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string).collect()
}

/// Word edit distance (substitutions + insertions + deletions).
fn edits(a: &[String], b: &[String]) -> usize {
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut cur = vec![i + 1; b.len() + 1];
        for (j, y) in b.iter().enumerate() {
            cur[j + 1] = (prev[j] + usize::from(x != y)).min(prev[j + 1] + 1).min(cur[j] + 1);
        }
        prev = cur;
    }
    prev[b.len()]
}

fn opus_round_trip(audio: &[f32]) -> Vec<f32> {
    let dir = std::env::temp_dir().join(format!("mnemo-acc-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("x.ogg");
    // Same as Mnemo's compression: levelled, then encoded.
    let pcm: Vec<i16> = mnemo_core::resample::auto_gain(audio).iter().map(|s| (s * 32768.0).round().clamp(-32768.0, 32767.0) as i16).collect();
    mnemo_core::opus_file::encode(&pcm, &p).unwrap();
    let out = mnemo_core::opus_file::read(&p).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    out
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    anyhow::ensure!(args.len() >= 3, "usage: accuracy <clips.json> <models dir> [out.md]");
    let clips: Vec<Clip> = serde_json::from_str(&std::fs::read_to_string(&args[1])?)?;
    let mut models: Vec<PathBuf> = std::fs::read_dir(&args[2])?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "bin") && p.file_name().unwrap().to_string_lossy().starts_with("ggml-"))
        .collect();
    models.sort();
    // MNEMO_ACC_MODELS=q8_0 runs only models whose file name contains that text.
    if let Ok(only) = std::env::var("MNEMO_ACC_MODELS") {
        models.retain(|m| m.to_string_lossy().contains(&only));
    }
    let out_path = args.get(3).map(PathBuf::from);

    let audio: Vec<Vec<f32>> = clips.iter().map(|c| mnemo_core::opus_file::read_any(&c.file)).collect::<Result<_, _>>()?;
    // Optional dictionary words to test, e.g. MNEMO_ACC_VOCAB="Obsidian, YouTube, Rust, Tauri"
    let vocab = std::env::var("MNEMO_ACC_VOCAB").unwrap_or_default();
    let mut forms: Vec<(&str, bool, bool, &str)> = vec![
        ("WAV as recorded", false, false, ""),
        ("WAV levelled", false, true, ""),
        ("Opus levelled", true, true, ""),
    ];
    if !vocab.is_empty() {
        forms.push(("Opus levelled + words", true, true, vocab.as_str()));
    }

    let mut md = String::from("# Accuracy check\n\n");
    let mut summary = String::from("| Model | Audio | Word error rate | Words wrong | Time |\n|---|---|---|---|---|\n");
    let mut details = String::new();
    for model in &models {
        let id = model.file_stem().unwrap().to_string_lossy().trim_start_matches("ggml-").to_string();
        let mut w = Whisper::load(model, &id)?;
        for &(form, round_trip, auto_level, vocabulary) in &forms {
            let opts = Options { language: "auto", vocabulary, auto_level, abort: None };
            let (mut errs, mut total) = (0usize, 0usize);
            let t = Instant::now();
            details.push_str(&format!("\n## {id} · {form}\n\n| # | Lang | Errors | Transcript |\n|---|---|---|---|\n"));
            for (i, (clip, a)) in clips.iter().zip(&audio).enumerate() {
                let a = if round_trip { opus_round_trip(a) } else { a.clone() };
                let tr = w.transcribe(&a, &opts)?;
                let (r, h) = (words(&clip.reference), words(&tr.text));
                let e = if r.is_empty() { None } else { Some(edits(&r, &h)) };
                if let Some(e) = e {
                    errs += e;
                    total += r.len();
                }
                details.push_str(&format!(
                    "| {} | {} | {} | {} |\n",
                    i + 1,
                    tr.language.as_deref().unwrap_or(&clip.label),
                    e.map(|e| format!("{e}/{}", r.len())).unwrap_or_else(|| "–".into()),
                    tr.text.replace('|', "/")
                ));
                eprintln!("{id} {form} #{}: {}", i + 1, tr.text);
            }
            let wer = if total > 0 { format!("{:.1}%", 100.0 * errs as f64 / total as f64) } else { "–".into() };
            summary.push_str(&format!("| {id} | {form} | {wer} | {errs}/{total} | {:.1}s |\n", t.elapsed().as_secs_f32()));
        }
    }
    md.push_str(&summary);
    md.push_str("\n## References\n\n| # | Clip | What was said |\n|---|---|---|\n");
    for (i, c) in clips.iter().enumerate() {
        let name = Path::new(&c.file).file_name().unwrap().to_string_lossy();
        md.push_str(&format!("| {} | {name} | {} |\n", i + 1, c.reference));
    }
    md.push_str(&details);
    match out_path {
        Some(p) => std::fs::write(&p, &md)?,
        None => println!("{md}"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_errors_ignore_case_accents_and_punctuation() {
        assert_eq!(edits(&words("Θύμισέ μου αύριο, στις 9!"), &words("θυμισε μου αυριο στις 9")), 0);
        assert_eq!(edits(&words("a b c"), &words("a x c d")), 2);
        assert_eq!(edits(&words("a b"), &words("")), 2);
    }
}
