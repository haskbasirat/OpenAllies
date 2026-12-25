//! Streaming Bink 1 (`BIKf` / `BIKg` / `BIKh` / `BIKi`) container parser.
//!
//! Reads only the header, audio track tables, and frame offset table up front. Individual frame
//! payloads are fetched via seek + read into a caller-supplied reusable buffer so huge campaign
//! cutscenes never need to live entirely in memory.

use crate::{BinkError, Result};
use std::io::{Read, Seek, SeekFrom};

/// Hard sanity limit against corrupted headers (not an artificial media cap).
const MAX_DIMENSION: u32 = 4096;
const MAX_FRAMES: u32 = 1_000_000;
const MAX_TRACKS: usize = 256;

/// Bink 1 container revision identified by the 4-byte magic prefix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinkVersion {
    Bikf,
    Bikg,
    Bikh,
    Biki,
}

impl BinkVersion {
    pub fn from_magic(magic: [u8; 4]) -> Option<Self> {
        match &magic {
            b"BIKf" => Some(Self::Bikf),
            b"BIKg" => Some(Self::Bikg),
            b"BIKh" => Some(Self::Bikh),
            b"BIKi" => Some(Self::Biki),
            _ => None,
        }
    }

    pub fn magic(self) -> [u8; 4] {
        match self {
            Self::Bikf => *b"BIKf",
            Self::Bikg => *b"BIKg",
            Self::Bikh => *b"BIKh",
            Self::Biki => *b"BIKi",
        }
    }
}

/// Audio compression codec selected by a track's flags word.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioCodec {
    /// Bink 1 DCT audio (`flags & 0x1000_0000 != 0` and bit 31 clear).
    Dct,
    /// Bink 1 RDFT audio (bit 31 clear and bit 28 clear, or legacy RDFT flag bit 31 set).
    Rdft,
}

/// Metadata for a single audio track inside a Bink 1 file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioTrackInfo {
    pub index: usize,
    /// Track ID passed to `BinkSetSoundTrack`.
    pub id: u32,
    /// Largest decoded audio record buffer size in bytes.
    pub max_buffer: u32,
    /// Raw Bink audio flags word.
    pub flags: u32,
    /// Sample rate in Hz (low 16 bits of `flags`).
    pub sample_rate: u32,
    /// Channel count (1 = mono, 2 = stereo).
    pub channels: u32,
    /// True when the track is 16-bit PCM (`flags & 0x4000_0000 != 0`).
    pub is_16bit: bool,
    pub codec: AudioCodec,
}

impl AudioTrackInfo {
    pub fn from_raw(index: usize, max_buffer: u32, flags: u32, id: u32) -> Self {
        let sample_rate = flags & 0xffff;
        let channels = ((flags >> 29) & 1) + 1;
        let is_16bit = (flags & 0x4000_0000) != 0;
        let codec = if (flags & 0x1000_0000) != 0 && (flags & 0x8000_0000) == 0 {
            AudioCodec::Dct
        } else {
            AudioCodec::Rdft
        };
        Self {
            index,
            id,
            max_buffer,
            flags,
            sample_rate,
            channels,
            is_16bit,
            codec,
        }
    }
}

/// Parsed Bink 1 file header and track metadata.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BinkHeader {
    pub version: BinkVersion,
    pub file_size: u32,
    pub frame_count: u32,
    pub largest_frame_size: u32,
    pub index_count: u32,
    pub width: u32,
    pub height: u32,
    pub fps_num: u32,
    pub fps_den: u32,
    pub video_flags: u32,
    pub tracks: Vec<AudioTrackInfo>,
}

impl BinkHeader {
    pub fn fps(&self) -> f32 {
        if self.fps_den == 0 {
            0.0
        } else {
            self.fps_num as f32 / self.fps_den as f32
        }
    }
}

