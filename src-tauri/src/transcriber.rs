//! whisper.cpp engine behind a small trait, so another engine can be added later.

use anyhow::{anyhow, Result};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use mnemo_core::resample::{auto_gain, max_window_rms};
use mnemo_core::text::{collapse_repeats, has_repetition_loop};
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperState};

#[derive(Debug, Clone, PartialEq)]
pub struct Transcript {
    pub text: String,
    pub language: Option<String>,
}

pub struct Options<'a> {
    /// "auto", "el", "en"
    pub language: &'a str,
    /// Names/terms that should be recognised.
    pub vocabulary: &'a str,
    /// Raise quiet recordings to a normal level before transcribing (see `auto_gain`).
    pub auto_level: bool,
    /// When this flag turns true, whisper stops early and `transcribe` returns `Aborted`.
    /// It must outlive the call (it lives in the app state).
    pub abort: Option<&'a Arc<AtomicBool>>,
}

/// Returned (as the error) when `Options::abort` stopped a transcription.
#[derive(Debug)]
pub struct Aborted;

impl std::fmt::Display for Aborted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("transcription aborted")
    }
}

impl std::error::Error for Aborted {}

unsafe extern "C" fn abort_requested(user_data: *mut std::ffi::c_void) -> bool {
    // SAFETY: user_data is the AtomicBool inside an Arc that outlives the whisper call.
    unsafe { (*(user_data as *const AtomicBool)).load(Ordering::Relaxed) }
}

pub trait Transcriber: Send {
    fn name(&self) -> String;
    fn transcribe(&mut self, audio_16k_mono: &[f32], opts: &Options) -> Result<Transcript>;
}

/// If no 100 ms window is louder than this, the clip is silence; Whisper invents text
/// ("Thank you.") on silence. Quiet speech on a laptop mic is ~0.01+.
const SILENCE_RMS: f32 = 0.002;

/// Encoder context for a clip on the CPU. Whisper always pads to 30 s (1500 frames, 50 per
/// second); encoding only the real length (+ margin) is the single biggest CPU speed-up
/// (9 s clip on an i5-9400F: 24 s -> 8 s). Only for clips that fit in one 30 s window.
pub fn cpu_audio_ctx(samples: usize) -> i32 {
    let secs = samples as f32 / 16_000.0;
    if secs > 28.0 {
        return 0; // multi-window audio: use the full context
    }
    let frames = (secs * 50.0).ceil() as i32 + 64; // ~1.3 s margin
    (((frames + 63) / 64) * 64).clamp(256, 1500)
}

/// Pick between Greek and English from whisper's language probabilities.
fn el_or_en(probs: &[f32]) -> Option<&'static str> {
    let p = |code: &str| whisper_rs::get_lang_id(code).and_then(|i| probs.get(i as usize).copied());
    match (p("el"), p("en")) {
        (Some(el), Some(en)) => Some(if en > el { "en" } else { "el" }),
        _ => None,
    }
}

/// Whisper's initial prompt from the dictionary words. A bare list of Latin-script words pulls
/// Greek speech into Latin letters ("Nao, que su ti maria"), so for Greek the list sits inside a
/// short Greek sentence that keeps the model writing Greek.
fn prompt_for(language: &str, words: &str) -> String {
    let words = words.trim();
    if words.is_empty() {
        return String::new();
    }
    match language {
        "el" => format!("Σημείωση στα ελληνικά. Λέξεις: {words}"),
        _ => words.to_string(),
    }
}

/// GPU builds: make sure the CUDA DLLs load before using the GPU. A DLL that is missing at
/// transcription time would otherwise kill the process (a delay-load fault, not a Rust error).
fn gpu_dlls_ok() -> bool {
    #[cfg(all(windows, feature = "cuda"))]
    if let Err(e) = crate::cuda_dll::preflight() {
        log::warn!("GPU unavailable, transcribing on the CPU: {e}");
        return false;
    }
    true
}

pub struct Whisper {
    ctx: WhisperContext,
    model_id: String,
    gpu: bool,
    /// CPU path: language of the previous memo, tried first (usually right, saving a pass).
    last_lang: &'static str,
}

