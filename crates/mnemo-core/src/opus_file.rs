//! Compact storage for finished recordings: Ogg Opus, 16 kHz mono, ~24 kbit/s
//! (about 180 KB per minute instead of 1.9 MB for WAV). Speech stays clear and Whisper reads it
//! back as well as the WAV. Browsers (the app's player) and Obsidian play `.ogg` Opus natively.
//!
//! Recording still goes to WAV first, because a WAV survives a crash mid-recording; the WAV is
//! replaced by the `.ogg` only after the memo is transcribed.

use crate::wav;
use ogg::writing::{PacketWriteEndInfo, PacketWriter};
use ogg::PacketReader;
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Write};
use std::path::Path;

pub const BITRATE: i32 = 24_000;
const RATE: u32 = wav::SAMPLE_RATE;
/// 20 ms frames.
const FRAME: usize = (RATE / 50) as usize;
/// Ogg Opus granule positions always count 48 kHz samples.
const GRANULE_PER_FRAME: u64 = 48_000 / 50;
const SERIAL: u32 = 0x4d4e_4d4f; // "MNMO"

fn other<E: std::fmt::Display>(e: E) -> io::Error {
    io::Error::other(e.to_string())
}

fn opus_head(pre_skip_48k: u16) -> Vec<u8> {
    let mut h = Vec::with_capacity(19);
    h.extend_from_slice(b"OpusHead");
    h.push(1); // version
    h.push(1); // channels
    h.extend_from_slice(&pre_skip_48k.to_le_bytes());
    h.extend_from_slice(&RATE.to_le_bytes()); // original input rate (informational)
    h.extend_from_slice(&0i16.to_le_bytes()); // output gain
    h.push(0); // channel mapping family
    h
}

fn opus_tags() -> Vec<u8> {
    let vendor = b"Mnemo";
    let mut t = Vec::new();
    t.extend_from_slice(b"OpusTags");
    t.extend_from_slice(&(vendor.len() as u32).to_le_bytes());
    t.extend_from_slice(vendor);
    t.extend_from_slice(&0u32.to_le_bytes()); // no comments
    t
}

/// Encode 16 kHz mono PCM16 samples to an Ogg Opus file.
pub fn encode(samples: &[i16], out: &Path) -> io::Result<()> {
    let mut enc = opus::Encoder::new(RATE, opus::Channels::Mono, opus::Application::Voip).map_err(other)?;
    enc.set_bitrate(opus::Bitrate::Bits(BITRATE)).map_err(other)?;
    enc.set_vbr(true).map_err(other)?;
    // Lookahead is reported at the encoder's rate; Ogg Opus wants it at 48 kHz.
    let pre_skip = (enc.get_lookahead().map_err(other)? as u32 * (48_000 / RATE)) as u16;

    let file = File::create(out)?;
    let mut w = PacketWriter::new(BufWriter::new(file));
    w.write_packet(opus_head(pre_skip), SERIAL, PacketWriteEndInfo::EndPage, 0)?;
    w.write_packet(opus_tags(), SERIAL, PacketWriteEndInfo::EndPage, 0)?;

    // Pad the end with silence so the encoder's lookahead is flushed out too.
    let needed = samples.len() + pre_skip as usize * RATE as usize / 48_000;
    let frames = needed.div_ceil(FRAME).max(1);
    let total_granule = samples.len() as u64 * (48_000 / RATE as u64) + pre_skip as u64;
    let mut frame = vec![0i16; FRAME];
    let mut buf = vec![0u8; 4000];
    for i in 0..frames {
        frame.fill(0);
        let start = (i * FRAME).min(samples.len());
        let end = ((i + 1) * FRAME).min(samples.len());
        frame[..end - start].copy_from_slice(&samples[start..end]);
        let n = enc.encode(&frame, &mut buf).map_err(other)?;
        let last = i + 1 == frames;
        // The last page's granule marks where real audio ends, so players trim the padding.
        let granule = if last { total_granule } else { (i as u64 + 1) * GRANULE_PER_FRAME };
        let end_info = if last {
            PacketWriteEndInfo::EndStream
        } else if (i + 1) % 50 == 0 {
            PacketWriteEndInfo::EndPage // one page per second keeps pages small
        } else {
            PacketWriteEndInfo::NormalPacket
        };
        w.write_packet(buf[..n].to_vec(), SERIAL, end_info, granule)?;
    }
    let mut inner = w.into_inner();
    inner.flush()?;
    inner.into_inner().map_err(|e| e.into_error())?.sync_all()?;
    Ok(())
}