fn read_u32_le(slice: &[u8], at: usize) -> Result<u32> {
    let b = slice
        .get(at..at + 4)
        .ok_or_else(|| BinkError::InvalidHeader(format!("truncated header at offset {at:#x}")))?;
    Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// Parse just the 44-byte Bink 1 base header without validating offsets or reading tracks.
pub fn parse_base_header(hdr: &[u8]) -> Result<(BinkHeader, usize)> {
    if hdr.len() < 44 {
        return Err(BinkError::InvalidHeader("header shorter than 44 bytes".into()));
    }
    let magic: [u8; 4] = hdr[..4].try_into().unwrap();
    let version = BinkVersion::from_magic(magic)
        .ok_or_else(|| BinkError::InvalidHeader(format!("unsupported magic {:02x?}", magic)))?;
    let file_size = read_u32_le(hdr, 0x04)?;
    let frame_count = read_u32_le(hdr, 0x08)?;
    let largest_frame_size = read_u32_le(hdr, 0x0c)?;
    let index_count = read_u32_le(hdr, 0x10)?;
    let width = read_u32_le(hdr, 0x14)?;
    let height = read_u32_le(hdr, 0x18)?;
    let fps_num = read_u32_le(hdr, 0x1c)?;
    let fps_den = read_u32_le(hdr, 0x20)?;
    let video_flags = read_u32_le(hdr, 0x24)?;
    let track_count = read_u32_le(hdr, 0x28)? as usize;

    if frame_count == 0 || frame_count > MAX_FRAMES {
        return Err(BinkError::InvalidHeader(format!("invalid frame_count {frame_count}")));
    }
    if index_count < frame_count || index_count > MAX_FRAMES {
        return Err(BinkError::InvalidHeader(format!(
            "invalid index_count {index_count} for frame_count {frame_count}"
        )));
    }
    if width == 0 || height == 0 || width > MAX_DIMENSION || height > MAX_DIMENSION {
        return Err(BinkError::InvalidHeader(format!("invalid dimensions {width}x{height}")));
    }
    if fps_num == 0 || fps_den == 0 {
        return Err(BinkError::InvalidHeader(format!("invalid fps {fps_num}/{fps_den}")));
    }
    let fps = fps_num as f64 / fps_den as f64;
    if !fps.is_finite() || !(0.5..=240.0).contains(&fps) {
        return Err(BinkError::InvalidHeader(format!("out-of-range fps {fps}")));
    }
    if track_count > MAX_TRACKS {
        return Err(BinkError::InvalidHeader(format!("too many audio tracks: {track_count}")));
    }

    Ok((
        BinkHeader {
            version,
            file_size,
            frame_count,
            largest_frame_size,
            index_count,
            width,
            height,
            fps_num,
            fps_den,
            video_flags,
            tracks: Vec::new(),
        },
        track_count,
    ))
}

/// Streaming frame reader over any `Read + Seek` Bink 1 source.
pub struct BinkReader<R: Read + Seek> {
    reader: R,
    header: BinkHeader,
    /// `index_count + 1` byte offsets (bit 0 cleared).
    offsets: Vec<u64>,
    /// Keyframe flag extracted from bit 0 of each frame offset.
    keyframes: Vec<bool>,
}

impl<R: Read + Seek> BinkReader<R> {
    /// Parse header, track table, and frame offset table without buffering frame payloads.
    pub fn from_reader(mut reader: R) -> Result<Self> {
        let total_len = reader.seek(SeekFrom::End(0))?;
        reader.seek(SeekFrom::Start(0))?;

        let mut hdr_bytes = [0u8; 44];
        reader.read_exact(&mut hdr_bytes)?;
        let (mut header, track_count) = parse_base_header(&hdr_bytes)?;

        if track_count > 0 {
            let mut raw = vec![0u8; 12 * track_count];
            reader.read_exact(&mut raw)?;
            header.tracks.reserve(track_count);
            for t in 0..track_count {
                let max_buffer = read_u32_le(&raw, 4 * t)?;
                let flags = read_u32_le(&raw, 4 * (track_count + t))?;
                let id = read_u32_le(&raw, 4 * (2 * track_count + t))?;
                header.tracks.push(AudioTrackInfo::from_raw(t, max_buffer, flags, id));
            }
        }

        let offset_entries = header.index_count as usize + 1;
        let mut raw_offsets = vec![0u8; offset_entries * 4];
        reader.read_exact(&mut raw_offsets)?;
        let mut offsets = Vec::with_capacity(offset_entries);
        let mut keyframes = Vec::with_capacity(offset_entries);
        for i in 0..offset_entries {
            let v = read_u32_le(&raw_offsets, i * 4)?;
            keyframes.push((v & 1) != 0);
            let off = (v & !1) as u64;
            if off > total_len {
                return Err(BinkError::InvalidHeader(format!(
                    "frame offset {i} ({off}) exceeds file length ({total_len})"
                )));
            }
            if let Some(&prev) = offsets.last()
                && off < prev
            {
                return Err(BinkError::InvalidHeader(format!(
                    "non-monotonic frame offset {i}: {off} < {prev}"
                )));
            }
            offsets.push(off);
        }

        Ok(Self {
            reader,
            header,
            offsets,
            keyframes,
        })
    }

    pub fn header(&self) -> &BinkHeader {
        &self.header
    }

    pub fn is_keyframe(&self, index: u32) -> bool {
        self.keyframes.get(index as usize).copied().unwrap_or(false)
    }

    /// Read frame `index`'s raw compressed bytes (audio records + video packet) into `buf`.
    pub fn read_frame(&mut self, index: u32, buf: &mut Vec<u8>) -> Result<()> {
        let i = index as usize;
        let (Some(&start), Some(&end)) = (self.offsets.get(i), self.offsets.get(i + 1)) else {
            return Err(BinkError::InvalidFrame(format!(
                "frame {index} out of range (frame_count={})",
                self.header.frame_count
            )));
        };
        let len = (end - start) as usize;
        buf.resize(len, 0);
        if len == 0 {
            return Ok(());
        }
        self.reader.seek(SeekFrom::Start(start))?;
        self.reader.read_exact(buf)?;
        Ok(())
    }

    /// Split a raw frame payload into `(audio_records, video_packet)`.
    pub fn split_frame<'a>(&self, frame: &'a [u8]) -> Result<(Vec<&'a [u8]>, &'a [u8])> {
        let mut at = 0usize;
        let mut records = Vec::with_capacity(self.header.tracks.len());
        for t in 0..self.header.tracks.len() {
            let len_bytes = frame
                .get(at..at + 4)
                .ok_or_else(|| BinkError::InvalidFrame(format!("track {t}: missing record length")))?;
            let len = u32::from_le_bytes([len_bytes[0], len_bytes[1], len_bytes[2], len_bytes[3]]) as usize;
            let end = at
                .checked_add(4)
                .and_then(|v| v.checked_add(len))
                .ok_or_else(|| BinkError::InvalidFrame(format!("track {t}: length overflow")))?;
            if end > frame.len() {
                return Err(BinkError::InvalidFrame(format!(
                    "track {t}: record length {len} exceeds frame size {}",
                    frame.len()
                )));
            }
            records.push(&frame[at + 4..end]);
            at = end;
        }
        Ok((records, &frame[at..]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn build_synthetic(magic: &[u8; 4], width: u32, height: u32, frames: &[Vec<u8>], track_flags: &[u32]) -> Vec<u8> {
        let n_tracks = track_flags.len();
        let n_frames = frames.len() as u32;
        let header_size = 44 + 12 * n_tracks + 4 * (n_frames as usize + 1);
        let mut out = Vec::new();
        out.extend_from_slice(magic);
        out.extend_from_slice(&0u32.to_le_bytes()); // patched below
        out.extend_from_slice(&n_frames.to_le_bytes());
        let max_len = frames.iter().map(|f| f.len() as u32).max().unwrap_or(0);
        out.extend_from_slice(&max_len.to_le_bytes());
        out.extend_from_slice(&n_frames.to_le_bytes());
        out.extend_from_slice(&width.to_le_bytes());
        out.extend_from_slice(&height.to_le_bytes());
        out.extend_from_slice(&30u32.to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&(n_tracks as u32).to_le_bytes());
        for _ in 0..n_tracks {
            out.extend_from_slice(&4096u32.to_le_bytes());
        }
        for &fl in track_flags {
            out.extend_from_slice(&fl.to_le_bytes());
        }
        for i in 0..n_tracks {
            out.extend_from_slice(&(i as u32).to_le_bytes());
        }
        let mut cur = header_size as u32;
        for (idx, f) in frames.iter().enumerate() {
            let entry = cur | u32::from(idx == 0);
            out.extend_from_slice(&entry.to_le_bytes());
            cur += f.len() as u32;
        }
        out.extend_from_slice(&cur.to_le_bytes());
        for f in frames {
            out.extend_from_slice(f);
        }
        let file_sz = (out.len() - 8) as u32;
        out[4..8].copy_from_slice(&file_sz.to_le_bytes());
        out
    }

    #[test]
    fn parses_all_four_bink1_revisions_and_splits_records() {
        for (magic, expected) in [
            (b"BIKf", BinkVersion::Bikf),
            (b"BIKg", BinkVersion::Bikg),
            (b"BIKh", BinkVersion::Bikh),
            (b"BIKi", BinkVersion::Biki),
        ] {
            let mut f0 = 4u32.to_le_bytes().to_vec();
            f0.extend_from_slice(&[10, 20, 30, 40]); // audio rec (aligned)
            f0.extend_from_slice(&[0xaa, 0xbb]); // video pkt
            let f1 = 0u32.to_le_bytes().into_iter().chain([0xcc, 0xdd]).collect::<Vec<_>>();
            // 800x600 (> old 512x384 cap!) with 1 DCT stereo 48kHz track
            let data = build_synthetic(magic, 800, 600, &[f0, f1], &[0x7000_bb80]);
            let mut reader = BinkReader::from_reader(Cursor::new(data)).unwrap();
            assert_eq!(reader.header().version, expected);
            assert_eq!(reader.header().width, 800);
            assert_eq!(reader.header().height, 600);
            assert!(reader.is_keyframe(0));
            assert!(!reader.is_keyframe(1));
            assert_eq!(reader.header().tracks[0].sample_rate, 48000);
            assert_eq!(reader.header().tracks[0].channels, 2);
            assert_eq!(reader.header().tracks[0].codec, AudioCodec::Dct);

            let mut buf = Vec::new();
            reader.read_frame(0, &mut buf).unwrap();
            let (recs, vid) = reader.split_frame(&buf).unwrap();
            assert_eq!(recs, vec![&[10u8, 20, 30, 40][..]]);
            assert_eq!(vid, &[0xaa, 0xbb]);

            reader.read_frame(1, &mut buf).unwrap();
            let (recs, vid) = reader.split_frame(&buf).unwrap();
            assert_eq!(recs, vec![&[][..]]);
            assert_eq!(vid, &[0xcc, 0xdd]);
        }
    }

    #[test]
    fn rejects_corrupt_dimensions_fps_and_offsets() {
        let mut bad = build_synthetic(b"BIKi", 512, 384, &[vec![0]], &[]);
        bad[28..32].copy_from_slice(&0u32.to_le_bytes()); // fps_num = 0
        assert!(BinkReader::from_reader(Cursor::new(bad)).is_err());

        let mut bad_dim = build_synthetic(b"BIKi", 512, 384, &[vec![0]], &[]);
        bad_dim[20..24].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(BinkReader::from_reader(Cursor::new(bad_dim)).is_err());

        let mut bad_off = build_synthetic(b"BIKi", 512, 384, &[vec![0]], &[]);
        let len = bad_off.len();
        bad_off[len - 5..len - 1].copy_from_slice(&999_999u32.to_le_bytes());
        assert!(BinkReader::from_reader(Cursor::new(bad_off)).is_err());
    }
}
