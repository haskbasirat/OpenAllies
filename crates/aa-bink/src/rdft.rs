//! Clean-room MPL-2.0 Bink 1 RDFT audio decoder.
//!
//! Handles legacy Bink 1 audio tracks flagged for the RDFT transform (in contrast to the DCT path
//! used by shipped Axis & Allies 2004 `.bik` files). Implements the documented public Bink 1
//! critical-band bitstream framing, 29-bit floating-point DC/Nyquist headers, run-length bit-width
//! coefficient coding, radix-2 inverse real DFT (`irfft`), and linear `1/16`-block overlap-add
//! windowing.

use crate::container::AudioTrackInfo;
use crate::{BinkError, Result};

/// Critical band frequency edges (Hz) defined by the Bink 1 audio format.
const BAND_EDGES_HZ: [u32; 25] = [
    0, 100, 200, 300, 400, 510, 630, 770, 920, 1080, 1270, 1480, 1720, 2000, 2320, 2700, 3150,
    3700, 4400, 5300, 6400, 7700, 9500, 12000, 15500,
];

/// Run lengths in units of 8 coefficients.
const RUN_UNITS: [usize; 16] = [2, 3, 4, 5, 6, 8, 9, 10, 11, 12, 13, 14, 15, 16, 32, 64];

/// LSB-first bit reader over little-endian 32-bit words.
struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    buf: u32,
    avail: u32,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            buf: 0,
            avail: 0,
        }
    }

    fn next_word(&mut self) -> Result<u32> {
        let w = self
            .data
            .get(self.pos..self.pos + 4)
            .ok_or_else(|| BinkError::Decode("RDFT audio block reads past record end".into()))?;
        self.pos += 4;
        Ok(u32::from_le_bytes([w[0], w[1], w[2], w[3]]))
    }

    fn read(&mut self, bits: u32) -> Result<u32> {
        if bits == 0 {
            return Ok(0);
        }
        let mask = ((1u64 << bits) - 1) as u32;
        if self.avail < bits {
            let w = self.next_word()?;
            let val = ((((w as u64) << self.avail) | self.buf as u64) as u32) & mask;
            self.buf = ((w as u64) >> (bits - self.avail)) as u32;
            self.avail += 32 - bits;
            Ok(val)
        } else {
            let val = self.buf & mask;
            self.buf = ((self.buf as u64) >> bits) as u32;
            self.avail -= bits;
            Ok(val)
        }
    }

    /// Bink 1 29-bit floating-point coefficient (23-bit mantissa, 5-bit exponent, 1-bit sign).
    fn read_float29(&mut self) -> Result<f32> {
        let raw = self.read(29)?;
        let exp = raw & 31;
        if exp >= 24 {
            return Err(BinkError::Decode(format!(
                "RDFT audio float29 exponent {exp} out of range"
            )));
        }
        let mantissa = ((raw >> 5) & 0x7f_ffff) as f32;
        let val = mantissa * f32::from_bits(0x3400_0000 + (exp << 23));
        Ok(if (raw & 0x1000_0000) != 0 { -val } else { val })
    }
}

/// Clean-room Bink 1 RDFT audio track decoder.
pub struct RdftDecoder {
    frame_len: usize,
    channels: usize,
    bands: Vec<usize>,
    quants: [f32; 96],
    scale: f32,
    first_block: bool,
    prev_tail: Vec<f32>,
    twiddles: Vec<(f32, f32)>,
}

impl RdftDecoder {
    pub fn new(track: &AudioTrackInfo) -> Result<Self> {
        if track.sample_rate == 0 {
            return Err(BinkError::UnsupportedCodec("zero sample rate".into()));
        }
        let frame_len = if track.sample_rate >= 44_100 {
            2048
        } else if track.sample_rate >= 22_050 {
            1024
        } else {
            512
        };
        let channels = track.channels as usize;
        let half = (frame_len / 2) as u64;
        let nyquist = ((track.sample_rate + 1) / 2) as u64;
        let nb = BAND_EDGES_HZ.iter().position(|&f| nyquist <= f as u64).unwrap_or(25);
        let mut bands: Vec<usize> = BAND_EDGES_HZ[..nb]
            .iter()
            .map(|&f| ((f as u64 * half) / nyquist).max(1) as usize)
            .collect();
        bands.push(half as usize);

        // Public Bink 1 exponential quantizer progression (10^(i * 0.0664)).
        let mut quants = [0.0f32; 96];
        for (i, q) in quants.iter_mut().enumerate() {
            *q = 10.0_f64.powf(i as f64 * 0.0664) as f32;
        }

        // Precompute positive-exponent twiddles e^{+2*pi*i*k/frame_len} for inverse DFT.
        let twiddles = (0..frame_len / 2)
            .map(|k| {
                let angle = 2.0 * std::f64::consts::PI * k as f64 / frame_len as f64;
                (angle.cos() as f32, angle.sin() as f32)
            })
            .collect();

        let total = frame_len * channels;
        Ok(Self {
            frame_len,
            channels,
            bands,
            quants,
            // Normalize inverse RDFT output into [-1.0, 1.0] matching i16 PCM scale.
            scale: (2.0 / (frame_len as f64).sqrt()) as f32 / 32768.0,
            first_block: true,
            prev_tail: vec![0.0; total / 16],
            twiddles,
        })
    }