impl Whisper {
    pub fn load(path: &std::path::Path, model_id: &str) -> Result<Self> {
        let p = path.to_str().ok_or_else(|| anyhow!("model path is not valid UTF-8"))?;
        // MNEMO_FORCE_CPU=1 runs the CPU path on a GPU build (diagnostics, or a busy GPU).
        let gpu_built = cfg!(feature = "cuda") && std::env::var_os("MNEMO_FORCE_CPU").is_none() && gpu_dlls_ok();
        let mut params = WhisperContextParameters::default();
        params.use_gpu(gpu_built);
        let make = |ctx, gpu| Self { ctx, model_id: model_id.into(), gpu, last_lang: "el" };
        match WhisperContext::new_with_params(p, params) {
            Ok(ctx) => Ok(make(ctx, gpu_built)),
            Err(e) if gpu_built => {
                log::warn!("GPU model load failed ({e:?}), falling back to CPU");
                let mut cpu = WhisperContextParameters::default();
                cpu.use_gpu(false);
                let ctx = WhisperContext::new_with_params(p, cpu).map_err(|e| anyhow!("load model: {e:?}"))?;
                Ok(make(ctx, false))
            }
            Err(e) => Err(anyhow!("load model: {e:?}")),
        }
    }

    fn threads() -> i32 {
        std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(8) as i32
    }

    /// One whisper pass. Returns the state too, so the caller can run language detection on it
    /// (which then reuses the reduced encoder context set by this pass).
    #[allow(clippy::too_many_arguments)]
    fn run(
        &self,
        audio: &[f32],
        language: &str,
        vocabulary: &str,
        audio_ctx: i32,
        strategy: SamplingStrategy,
        temperature: f32,
        abort: Option<&Arc<AtomicBool>>,
    ) -> Result<(Transcript, WhisperState)> {
        let mut state = self.ctx.create_state().map_err(|e| anyhow!("create state: {e:?}"))?;
        let mut p = FullParams::new(strategy);
        p.set_n_threads(Self::threads());
        p.set_language(Some(language));
        p.set_translate(false);
        p.set_no_context(true);
        p.set_suppress_blank(true);
        p.set_print_progress(false);
        p.set_print_realtime(false);
        p.set_print_special(false);
        p.set_print_timestamps(false);
        p.set_temperature(temperature);
        if audio_ctx > 0 {
            p.set_audio_ctx(audio_ctx);
        }
        let prompt = prompt_for(language, vocabulary);
        if !prompt.is_empty() {
            p.set_initial_prompt(&prompt);
        }
        if let Some(flag) = abort {
            // SAFETY: a plain extern fn reading an AtomicBool whose Arc outlives this call.
            unsafe {
                p.set_abort_callback(Some(abort_requested));
                p.set_abort_callback_user_data(Arc::as_ptr(flag) as *mut std::ffi::c_void);
            }
        }
        let result = state.full(p, audio);
        if abort.is_some_and(|f| f.load(Ordering::Relaxed)) {
            return Err(Aborted.into());
        }
        result.map_err(|e| anyhow!("transcribe: {e:?}"))?;
        let n = state.full_n_segments().map_err(|e| anyhow!("{e:?}"))?;
        let mut parts = Vec::with_capacity(n as usize);
        for i in 0..n {
            let seg = state.full_get_segment_text_lossy(i).map_err(|e| anyhow!("segment {i}: {e:?}"))?;
            let seg = seg.trim();
            if !seg.is_empty() {
                parts.push(seg.to_string());
            }
        }
        let language = state
            .full_lang_id_from_state()
            .ok()
            .and_then(whisper_rs::get_lang_str)
            .map(str::to_string);
        Ok((Transcript { text: parts.join(" "), language }, state))
    }

    /// Greek or English, from whisper's language detection on the first 30 s. Mnemo only
    /// transcribes these two, so a quiet or mumbled clip can't come out as Spanish or Korean.
    fn detect_el_en(&self, audio: &[f32]) -> Option<&'static str> {
        let mut state = self.ctx.create_state().ok()?;
        state.pcm_to_mel(audio, Self::threads() as usize).ok()?;
        let (_, probs) = state.lang_detect(0, Self::threads() as usize).ok()?;
        el_or_en(&probs)
    }

    /// CPU: short encoder context, and no separate full-size language-detection pass.
    /// Transcribe in the last-used language, detect el/en on the same (cheap) state, and redo
    /// the pass only when the memo turns out to be in the other language.
    fn run_cpu_fast(&mut self, audio: &[f32], opts: &Options, ctx_n: i32, strategy: SamplingStrategy) -> Result<Transcript> {
        if opts.language != "auto" {
            return Ok(self.run(audio, opts.language, opts.vocabulary, ctx_n, strategy, 0.0, opts.abort)?.0);
        }
        let first_lang = self.last_lang;
        let (mut tr, state) = self.run(audio, first_lang, opts.vocabulary, ctx_n, strategy.clone(), 0.0, opts.abort)?;
        let detected = state
            .lang_detect(0, Self::threads() as usize)
            .ok()
            .and_then(|(_, probs)| el_or_en(&probs))
            .unwrap_or(first_lang);
        drop(state);
        if detected != first_lang {
            log::info!("language looks like {detected}, not {first_lang}; transcribing again");
            tr = self.run(audio, detected, opts.vocabulary, ctx_n, strategy, 0.0, opts.abort)?.0;
        }
        self.last_lang = detected;
        tr.language = Some(detected.to_string());
        Ok(tr)
    }
}

