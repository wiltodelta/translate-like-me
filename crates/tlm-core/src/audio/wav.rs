use std::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::Path;

use tlm_platform::PcmStreamFormat;

/// Writes standard interleaved 32-bit IEEE Float RIFF/WAVE files matching `AVAudioFile`.
pub struct Float32WavWriter {
    writer: BufWriter<File>,
    channels: u16,
    sample_rate: u32,
    data_bytes: u64,
    interleaved_scratch: Vec<u8>,
}

impl Float32WavWriter {
    pub fn create(path: &Path, format: PcmStreamFormat) -> Result<Self, String> {
        if !format.sample_rate.is_finite()
            || format.sample_rate <= 0.0
            || format.channels == 0
            || format.channels > 64
        {
            return Err("Invalid WAV stream format".into());
        }
        let channels = format.channels as u16;
        let sample_rate = format.sample_rate.round() as u32;
        if sample_rate == 0 {
            return Err("Invalid WAV sample rate".into());
        }
        let file = File::create(path).map_err(|e| e.to_string())?;
        let mut writer = BufWriter::with_capacity(64 * 1024, file);
        write_wav_header(&mut writer, channels, sample_rate, 0).map_err(|e| e.to_string())?;
        Ok(Self {
            writer,
            channels,
            sample_rate,
            data_bytes: 0,
            interleaved_scratch: Vec::with_capacity(8192 * 4),
        })
    }

    pub fn append_non_interleaved(&mut self, channel_slices: &[&[f32]], frames: usize) -> Result<(), String> {
        if channel_slices.len() != self.channels as usize {
            return Err("Channel count mismatch".into());
        }
        if frames == 0 {
            return Ok(());
        }
        let byte_count = frames
            .checked_mul(self.channels as usize)
            .and_then(|s| s.checked_mul(4))
            .ok_or_else(|| "WAV frame count overflow".to_string())?;
        self.interleaved_scratch.clear();
        self.interleaved_scratch.reserve(byte_count);
        for frame in 0..frames {
            for ch_slice in channel_slices {
                let sample = ch_slice[frame];
                self.interleaved_scratch.extend_from_slice(&sample.to_le_bytes());
            }
        }
        self.writer
            .write_all(&self.interleaved_scratch)
            .map_err(|e| e.to_string())?;
        self.data_bytes = self.data_bytes.saturating_add(byte_count as u64);
        Ok(())
    }

    pub fn finalize(mut self) -> Result<(), String> {
        self.writer.flush().map_err(|e| e.to_string())?;
        let data_u32 = self.data_bytes.min(u32::MAX as u64 - 36) as u32;
        self.writer.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
        write_wav_header(&mut self.writer, self.channels, self.sample_rate, data_u32)
            .map_err(|e| e.to_string())?;
        self.writer.flush().map_err(|e| e.to_string())?;
        Ok(())
    }
}

fn write_wav_header(
    out: &mut impl Write,
    channels: u16,
    sample_rate: u32,
    data_bytes: u32,
) -> std::io::Result<()> {
    let block_align: u16 = channels * 4;
    let byte_rate: u32 = sample_rate * (block_align as u32);
    let riff_size: u32 = 36u32.saturating_add(data_bytes);

    out.write_all(b"RIFF")?;
    out.write_all(&riff_size.to_le_bytes())?;
    out.write_all(b"WAVE")?;
    out.write_all(b"fmt ")?;
    out.write_all(&16u32.to_le_bytes())?; // PCM/Float chunk size
    out.write_all(&3u16.to_le_bytes())?; // WAVE_FORMAT_IEEE_FLOAT = 3
    out.write_all(&channels.to_le_bytes())?;
    out.write_all(&sample_rate.to_le_bytes())?;
    out.write_all(&byte_rate.to_le_bytes())?;
    out.write_all(&block_align.to_le_bytes())?;
    out.write_all(&32u16.to_le_bytes())?; // bits per sample
    out.write_all(b"data")?;
    out.write_all(&data_bytes.to_le_bytes())?;
    Ok(())
}