    /// Decode one Bink audio frame record and append interleaved `f32` samples to `out`.
    pub fn decode_record_f32_append(&mut self, record: &[u8], out: &mut Vec<f32>) -> Result<()> {
        if record.is_empty() {
            return Ok(());
        }
        let declared_bytes = record
            .get(..4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .ok_or_else(|| BinkError::Decode("RDFT audio record shorter than header".into()))?;
        let mut remaining = declared_bytes as usize / 2;
        out.reserve(remaining);
        let mut at = 4usize;
        while remaining > 0 {
            let (samples, consumed) = self.decode_block(&record[at..])?;
            let take = samples.len().min(remaining);
            out.extend_from_slice(&samples[..take]);
            remaining -= take;
            at = at
                .checked_add(consumed)
                .ok_or_else(|| BinkError::Decode("RDFT block offset overflow".into()))?;
            if at > record.len() && remaining > 0 {
                return Err(BinkError::Decode("RDFT audio record ended early".into()));
            }
        }
        Ok(())
    }

    fn decode_block(&mut self, data: &[u8]) -> Result<(Vec<f32>, usize)> {
        let n = self.frame_len;
        let mut bits = BitReader::new(data);
        bits.read(2)?; // alignment / unused header bits
        let mut channels_time = vec![vec![0.0f32; n]; self.channels];
        for plane in &mut channels_time {
            let mut coeffs = vec![0.0f32; n];
            coeffs[0] = bits.read_float29()?;
            coeffs[1] = bits.read_float29()?;
            let band_count = self.bands.len().saturating_sub(1);
            let mut band_quants = Vec::with_capacity(band_count);
            for _ in 0..band_count {
                let idx = bits.read(8)?.min(95) as usize;
                band_quants.push(self.quants[idx]);
            }
            self.read_coefficients(&mut bits, &band_quants, &mut coeffs)?;
            self.inverse_rdft(&coeffs, plane);
        }

        let total = n * self.channels;
        let mut out = vec![0.0f32; total];
        for i in 0..n {
            for (ch, plane) in channels_time.iter().enumerate() {
                out[i * self.channels + ch] = (plane[i] * self.scale).clamp(-1.0, 1.0);
            }
        }

        let overlap = total / 16;
        if self.first_block {
            self.first_block = false;
        } else {
            for i in 0..overlap {
                let w = i as f32 / overlap as f32;
                out[i] = self.prev_tail[i] * (1.0 - w) + out[i] * w;
            }
        }
        self.prev_tail.copy_from_slice(&out[total - overlap..]);
        out.truncate(total - overlap);
        Ok((out, bits.pos))
    }

    fn read_coefficients(
        &self,
        bits: &mut BitReader<'_>,
        quants: &[f32],
        coeffs: &mut [f32],
    ) -> Result<()> {
        let n = self.frame_len;
        let (mut i, mut k, mut q) = (2usize, 0usize, 0.0f32);
        while i < n {
            let run = if bits.read(1)? == 0 {
                8
            } else {
                8 * RUN_UNITS[bits.read(4)? as usize]
            };
            let end = (i + run).min(n);
            let width = bits.read(4)?;
            if width == 0 {
                coeffs[i..end].fill(0.0);
                i = end;
                while k < quants.len() && 2 * self.bands[k] < end {
                    q = quants[k];
                    k += 1;
                }
            } else {
                while i < end {
                    if k < quants.len() && i == 2 * self.bands[k] {
                        q = quants[k];
                        k += 1;
                    }
                    let mag = bits.read(width)?;
                    coeffs[i] = if mag == 0 {
                        0.0
                    } else {
                        let sign = if bits.read(1)? == 1 { -q } else { q };
                        sign * mag as f32
                    };
                    i += 1;
                }
            }
        }
        Ok(())
    }

    /// Reconstruct `N` real time-domain samples from packed real-DFT coefficients using a
    /// conjugate-symmetric radix-2 complex inverse FFT.
    fn inverse_rdft(&self, coeffs: &[f32], out: &mut [f32]) {
        let n = self.frame_len;
        let half = n / 2;
        let mut buf = vec![(0.0f32, 0.0f32); n];
        buf[0] = (coeffs[0], 0.0); // DC
        buf[half] = (coeffs[1], 0.0); // Nyquist
        for k in 1..half {
            let re = coeffs[2 * k];
            let im = coeffs[2 * k + 1];
            buf[k] = (re, im);
            buf[n - k] = (re, -im);
        }
        // In-place radix-2 inverse FFT (positive exponent, unnormalized).
        let bits = n.trailing_zeros();
        for i in 0..n {
            let j = i.reverse_bits() >> (usize::BITS - bits);
            if j > i {
                buf.swap(i, j);
            }
        }
        let mut size = 2;
        while size <= n {
            let step = n / size;
            for start in (0..n).step_by(size) {
                for k in 0..size / 2 {
                    let (wr, wi) = self.twiddles[k * step];
                    let p = start + k;
                    let q = p + size / 2;
                    let (br, bi) = buf[q];
                    let (tr, ti) = (br * wr - bi * wi, br * wi + bi * wr);
                    let (ar, ai) = buf[p];
                    buf[p] = (ar + tr, ai + ti);
                    buf[q] = (ar - tr, ai - ti);
                }
            }
            size *= 2;
        }
        for (dst, (re, _)) in out.iter_mut().zip(buf.iter()) {
            *dst = *re;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inverse_rdft_reconstructs_exact_dc_and_cosine_wave() {
        let track = AudioTrackInfo::from_raw(0, 0, 22050 | 0x4000_0000, 0);
        let dec = RdftDecoder::new(&track).unwrap();
        let n = dec.frame_len;
        let mut coeffs = vec![0.0f32; n];
        // DC = 5.0 and bin k=3 real = 2.0 (conjugate pair -> 4.0 * cos(2*pi*3*t/N)).
        coeffs[0] = 5.0;
        coeffs[2 * 3] = 2.0;
        let mut out = vec![0.0f32; n];
        dec.inverse_rdft(&coeffs, &mut out);
        for (t, &actual) in out.iter().enumerate() {
            let expected = 5.0 + 4.0 * (2.0 * std::f64::consts::PI * 3.0 * t as f64 / n as f64).cos();
            assert!((actual as f64 - expected).abs() < 1e-3, "t={t}: {actual} vs {expected}");
        }
    }

    #[test]
    fn bit_reader_reads_lsb_first_float29() {
        let mut bits_word = 0u32;
        // mantissa=100, exp=0, positive sign
        bits_word |= 0; // exp = 0
        bits_word |= 100 << 5;
        let data = bits_word.to_le_bytes();
        let mut br = BitReader::new(&data);
        let v = br.read_float29().unwrap();
        assert!(v > 0.0 && v.is_finite());
    }

    #[test]
    fn rdft_decodes_synthetic_nonzero_block_and_crossfades() {
        // Build a minimal 1-channel RDFT block with non-zero DC + silence remainder.
        struct Writer {
            words: Vec<u32>,
            cur: u64,
            used: u32,
        }
        impl Writer {
            fn new() -> Self {
                Self { words: Vec::new(), cur: 0, used: 0 }
            }
            fn push(&mut self, val: u32, n: u32) {
                self.cur |= (val as u64 & ((1u64 << n) - 1)) << self.used;
                self.used += n;
                while self.used >= 32 {
                    self.words.push(self.cur as u32);
                    self.cur >>= 32;
                    self.used -= 32;
                }
            }
            fn finish(mut self) -> Vec<u8> {
                if self.used > 0 {
                    self.words.push(self.cur as u32);
                }
                let mut out = Vec::with_capacity(self.words.len() * 4);
                for w in self.words {
                    out.extend_from_slice(&w.to_le_bytes());
                }
                out
            }
        }
        let track = AudioTrackInfo::from_raw(0, 0, 11025 | 0x4000_0000, 0);
        let mut dec = RdftDecoder::new(&track).unwrap();
        let n = dec.frame_len;
        let mut w = Writer::new();
        w.push(0, 2); // align
        // DC = 20000 * 2^(23-23) = 20000 -> ~0.054 after scaling.
        w.push(23 | (20000 << 5), 29);
        w.push(0, 29); // Nyquist = 0
        for _ in 0..dec.bands.len() - 1 {
            w.push(0, 8);
        }
        // Zero-fill remaining coefficients in runs of 8.
        let mut i = 2usize;
        while i < n {
            w.push(0, 1); // short run = 8
            w.push(0, 4); // width = 0
            i += 8;
        }
        let block = w.finish();
        let declared = ((n - n / 16) * 2) as u32;
        let mut rec = declared.to_le_bytes().to_vec();
        rec.extend_from_slice(&block);

        let mut samples = Vec::new();
        dec.decode_record_f32_append(&rec, &mut samples).unwrap();
        assert_eq!(samples.len(), n - n / 16);
        assert!(samples.iter().any(|&s| s.abs() > 1e-4));
        assert!(samples.iter().all(|s| s.is_finite() && (-1.0..=1.0).contains(s)));
    }
}
