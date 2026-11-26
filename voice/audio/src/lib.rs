//! Ogg Opus voice notes, with conversion at the speech engines' native sample rates.

use anyhow::{Context, Result, ensure};
use ogg::{PacketReader, PacketWriteEndInfo, PacketWriter};
use opus::{Application, Bitrate, Channels, Decoder, Encoder};
use std::hash::{BuildHasher, RandomState};
use std::io::{Read, Seek, Write};
use std::time::SystemTime;

pub const STT_RATE: u32 = 16_000;
pub const TTS_RATE: u32 = 24_000;

const OPUS_CLOCK: u64 = 48_000;
const STT_GRANULE: u64 = OPUS_CLOCK / STT_RATE as u64;
const TTS_GRANULE: u64 = OPUS_CLOCK / TTS_RATE as u64;
const FRAME: usize = TTS_RATE as usize / 50;
const MAX_PACKET_SAMPLES: usize = STT_RATE as usize * 120 / 1_000;
pub const WAVEFORM_LEN: usize = 64;

/// Decodes a single mono or stereo Ogg Opus recording to 16 kHz mono.
pub fn decode(reader: impl Read + Seek) -> Result<Vec<f32>> {
    let mut reader = PacketReader::new(reader);
    let head = reader.read_packet_expected()?;
    let header = &head.data;
    ensure!(
        head.first_in_stream()
            && head.last_in_page()
            && header.len() >= 19
            && header.starts_with(b"OpusHead")
            && (1..=15).contains(&header[8])
            && (1..=2).contains(&header[9])
            && header[18] == 0,
        "expected a mono or stereo Ogg Opus identification header"
    );
    let serial = head.stream_serial();
    let pre_skip = u64::from(u16::from_le_bytes([header[10], header[11]]));
    let gain = i16::from_le_bytes([header[16], header[17]]);
    let tags = reader.read_packet_expected()?;
    ensure!(
        tags.stream_serial() == serial && tags.data.starts_with(b"OpusTags"),
        "missing Ogg Opus comment header"
    );
    let mut decoder = Decoder::new(STT_RATE, Channels::Mono)?;
    decoder.set_gain(i32::from(gain))?;

    let mut pcm = Vec::new();
    let mut decoded = [0.0; MAX_PACKET_SAMPLES];
    let mut start = None;
    let mut previous_page = 0;
    let mut end = None;
    while let Some(packet) = reader.read_packet()? {
        ensure!(
            end.is_none() && packet.stream_serial() == serial && !packet.data.is_empty(),
            "expected one complete Ogg Opus stream"
        );
        let count = decoder.decode_float(&packet.data, &mut decoded, false)?;
        pcm.extend_from_slice(&decoded[..count]);
        if packet.last_in_page() {
            let position = packet.absgp_page();
            let nominal = pcm.len() as u64 * STT_GRANULE;
            let offset = *start.get_or_insert_with(|| position.saturating_sub(nominal));
            let relative = position
                .checked_sub(offset)
                .context("invalid Ogg Opus granule position")?;
            if packet.last_in_stream() {
                ensure!(
                    (previous_page.max(pre_skip)..=nominal).contains(&relative),
                    "invalid Ogg Opus end position"
                );
                end = Some(relative);
            } else {
                ensure!(relative == nominal, "invalid Ogg Opus page position");
                previous_page = relative;
            }
        }
    }
    let end = end.context("missing Ogg Opus end of stream")?;
    pcm.truncate(usize::try_from(end.div_ceil(STT_GRANULE))?);
    pcm.drain(..usize::try_from(pre_skip.div_ceil(STT_GRANULE))?);
    ensure!(!pcm.is_empty(), "Ogg Opus audio is empty");
    Ok(pcm)
}

/// Encodes 24 kHz mono PCM as an Ogg Opus voice note.
pub fn encode(writer: impl Write, pcm: &[f32]) -> Result<()> {
    ensure!(!pcm.is_empty(), "cannot encode empty audio");
    let mut encoder = Encoder::new(TTS_RATE, Channels::Mono, Application::Voip)?;
    encoder.set_bitrate(Bitrate::Bits(24_000))?;
    let lookahead = usize::try_from(encoder.get_lookahead()?)?;
    let pre_skip = u16::try_from(lookahead as u64 * TTS_GRANULE)?;

    let mut writer = PacketWriter::new(writer);
    let serial = RandomState::new().hash_one(SystemTime::now()) as u32;
    let mut head = b"OpusHead\x01\x01".to_vec();
    head.extend_from_slice(&pre_skip.to_le_bytes());
    head.extend_from_slice(&TTS_RATE.to_le_bytes());
    head.extend_from_slice(&[0; 3]); // Output gain and channel mapping family.
    writer.write_packet(head, serial, PacketWriteEndInfo::EndPage, 0)?;

    let vendor = b"Keryx";
    let mut tags = b"OpusTags".to_vec();
    tags.extend_from_slice(&(vendor.len() as u32).to_le_bytes());
    tags.extend_from_slice(vendor);
    tags.extend_from_slice(&[0; 4]); // No user comments.
    writer.write_packet(tags, serial, PacketWriteEndInfo::EndPage, 0)?;

    // Feed enough trailing zeros to recover the encoder delay, and mark the exact end on EOS.
    let total = pcm.len() + lookahead;
    let mut frame = [0.0; FRAME];
    for start in (0..total).step_by(FRAME) {
        let stop = start + FRAME;
        let samples = if let Some(samples) = pcm.get(start..stop) {
            samples
        } else {
            let tail = pcm.get(start..).unwrap_or(&[]);
            frame.fill(0.0);
            frame[..tail.len()].copy_from_slice(tail);
            &frame
        };
        let packet = encoder.encode_vec_float(samples, 1_275)?;
        let end = if stop >= total {
            PacketWriteEndInfo::EndStream
        } else {
            PacketWriteEndInfo::NormalPacket
        };
        writer.write_packet(packet, serial, end, stop.min(total) as u64 * TTS_GRANULE)?;
    }
    writer.inner_mut().flush()?;
    Ok(())
}

/// Duration and 64 peak amplitudes for the generated voice note's preview.
pub fn preview(pcm: &[f32]) -> (u64, [u8; WAVEFORM_LEN]) {
    let duration_ms = (pcm.len() as u64 * 1_000 + u64::from(TTS_RATE / 2)) / u64::from(TTS_RATE);
    let waveform = std::array::from_fn(|index| {
        let start = index * pcm.len() / WAVEFORM_LEN;
        let end = ((index + 1) * pcm.len()).div_ceil(WAVEFORM_LEN);
        let peak = pcm[start..end]
            .iter()
            .map(|sample| sample.abs())
            .fold(0.0, f32::max);
        (peak.min(1.0) * 255.0) as u8
    });
    (duration_ms, waveform)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn opus_round_trip_trims_lookahead_and_final_frame_across_pages() {
        // Cover both a first page marked EOS and a recording longer than one page.
        for count in [1_503, 144_003] {
            let pcm: Vec<_> = (0..count)
                .map(|index| (index as f32 * 0.1).sin() * 0.5)
                .collect();
            let mut ogg = Vec::new();
            encode(&mut ogg, &pcm).unwrap();
            let decoded = decode(Cursor::new(&ogg)).unwrap();
            assert_eq!(decoded.len(), count * 2 / 3);
            assert!(decoded.iter().any(|sample| sample.abs() > 0.1));

            ogg.truncate(ogg.len() - 2);
            assert!(decode(Cursor::new(&ogg)).is_err());
        }
    }
}
