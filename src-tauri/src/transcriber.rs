//! whisper.cpp engine behind a small trait, so another engine can be added later.

use anyhow::{anyhow, Result};
use mnemo_core::resample::max_window_rms;
use mnemo_core::text::{collapse_repeats, has_repetition_loop};
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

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
}

pub trait Transcriber: Send {
    fn name(&self) -> String;
    fn transcribe(&mut self, audio_16k_mono: &[f32], opts: &Options) -> Result<Transcript>;
}

/// If no 100 ms window is louder than this, the clip is silence; Whisper invents text
/// ("Thank you.") on silence. Quiet speech on a laptop mic is ~0.01+.
const SILENCE_RMS: f32 = 0.002;

pub struct Whisper {
    ctx: WhisperContext,
    model_id: String,
    gpu: bool,
}

impl Whisper {
    pub fn load(path: &std::path::Path, model_id: &str) -> Result<Self> {
        let p = path.to_str().ok_or_else(|| anyhow!("model path is not valid UTF-8"))?;
        // MNEMO_FORCE_CPU=1 runs the CPU path on a GPU build (diagnostics, or a busy GPU).
        let gpu_built = cfg!(feature = "cuda") && std::env::var_os("MNEMO_FORCE_CPU").is_none();
        let mut params = WhisperContextParameters::default();
        params.use_gpu(gpu_built);
        match WhisperContext::new_with_params(p, params) {
            Ok(ctx) => Ok(Self { ctx, model_id: model_id.into(), gpu: gpu_built }),
            Err(e) if gpu_built => {
                log::warn!("GPU model load failed ({e:?}), falling back to CPU");
                let mut cpu = WhisperContextParameters::default();
                cpu.use_gpu(false);
                let ctx = WhisperContext::new_with_params(p, cpu).map_err(|e| anyhow!("load model: {e:?}"))?;
                Ok(Self { ctx, model_id: model_id.into(), gpu: false })
            }
            Err(e) => Err(anyhow!("load model: {e:?}")),
        }
    }

    fn run(&self, audio: &[f32], opts: &Options, strategy: SamplingStrategy, temperature: f32) -> Result<Transcript> {
        let mut state = self.ctx.create_state().map_err(|e| anyhow!("create state: {e:?}"))?;
        let mut p = FullParams::new(strategy);
        let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(8) as i32;
        p.set_n_threads(threads);
        p.set_language(Some(opts.language));
        p.set_translate(false);
        p.set_no_context(true);
        p.set_suppress_blank(true);
        p.set_print_progress(false);
        p.set_print_realtime(false);
        p.set_print_special(false);
        p.set_print_timestamps(false);
        p.set_temperature(temperature);
        if !opts.vocabulary.trim().is_empty() {
            p.set_initial_prompt(opts.vocabulary.trim());
        }
        state.full(p, audio).map_err(|e| anyhow!("transcribe: {e:?}"))?;
        let n = state.full_n_segments().map_err(|e| anyhow!("{e:?}"))?;
        let mut parts = Vec::with_capacity(n as usize);
        for i in 0..n {
            let seg = state
                .full_get_segment_text_lossy(i)
                .map_err(|e| anyhow!("segment {i}: {e:?}"))?;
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
        Ok(Transcript { text: parts.join(" "), language })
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
        // whisper.cpp needs at least 1 s of audio; pad short clips with silence.
        let padded;
        let audio = if audio.len() < 17_600 {
            padded = [audio, &vec![0.0; 17_600 - audio.len()]].concat();
            &padded[..]
        } else {
            audio
        };
        // Beam search is cheap on the GPU; on the CPU greedy decoding is several times faster.
        let strategy = if self.gpu {
            SamplingStrategy::BeamSearch { beam_size: 5, patience: -1.0 }
        } else {
            SamplingStrategy::Greedy { best_of: 1 }
        };
        let first = self.run(audio, opts, strategy, 0.0)?;
        if !has_repetition_loop(&first.text) {
            return Ok(first);
        }
        log::warn!("repetition loop detected, retrying with sampling");
        let second = self.run(audio, opts, SamplingStrategy::Greedy { best_of: 5 }, 0.4)?;
        let pick = if has_repetition_loop(&second.text) { first } else { second };
        Ok(Transcript { text: collapse_repeats(&pick.text), language: pick.language })
    }
}