/// Decode a Mnemo Ogg Opus file to 16 kHz mono f32 samples in -1.0..1.0.
pub fn read(path: &Path) -> io::Result<Vec<f32>> {
    let mut r = PacketReader::new(BufReader::new(File::open(path)?));
    let head = r.read_packet().map_err(other)?.ok_or_else(|| other("empty Opus file"))?;
    if head.data.len() < 19 || &head.data[0..8] != b"OpusHead" || head.data[9] != 1 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "not a Mnemo Opus file"));
    }
    let pre_skip_48k = u16::from_le_bytes([head.data[10], head.data[11]]) as u64;
    let _tags = r.read_packet().map_err(other)?;

    let mut dec = opus::Decoder::new(RATE, opus::Channels::Mono).map_err(other)?;
    let mut pcm = vec![0f32; FRAME * 6]; // room for the longest (120 ms) packet
    let mut out = Vec::new();
    let mut end_granule = None;
    while let Some(p) = r.read_packet().map_err(other)? {
        let n = dec.decode_float(&p.data, &mut pcm, false).map_err(other)?;
        out.extend_from_slice(&pcm[..n]);
        if p.last_in_stream() {
            end_granule = Some(p.absgp_page());
        }
    }
    let ratio = 48_000 / RATE as u64;
    let skip = ((pre_skip_48k / ratio) as usize).min(out.len());
    out.drain(..skip);
    if let Some(g) = end_granule {
        let keep = (g.saturating_sub(pre_skip_48k) / ratio) as usize;
        out.truncate(keep);
    }
    Ok(out)
}

/// Read a memo's audio, WAV or Ogg Opus, as 16 kHz mono f32 for the transcriber.
pub fn read_any(path: &Path) -> io::Result<Vec<f32>> {
    match path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref() {
        Some("ogg") | Some("opus") => read(path),
        _ => wav::read_pcm16(path),
    }
}

/// Convert a finished WAV to Ogg Opus at `out` (written to a temp name, then renamed, so a
/// crash never leaves a half file under the final name). Returns the new file's size in bytes.
///
/// Quiet recordings are levelled first (`resample::auto_gain`): at -45 dBFS the encoder spends
/// too few bits on the voice and a later re-transcription gets worse; levelled, it doesn't, and
/// playback is no longer whisper-quiet.
pub fn compress_wav(wav_path: &Path, out: &Path) -> io::Result<u64> {
    let samples: Vec<i16> = crate::resample::auto_gain(&wav::read_pcm16(wav_path)?)
        .into_iter()
        .map(|s| (s * 32768.0).round().clamp(-32768.0, 32767.0) as i16)
        .collect();
    let tmp = out.with_extension("ogg.part");
    encode(&samples, &tmp)?;
    // Check the file decodes to the right length before the WAV is given up.
    let decoded = read(&tmp)?;
    if decoded.len().abs_diff(samples.len()) > FRAME {
        let _ = std::fs::remove_file(&tmp);
        return Err(other(format!("Opus check failed: {} samples in, {} out", samples.len(), decoded.len())));
    }
    std::fs::rename(&tmp, out)?;
    Ok(std::fs::metadata(out)?.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(secs: f32) -> Vec<i16> {
        (0..(secs * RATE as f32) as usize)
            .map(|i| {
                let t = i as f32 / RATE as f32;
                ((t * 440.0 * std::f32::consts::TAU).sin() * 8000.0 * (1.0 + (t * 3.0).sin()) / 2.0) as i16
            })
            .collect()
    }

    fn write_wav(path: &Path, s: &[i16]) {
        let mut w = wav::WavWriter::create(path).unwrap();
        w.write_samples(s).unwrap();
        w.finalize().unwrap();
    }

    #[test]
    fn round_trip_keeps_length_and_shape() {
        let dir = tempfile::tempdir().unwrap();
        let src = tone(3.33);
        let p = dir.path().join("a.ogg");
        encode(&src, &p).unwrap();
        let back = read(&p).unwrap();
        assert_eq!(back.len(), src.len(), "exact length after trimming pre-skip and padding");
        // Energy is preserved roughly (lossy codec).
        let e = |v: &[f32]| v.iter().map(|x| x * x).sum::<f32>() / v.len() as f32;
        let e_src = e(&src.iter().map(|&s| s as f32 / 32768.0).collect::<Vec<_>>());
        let ratio = e(&back) / e_src;
        assert!((0.7..1.3).contains(&ratio), "energy ratio {ratio}");
    }

    #[test]
    fn compress_wav_is_about_ten_times_smaller() {
        let dir = tempfile::tempdir().unwrap();
        let w = dir.path().join("a.wav");
        write_wav(&w, &tone(10.0));
        let o = dir.path().join("a.ogg");
        let size = compress_wav(&w, &o).unwrap();
        let wav_size = std::fs::metadata(&w).unwrap().len();
        assert!(size * 6 < wav_size, "ogg {size} vs wav {wav_size}");
        assert!(!dir.path().join("a.ogg.part").exists());
        assert_eq!(read_any(&o).unwrap().len(), 160_000);
        assert_eq!(read_any(&w).unwrap().len(), 160_000);
    }

    #[test]
    fn empty_and_tiny_recordings_work() {
        let dir = tempfile::tempdir().unwrap();
        for n in [0usize, 1, 319, 320, 321] {
            let p = dir.path().join(format!("{n}.ogg"));
            encode(&vec![100i16; n], &p).unwrap();
            assert_eq!(read(&p).unwrap().len(), n, "{n} samples");
        }
    }

    #[test]
    fn rejects_non_opus_files() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x.ogg");
        std::fs::write(&p, b"not an ogg file at all").unwrap();
        assert!(read(&p).is_err());
    }
}
