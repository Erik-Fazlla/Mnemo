//! Crash-safe WAV handling for 16-bit PCM mono recordings.
//!
//! The recorder writes a 44-byte header with placeholder sizes, then appends PCM chunks.
//! If the process dies before `finalize`, `repair` rewrites the sizes from the file length,
//! so the audio up to the last flushed chunk is always playable.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

pub const SAMPLE_RATE: u32 = 16_000;
pub const CHANNELS: u16 = 1;
pub const BITS: u16 = 16;
pub const HEADER_LEN: u64 = 44;

fn header(data_len: u32) -> [u8; 44] {
    let byte_rate = SAMPLE_RATE * CHANNELS as u32 * BITS as u32 / 8;
    let block_align = CHANNELS * BITS / 8;
    let mut h = [0u8; 44];
    h[0..4].copy_from_slice(b"RIFF");
    h[4..8].copy_from_slice(&(36u32.wrapping_add(data_len)).to_le_bytes());
    h[8..12].copy_from_slice(b"WAVE");
    h[12..16].copy_from_slice(b"fmt ");
    h[16..20].copy_from_slice(&16u32.to_le_bytes());
    h[20..22].copy_from_slice(&1u16.to_le_bytes()); // PCM
    h[22..24].copy_from_slice(&CHANNELS.to_le_bytes());
    h[24..28].copy_from_slice(&SAMPLE_RATE.to_le_bytes());
    h[28..32].copy_from_slice(&byte_rate.to_le_bytes());
    h[32..34].copy_from_slice(&block_align.to_le_bytes());
    h[34..36].copy_from_slice(&BITS.to_le_bytes());
    h[36..40].copy_from_slice(b"data");
    h[40..44].copy_from_slice(&data_len.to_le_bytes());
    h
}

/// Streaming writer. Call `write_samples` per captured chunk and `flush` often.
pub struct WavWriter {
    file: File,
    data_len: u64,
}

impl WavWriter {
    pub fn create(path: &Path) -> io::Result<Self> {
        let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
        file.write_all(&header(0))?;
        file.sync_all()?;
        Ok(Self { file, data_len: 0 })
    }

    pub fn write_samples(&mut self, samples: &[i16]) -> io::Result<()> {
        let mut buf = Vec::with_capacity(samples.len() * 2);
        for s in samples {
            buf.extend_from_slice(&s.to_le_bytes());
        }
        self.file.write_all(&buf)?;
        self.data_len += buf.len() as u64;
        Ok(())
    }

    /// Push buffered bytes to the OS so a process crash loses nothing already written.
    pub fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }

    /// Write true sizes and fsync. Returns duration in milliseconds.
    pub fn finalize(mut self) -> io::Result<u64> {
        let len = u32::try_from(self.data_len).map_err(|_| io::Error::other("recording exceeds 4 GB"))?;
        self.file.seek(SeekFrom::Start(0))?;
        self.file.write_all(&header(len))?;
        self.file.sync_all()?;
        Ok(duration_ms(self.data_len))
    }
}

pub fn duration_ms(data_len: u64) -> u64 {
    let bytes_per_sec = (SAMPLE_RATE as u64) * (CHANNELS as u64) * (BITS as u64 / 8);
    data_len * 1000 / bytes_per_sec
}

/// Fix the header of a file left behind by a crash. Drops a trailing half sample if present.
/// Returns duration in milliseconds.
pub fn repair(path: &Path) -> io::Result<u64> {
    let mut file = OpenOptions::new().read(true).write(true).open(path)?;
    let mut magic = [0u8; 12];
    let len = file.metadata()?.len();
    if len < HEADER_LEN {
        // Crashed before the header was complete: rewrite an empty, valid file.
        file.set_len(0)?;
        file.write_all(&header(0))?;
        file.sync_all()?;
        return Ok(0);
    }
    file.read_exact(&mut magic)?;
    if &magic[0..4] != b"RIFF" || &magic[8..12] != b"WAVE" {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "not a Mnemo WAV file"));
    }
    let block = (CHANNELS * BITS / 8) as u64;
    let mut data_len = len - HEADER_LEN;
    data_len -= data_len % block;
    file.set_len(HEADER_LEN + data_len)?;
    let data_len32 = u32::try_from(data_len).map_err(|_| io::Error::other("recording exceeds 4 GB"))?;
    file.seek(SeekFrom::Start(0))?;
    file.write_all(&header(data_len32))?;
    file.sync_all()?;
    Ok(duration_ms(data_len))
}

