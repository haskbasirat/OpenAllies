//! Unified Bink 1 audio decoder supporting both DCT (via `mercs2_bink`) and clean-room RDFT
//! tracks, outputting normalized interleaved `f32` PCM samples.

use crate::container::{AudioCodec, AudioTrackInfo};
use crate::rdft::RdftDecoder;
use crate::{BinkError, Result};

enum Inner {
    Dct(mercs2_bink::AudioDecoder),
    Rdft(RdftDecoder),
}

/// Stateful per-track Bink 1 audio decoder.
pub struct BinkAudioDecoder {
    inner: Inner,
    sample_rate: u32,
    channels: u32,
}

impl BinkAudioDecoder {
    pub fn new(track: &AudioTrackInfo) -> Result<Self> {
        let inner = match track.codec {
            AudioCodec::Dct => {
                if !track.is_16bit {
                    return Err(BinkError::UnsupportedCodec(format!(
                        "track {}: 8-bit DCT audio is unsupported",
                        track.id
                    )));
                }
                let mt = mercs2_bink::AudioTrack {
                    max_buffer: track.max_buffer,
                    flags: track.flags,
                    id: track.id,
                };
                Inner::Dct(mercs2_bink::AudioDecoder::new(&mt).map_err(BinkError::Decode)?)
            }
            AudioCodec::Rdft => Inner::Rdft(RdftDecoder::new(track)?),
        };
        Ok(Self {
            inner,
            sample_rate: track.sample_rate,
            channels: track.channels,
        })
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn channels(&self) -> u32 {
        self.channels
    }

    /// Decode one frame's audio record and append interleaved `f32` samples in `[-1.0, 1.0]`.
    pub fn decode_record_f32_append(&mut self, record: &[u8], out: &mut Vec<f32>) -> Result<()> {
        if record.is_empty() {
            return Ok(());
        }
        match &mut self.inner {
            Inner::Dct(dec) => {
                let pcm_i16 = dec.decode_record(record).map_err(BinkError::Decode)?;
                out.reserve(pcm_i16.len());
                for s in pcm_i16 {
                    out.push(s as f32 * (1.0 / 32768.0));
                }
                Ok(())
            }
            Inner::Rdft(dec) => dec.decode_record_f32_append(record, out),
        }
    }

    /// Decode one frame's audio record into interleaved `i16` samples.
    pub fn decode_record_i16_append(&mut self, record: &[u8], out: &mut Vec<i16>) -> Result<()> {
        if record.is_empty() {
            return Ok(());
        }
        match &mut self.inner {
            Inner::Dct(dec) => {
                let pcm_i16 = dec.decode_record(record).map_err(BinkError::Decode)?;
                out.extend_from_slice(&pcm_i16);
                Ok(())
            }
            Inner::Rdft(dec) => {
                let mut f32_buf = Vec::new();
                dec.decode_record_f32_append(record, &mut f32_buf)?;
                out.reserve(f32_buf.len());
                for s in f32_buf {
                    out.push((s.clamp(-1.0, 1.0) * 32767.0) as i16);
                }
                Ok(())
            }
        }
    }
}
