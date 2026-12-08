//! Microphone capture → 16 kHz mono PCM16 WAV on disk, flushed every 250 ms.
//!
//! cpal streams are not `Send` on every platform, so each recording owns a thread that
//! builds the stream, writes the file and finalizes it when told to stop.

use anyhow::{anyhow, bail, Context as _, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Sample};
use mnemo_core::resample::{apply_gain_db, rms, to_i16, Resampler};
use mnemo_core::wav::WavWriter;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Which microphone, and how much to boost it.
#[derive(Debug, Clone, Default)]
pub struct Mic {
    /// Device name; empty or not found = the Windows default input.
    pub device: String,
    pub boost_db: i32,
}

/// Names of the input devices, the default one first.
pub fn input_devices() -> Vec<String> {
    let host = cpal::default_host();
    let default = host.default_input_device().and_then(|d| d.name().ok());
    let mut names: Vec<String> = host
        .input_devices()
        .map(|it| it.filter_map(|d| d.name().ok()).collect())
        .unwrap_or_default();
    names.dedup();
    if let Some(d) = default {
        names.retain(|n| *n != d);
        names.insert(0, d);
    }
    names
}

fn open_device(name: &str) -> Result<cpal::Device> {
    let host = cpal::default_host();
    if !name.is_empty() {
        if let Some(d) = host.input_devices().ok().and_then(|mut it| it.find(|d| d.name().is_ok_and(|n| n == name))) {
            return Ok(d);
        }
        log::warn!("microphone '{name}' not found, using the default one");
    }
    host.default_input_device().ok_or_else(|| anyhow!("no microphone found"))
}

pub struct Recorder {
    stop: mpsc::Sender<()>,
    handle: JoinHandle<Result<u64>>,
}

impl Recorder {
    /// Opens the microphone and starts writing `path` (None = only measure the level, for the
    /// microphone test in Settings). Returns once audio is flowing (or with the reason it can't).
    /// `failed` is set if the device errors or the disk write fails mid-recording, so the
    /// controller can stop and tell the user instead of silently recording nothing.
    pub fn start(path: Option<PathBuf>, mic: Mic, level: Arc<AtomicU32>, failed: Arc<AtomicBool>) -> Result<Self> {
        let (ready_tx, ready_rx) = mpsc::channel::<Result<()>>();
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let handle = std::thread::Builder::new()
            .name("recorder".into())
            .spawn(move || run(path, mic, level, failed, ready_tx, stop_rx))?;
        match ready_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(())) => Ok(Self { stop: stop_tx, handle }),
            Ok(Err(e)) => {
                let _ = handle.join();
                Err(e)
            }
            Err(_) => {
                let _ = stop_tx.send(());
                Err(anyhow!("microphone did not start within 5 seconds"))
            }
        }
    }

    /// Stops capture, finalizes the WAV. Returns the duration in milliseconds.
    pub fn stop(self) -> Result<u64> {
        let _ = self.stop.send(());
        self.handle.join().map_err(|_| anyhow!("recorder thread panicked"))?
    }
}

fn run(
    path: Option<PathBuf>,
    mic: Mic,
    level: Arc<AtomicU32>,
    failed: Arc<AtomicBool>,
    ready: mpsc::Sender<Result<()>>,
    stop: mpsc::Receiver<()>,
) -> Result<u64> {
    let setup = || -> Result<(cpal::Stream, mpsc::Receiver<Vec<f32>>, Resampler, Option<WavWriter>)> {
        let device = open_device(&mic.device)?;
        let config = device.default_input_config().context("microphone has no usable format")?;
        let rate = config.sample_rate().0;
        let channels = config.channels();
        log::info!(
            "recording from '{}' at {rate} Hz, {channels} ch, {:?}",
            device.name().unwrap_or_default(),
            config.sample_format()
        );
        let (tx, rx) = mpsc::channel::<Vec<f32>>();
        let failed_cb = failed.clone();
        let err_fn = move |e| {
            log::error!("microphone stream error: {e}");
            failed_cb.store(true, Ordering::SeqCst);
        };
        let stream_config: cpal::StreamConfig = config.clone().into();
        let stream = match config.sample_format() {
            SampleFormat::F32 => device.build_input_stream(
                &stream_config,
                move |d: &[f32], _: &_| {
                    let _ = tx.send(d.to_vec());
                },
                err_fn,
                None,
            ),
            SampleFormat::I16 => device.build_input_stream(
                &stream_config,
                move |d: &[i16], _: &_| {
                    let _ = tx.send(d.iter().map(|s| s.to_sample::<f32>()).collect());
                },
                err_fn,
                None,
            ),
            SampleFormat::U16 => device.build_input_stream(
                &stream_config,
                move |d: &[u16], _: &_| {
                    let _ = tx.send(d.iter().map(|s| s.to_sample::<f32>()).collect());
                },
                err_fn,
                None,
            ),
            SampleFormat::I32 => device.build_input_stream(
                &stream_config,
                move |d: &[i32], _: &_| {
                    let _ = tx.send(d.iter().map(|s| s.to_sample::<f32>()).collect());
                },
                err_fn,
                None,
            ),
            other => bail!("unsupported microphone sample format {other:?}"),
        }
        .context("could not open the microphone")?;
        let writer = match &path {
            Some(p) => Some(WavWriter::create(p).with_context(|| format!("could not create {}", p.display()))?),
            None => None,
        };
        stream.play().context("could not start the microphone")?;
        Ok((stream, rx, Resampler::new(rate, channels), writer))
    };

    let (stream, rx, mut resampler, mut writer) = match setup() {
        Ok(v) => v,
        Err(e) => {
            let msg = format!("{e:#}");
            let _ = ready.send(Err(e));
            bail!(msg);
        }
    };
    let _ = ready.send(Ok(()));

    let mut last_flush = Instant::now();
    let boost = mic.boost_db as f32;
    let mut write = |chunk: Vec<f32>, writer: &mut Option<WavWriter>| -> Result<()> {
        let mut out = resampler.process(&chunk);
        apply_gain_db(&mut out, boost);
        level.store(rms(&out).to_bits(), Ordering::Relaxed);
        if let Some(w) = writer {
            w.write_samples(&to_i16(&out))?;
        }
        Ok(())
    };
    loop {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(chunk) => {
                if let Err(e) = write(chunk, &mut writer) {
                    failed.store(true, Ordering::SeqCst);
                    return Err(e);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if last_flush.elapsed() >= Duration::from_millis(250) {
            if let Some(w) = writer.as_mut() {
                w.flush()?;
            }
            last_flush = Instant::now();
        }
        match stop.try_recv() {
            Ok(()) | Err(mpsc::TryRecvError::Disconnected) => break,
            Err(mpsc::TryRecvError::Empty) => {}
        }
    }
    drop(stream);
    for chunk in rx.try_iter() {
        write(chunk, &mut writer)?;
    }
    level.store(0f32.to_bits(), Ordering::Relaxed);
    match writer {
        Some(w) => Ok(w.finalize()?),
        None => Ok(0),
    }
}
