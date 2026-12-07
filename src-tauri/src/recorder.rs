//! Microphone capture → 16 kHz mono PCM16 WAV on disk, flushed every 250 ms.
//!
//! cpal streams are not `Send` on every platform, so each recording owns a thread that
//! builds the stream, writes the file and finalizes it when told to stop.

use anyhow::{anyhow, bail, Context as _, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Sample};
use mnemo_core::resample::{rms, to_i16, Resampler};
use mnemo_core::wav::WavWriter;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub struct Recorder {
    stop: mpsc::Sender<()>,
    handle: JoinHandle<Result<u64>>,
}

impl Recorder {
    /// Opens the default microphone and starts writing `path`. Returns once audio is flowing
    /// (or with the reason it can't).
    /// `failed` is set if the device errors or the disk write fails mid-recording, so the
    /// controller can stop and tell the user instead of silently recording nothing.
    pub fn start(path: PathBuf, level: Arc<AtomicU32>, failed: Arc<AtomicBool>) -> Result<Self> {
        let (ready_tx, ready_rx) = mpsc::channel::<Result<()>>();
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let handle = std::thread::Builder::new()
            .name("recorder".into())
            .spawn(move || run(path, level, failed, ready_tx, stop_rx))?;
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
    path: PathBuf,
    level: Arc<AtomicU32>,
    failed: Arc<AtomicBool>,
    ready: mpsc::Sender<Result<()>>,
    stop: mpsc::Receiver<()>,
) -> Result<u64> {
    let setup = || -> Result<(cpal::Stream, mpsc::Receiver<Vec<f32>>, Resampler, WavWriter)> {
        let host = cpal::default_host();
        let device = host.default_input_device().ok_or_else(|| anyhow!("no microphone found"))?;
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
        let writer = WavWriter::create(&path).with_context(|| format!("could not create {}", path.display()))?;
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
    let mut write = |chunk: Vec<f32>, writer: &mut WavWriter| -> Result<()> {
        let out = resampler.process(&chunk);
        level.store(rms(&out).to_bits(), Ordering::Relaxed);
        writer.write_samples(&to_i16(&out))?;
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
            writer.flush()?;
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
    let ms = writer.finalize()?;
    Ok(ms)
}
