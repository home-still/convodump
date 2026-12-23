//! The decoded audio: a 16 kHz mono 16-bit WAV that is read a stretch at a time, never whole, so an
//! hours-long recording costs no memory.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

use crate::error::{ConvodumpError, Result};

pub const SAMPLE_RATE_HZ: u32 = 16_000;
const BYTES_PER_SAMPLE: u64 = 2;
const RIFF_HEAD_BYTES: usize = 12;
const WAV_HEADER_BYTES: u32 = 44;

pub struct Pcm {
    file: File,
    data_at: u64,
    samples: u64,
}

fn bad(why: &str) -> ConvodumpError {
    ConvodumpError::Decode {
        stderr_tail: format!("the decoded audio is not a 16 kHz mono 16-bit WAV: {why}"),
    }
}

impl Pcm {
    pub fn open(path: &Path) -> Result<Self> {
        let mut file = File::open(path)?;
        let length = file.metadata()?.len();
        let mut head = [0u8; RIFF_HEAD_BYTES];
        file.read_exact(&mut head)
            .map_err(|_| bad("shorter than a header"))?;
        if &head[..4] != b"RIFF" || &head[8..] != b"WAVE" {
            return Err(bad("no RIFF/WAVE header"));
        }
        loop {
            let mut chunk = [0u8; 8];
            file.read_exact(&mut chunk)
                .map_err(|_| bad("no data chunk"))?;
            let size = u64::from(u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]));
            let at = file.stream_position()?;
            if &chunk[..4] == b"data" {
                return Ok(Self {
                    file,
                    data_at: at,
                    samples: size.min(length - at) / BYTES_PER_SAMPLE,
                });
            }
            // Chunks are padded to an even length.
            file.seek(SeekFrom::Start(at + size + (size & 1)))?;
        }
    }

    pub fn seconds(&self) -> f64 {
        self.samples as f64 / f64::from(SAMPLE_RATE_HZ)
    }

    /// The samples from `from_s` to `to_s`, cut to what the recording holds.
    pub fn stretch(&mut self, from_s: f64, to_s: f64) -> Result<Vec<i16>> {
        let at = |seconds: f64| {
            ((seconds.max(0.0) * f64::from(SAMPLE_RATE_HZ)).round() as u64).min(self.samples)
        };
        let (first, last) = (at(from_s), at(to_s));
        if last <= first {
            return Ok(Vec::new());
        }
        let mut raw = vec![0u8; ((last - first) * BYTES_PER_SAMPLE) as usize];
        self.file
            .seek(SeekFrom::Start(self.data_at + first * BYTES_PER_SAMPLE))?;
        self.file.read_exact(&mut raw)?;
        Ok(raw
            .chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]))
            .collect())
    }
}

/// The samples as the bytes of a WAV file.
pub fn wav_bytes(samples: &[i16]) -> Vec<u8> {
    let data = (samples.len() as u64 * BYTES_PER_SAMPLE) as u32;
    let mut out = Vec::with_capacity(WAV_HEADER_BYTES as usize + data as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(data + WAV_HEADER_BYTES - 8).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&SAMPLE_RATE_HZ.to_le_bytes());
    out.extend_from_slice(&(SAMPLE_RATE_HZ * BYTES_PER_SAMPLE as u32).to_le_bytes());
    out.extend_from_slice(&(BYTES_PER_SAMPLE as u16).to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    for s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

pub fn write_wav(path: &Path, samples: &[i16]) -> Result<()> {
    File::create(path)?.write_all(&wav_bytes(samples))?;
    Ok(())
}