impl Transcriber for Whisper {
    fn name(&self) -> String {
        format!("whisper-{}{}", self.model_id, if self.gpu { "-gpu" } else { "" })
    }

    fn transcribe(&mut self, audio: &[f32], opts: &Options) -> Result<Transcript> {
        if max_window_rms(audio, 1600) < SILENCE_RMS {
            return Ok(Transcript { text: String::new(), language: None });
        }
        let leveled;
        let audio = if opts.auto_level {
            leveled = auto_gain(audio);
            &leveled[..]
        } else {
            audio
        };
        // whisper.cpp needs at least 1 s of audio; pad short clips with silence.
        let padded;
        let audio = if audio.len() < 17_600 {
            padded = [audio, &vec![0.0; 17_600 - audio.len()]].concat();
            &padded[..]
        } else {
            audio
        };
        let cpu_ctx = if self.gpu { 0 } else { cpu_audio_ctx(audio.len()) };
        // Full-context paths: settle el/en first instead of letting whisper pick any language.
        let full_lang = || -> &str {
            if opts.language != "auto" {
                return opts.language;
            }
            self.detect_el_en(audio).unwrap_or(self.last_lang)
        };
        let mut first = if self.gpu {
            // Beam search and full context are cheap on the GPU.
            let lang = full_lang();
            let s = SamplingStrategy::BeamSearch { beam_size: 5, patience: -1.0 };
            let mut t = self.run(audio, lang, opts.vocabulary, 0, s, 0.0, opts.abort)?.0;
            t.language = Some(lang.to_string());
            t
        } else if cpu_ctx > 0 {
            self.run_cpu_fast(audio, opts, cpu_ctx, SamplingStrategy::Greedy { best_of: 1 })?
        } else {
            let lang = full_lang();
            let mut t = self.run(audio, lang, opts.vocabulary, 0, SamplingStrategy::Greedy { best_of: 1 }, 0.0, opts.abort)?.0;
            t.language = Some(lang.to_string());
            t
        };
        if let Some(l) = first.language.as_deref() {
            self.last_lang = if l == "en" { "en" } else { "el" };
        }
        first.text = first.text.trim().to_string();
        if !has_repetition_loop(&first.text) {
            return Ok(first);
        }
        log::warn!("repetition loop detected, retrying with sampling at full context");
        let lang = first.language.clone().unwrap_or_else(|| self.last_lang.to_string());
        let (mut second, _) = self.run(audio, &lang, opts.vocabulary, 0, SamplingStrategy::Greedy { best_of: 5 }, 0.4, opts.abort)?;
        second.language = Some(lang);
        let pick = if has_repetition_loop(&second.text) { first } else { second };
        Ok(Transcript { text: collapse_repeats(&pick.text), language: pick.language })
    }
}

#[cfg(test)]
mod tests {
    use super::{cpu_audio_ctx, prompt_for};

    #[test]
    fn greek_prompt_wraps_the_words_in_greek() {
        assert_eq!(prompt_for("el", ""), "");
        assert_eq!(prompt_for("en", " Rust, Tauri. "), "Rust, Tauri.");
        assert!(prompt_for("el", "Rust, Tauri.").starts_with("Σημείωση στα ελληνικά."));
    }

    #[test]
    fn audio_ctx_scales_with_length_and_falls_back_for_long_audio() {
        assert_eq!(cpu_audio_ctx(16_000), 256); // 1 s -> minimum
        assert_eq!(cpu_audio_ctx(147_000), 576); // 9.2 s -> 460+64 = 524 frames, rounded up to 576
        assert_eq!(cpu_audio_ctx(16_000 * 28), 1472);
        assert_eq!(cpu_audio_ctx(16_000 * 29), 0);
        assert_eq!(cpu_audio_ctx(16_000 * 120), 0);
    }
}
