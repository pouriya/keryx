//! Minimal mono PCM/WAV input and output.
//!
//! PCM quantization intentionally truncates after clamping, matching Cilla's reference writer.
//! Channel counts are bounded by the WAV format, so their float conversions are exact in practice.
#![allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]

use anyhow::{Context, Result, bail};
use std::io::{Cursor, Write};
use std::path::Path;

/// Decodes RIFF PCM WAV prompts, averaging channels if necessary.
pub fn decode_wav(bytes: &[u8]) -> Result<(Vec<f32>, u32)> {
    let mut reader = hound::WavReader::new(Cursor::new(bytes))?;
    let spec = reader.spec();
    if spec.channels == 0 || spec.sample_rate == 0 {
        bail!("invalid WAV header");
    }
    let channels = spec.channels as usize;
    let samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Int if spec.bits_per_sample <= 16 => {
            let scale = (1_i64 << (spec.bits_per_sample - 1)) as f32;
            reader
                .samples::<i16>()
                .map(|sample| sample.map(|value| f32::from(value) / scale))
                .collect::<std::result::Result<_, _>>()?
        }
        hound::SampleFormat::Int => {
            let scale = (1_i64 << (spec.bits_per_sample - 1)) as f32;
            reader
                .samples::<i32>()
                .map(|sample| sample.map(|value| value as f32 / scale))
                .collect::<std::result::Result<_, _>>()?
        }
        hound::SampleFormat::Float if spec.bits_per_sample == 32 => reader
            .samples::<f32>()
            .collect::<std::result::Result<_, _>>(
        )?,
        hound::SampleFormat::Float => bail!("only 32-bit float WAV is supported"),
    };
    if !samples.len().is_multiple_of(channels) {
        bail!("WAV ends in an incomplete interleaved frame");
    }
    let pcm = samples
        .chunks_exact(channels)
        .map(|frame| frame.iter().sum::<f32>() / channels as f32)
        .collect();
    Ok((pcm, spec.sample_rate))
}

/// Writes a complete 16-bit mono WAV file.
///
/// # Errors
/// Returns an error if the file cannot be created or written, or exceeds RIFF's size limit.
pub fn write_wav(path: &Path, pcm: &[f32], sample_rate: u32) -> Result<()> {
    let file = std::fs::File::create(path)
        .with_context(|| format!("cannot create output file {}", path.display()))?;
    let mut writer = std::io::BufWriter::new(file);
    write_wav_to(&mut writer, pcm, sample_rate)?;
    writer.flush()?;
    Ok(())
}

/// Writes a complete 16-bit mono WAV stream to any synchronous sink.
///
/// # Errors
/// Returns an error for an output-size overflow or an I/O failure.
pub fn write_wav_to<W: Write>(mut sink: W, pcm: &[f32], sample_rate: u32) -> Result<()> {
    let data_bytes = pcm
        .len()
        .checked_mul(2)
        .and_then(|size| u32::try_from(size).ok())
        .context("WAV output exceeds the RIFF size limit")?;
    sink.write_all(b"RIFF")?;
    sink.write_all(&(36_u32.saturating_add(data_bytes)).to_le_bytes())?;
    sink.write_all(b"WAVEfmt ")?;
    sink.write_all(&16_u32.to_le_bytes())?;
    sink.write_all(&1_u16.to_le_bytes())?;
    sink.write_all(&1_u16.to_le_bytes())?;
    sink.write_all(&sample_rate.to_le_bytes())?;
    sink.write_all(&sample_rate.saturating_mul(2).to_le_bytes())?;
    sink.write_all(&2_u16.to_le_bytes())?;
    sink.write_all(&16_u16.to_le_bytes())?;
    sink.write_all(b"data")?;
    sink.write_all(&data_bytes.to_le_bytes())?;
    write_pcm16(&mut sink, pcm)?;
    sink.flush()?;
    Ok(())
}

/// Writes little-endian signed 16-bit samples without a WAV header.
///
/// # Errors
/// Returns an error if the sink rejects or flushes the bytes unsuccessfully.
pub fn write_pcm16<W: Write>(mut sink: W, pcm: &[f32]) -> Result<()> {
    let mut bytes = Vec::with_capacity(pcm.len() * 2);
    for &sample in pcm {
        let value = if sample.is_nan() {
            0.0
        } else {
            sample.clamp(-1.0, 1.0)
        };
        bytes.extend_from_slice(&((value * 32_767.0) as i16).to_le_bytes());
    }
    sink.write_all(&bytes)?;
    sink.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_round_trip_and_pcm_format() {
        let pcm = [-1.0, -0.5, 0.0, 0.5, 1.0, f32::NAN];
        let mut wav = Vec::new();
        write_wav_to(&mut wav, &pcm, 24_000).unwrap();
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(wav[40..44].try_into().unwrap()), 12);
        let (decoded, rate) = decode_wav(&wav).unwrap();
        assert_eq!(rate, 24_000);
        assert_eq!(
            decoded,
            [
                -0.999_969_5,
                -0.499_969_48,
                0.0,
                0.499_969_48,
                0.999_969_5,
                0.0
            ]
        );
        let mut raw = Vec::new();
        write_pcm16(&mut raw, &pcm).unwrap();
        assert_eq!(raw.len(), 12);
        assert_eq!(&raw[..2], &(-32_767_i16).to_le_bytes());
    }
}