/// Read a Mnemo WAV (16 kHz mono PCM16) as f32 samples in -1.0..1.0 for the transcriber.
pub fn read_pcm16(path: &Path) -> io::Result<Vec<f32>> {
    let bytes = std::fs::read(path)?;
    if bytes.len() < HEADER_LEN as usize || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "not a Mnemo WAV file"));
    }
    let rate = u32::from_le_bytes(bytes[24..28].try_into().unwrap());
    let channels = u16::from_le_bytes(bytes[22..24].try_into().unwrap());
    let bits = u16::from_le_bytes(bytes[34..36].try_into().unwrap());
    if rate != SAMPLE_RATE || channels != CHANNELS || bits != BITS {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "unexpected WAV format"));
    }
    Ok(bytes[HEADER_LEN as usize..]
        .chunks_exact(2)
        .map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_back_matches_written_samples() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("r.wav");
        let mut w = WavWriter::create(&p).unwrap();
        w.write_samples(&[0, 16384, -32768, 32767]).unwrap();
        w.finalize().unwrap();
        let s = read_pcm16(&p).unwrap();
        assert_eq!(s.len(), 4);
        assert_eq!(s[0], 0.0);
        assert!((s[1] - 0.5).abs() < 1e-6);
        assert_eq!(s[2], -1.0);
    }

    fn read_u32(bytes: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
    }

    #[test]
    fn finalize_writes_correct_sizes_and_duration() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.wav");
        let mut w = WavWriter::create(&p).unwrap();
        w.write_samples(&vec![0i16; 16_000]).unwrap(); // 1 s
        w.write_samples(&vec![1i16; 8_000]).unwrap(); // 0.5 s
        assert_eq!(w.finalize().unwrap(), 1500);
        let b = std::fs::read(&p).unwrap();
        assert_eq!(b.len(), 44 + 48_000);
        assert_eq!(read_u32(&b, 4), 36 + 48_000);
        assert_eq!(read_u32(&b, 40), 48_000);
        assert_eq!(read_u32(&b, 24), 16_000);
    }

    #[test]
    fn repair_recovers_unfinalized_recording() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("crash.wav");
        let mut w = WavWriter::create(&p).unwrap();
        w.write_samples(&vec![7i16; 32_000]).unwrap(); // 2 s
        w.flush().unwrap();
        drop(w); // simulated crash: never finalized
        let before = std::fs::read(&p).unwrap();
        assert_eq!(read_u32(&before, 40), 0);
        assert_eq!(repair(&p).unwrap(), 2000);
        let b = std::fs::read(&p).unwrap();
        assert_eq!(read_u32(&b, 40), 64_000);
        assert_eq!(read_u32(&b, 4), 36 + 64_000);
    }

    #[test]
    fn repair_drops_half_written_sample() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("odd.wav");
        let mut bytes = header(0).to_vec();
        bytes.extend_from_slice(&[1, 2, 3]); // 1.5 samples
        std::fs::write(&p, &bytes).unwrap();
        repair(&p).unwrap();
        let b = std::fs::read(&p).unwrap();
        assert_eq!(b.len(), 46);
        assert_eq!(read_u32(&b, 40), 2);
    }

    #[test]
    fn repair_handles_truncated_header() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("tiny.wav");
        std::fs::write(&p, b"RIFF").unwrap();
        assert_eq!(repair(&p).unwrap(), 0);
        assert_eq!(std::fs::read(&p).unwrap().len(), 44);
    }

    #[test]
    fn repair_rejects_foreign_files() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x.wav");
        std::fs::write(&p, vec![0u8; 100]).unwrap();
        assert!(repair(&p).is_err());
    }

    #[test]
    fn create_refuses_to_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.wav");
        std::fs::write(&p, b"keep").unwrap();
        assert!(WavWriter::create(&p).is_err());
        assert_eq!(std::fs::read(&p).unwrap(), b"keep");
    }
}
