//! Transcription speed benchmark: `cargo run --release --example bench -- <model.bin> <16k-mono.wav> [threads] [beam]`
//! Prints whisper.cpp's system info and per-stage timings to stderr.

use std::time::Instant;
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let model = &args[1];
    let wav = &args[2];
    let threads: i32 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(6);
    let beam: i32 = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(1);

    eprintln!("system_info: {}", whisper_rs::print_system_info());
    let audio = mnemo_core::wav::read_pcm16(std::path::Path::new(wav)).expect("read wav");
    let mut cp = WhisperContextParameters::default();
    cp.use_gpu(std::env::var_os("BENCH_GPU").is_some());
    let t = Instant::now();
    let ctx = WhisperContext::new_with_params(model, cp).expect("load");
    eprintln!("load: {:.1}s", t.elapsed().as_secs_f32());
    let mut state = ctx.create_state().expect("state");
    let strategy = if beam > 1 {
        SamplingStrategy::BeamSearch { beam_size: beam, patience: -1.0 }
    } else {
        SamplingStrategy::Greedy { best_of: 1 }
    };
    let mut p = FullParams::new(strategy);
    p.set_n_threads(threads);
    let lang = std::env::var("BENCH_LANG").unwrap_or_else(|_| "auto".into());
    p.set_language(Some(Box::leak(lang.into_boxed_str())));
    if let Some(ctx) = std::env::var("BENCH_AUDIO_CTX").ok().and_then(|v| v.parse::<i32>().ok()) {
        p.set_audio_ctx(ctx);
        eprintln!("audio_ctx={ctx}");
    }
    p.set_print_progress(false);
    p.set_print_realtime(false);
    let t = Instant::now();
    state.full(p, &audio).expect("full");
    let secs = t.elapsed().as_secs_f32();
    let n = state.full_n_segments().unwrap();
    let text: Vec<String> = (0..n).filter_map(|i| state.full_get_segment_text_lossy(i).ok()).collect();
    ctx.print_timings();
    println!(
        "threads={threads} beam={beam} audio={:.1}s time={secs:.1}s rtf={:.2} text={}",
        audio.len() as f32 / 16000.0,
        secs / (audio.len() as f32 / 16000.0),
        text.join(" ").trim()
    );
}
