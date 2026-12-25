//! Streaming Bink 1 (`BIKf` / `BIKg` / `BIKh` / `BIKi`) container reader, video decoder, and
//! audio decoder (DCT + clean-room RDFT) for OpenAllies.
//!
//! Unlike the earlier menu-only wrapper (capped at 8 MB / 600 frames / 512×384 and buffering the
//! whole `.bik` file in RAM), [`BinkStream`] reads one compressed frame at a time from any
//! `Read + Seek` source, keeps only the prediction buffers plus one reusable RGBA frame buffer
//! in memory, and decodes synchronized PCM `f32` audio tracks alongside video.
//!
//! Clean-room MPL-2.0 implementation using the public Bink 1 specification and the existing
//! MIT-licensed `mercs2_bink` block decoder.

pub mod audio;
pub mod container;
pub mod rdft;
pub mod video;

pub use audio::BinkAudioDecoder;
pub use container::{AudioCodec, AudioTrackInfo, BinkHeader, BinkReader, BinkVersion};
pub use video::BinkVideoDecoder;

use std::fmt;
use std::fs::File;
use std::io::{self, BufReader, Read, Seek};
use std::path::Path;

/// Errors returned while opening, seeking, or decoding a Bink 1 stream.
#[derive(Debug)]
pub enum BinkError {
    Io(io::Error),
    InvalidHeader(String),
    InvalidFrame(String),
    UnsupportedVersion(BinkVersion),
    UnsupportedCodec(String),
    Decode(String),
}

impl fmt::Display for BinkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "bink I/O error: {e}"),
            Self::InvalidHeader(s) => write!(f, "invalid bink header: {s}"),
            Self::InvalidFrame(s) => write!(f, "invalid bink frame: {s}"),
            Self::UnsupportedVersion(v) => write!(f, "unsupported bink video revision: {v:?}"),
            Self::UnsupportedCodec(s) => write!(f, "unsupported bink audio codec: {s}"),
            Self::Decode(s) => write!(f, "bink decode error: {s}"),
        }
    }
}

impl std::error::Error for BinkError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for BinkError {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}

pub type Result<T> = std::result::Result<T, BinkError>;

/// Compute the largest `[width, height]` rectangle that fits inside `[viewport_w, viewport_h]`
/// while preserving the source video's exact aspect ratio (letterboxed or pillarboxed, never
/// stretched).
pub fn aspect_fit_size(video_w: u32, video_h: u32, viewport_w: f32, viewport_h: f32) -> [f32; 2] {
    let vw = viewport_w.max(1.0);
    let vh = viewport_h.max(1.0);
    if video_w == 0 || video_h == 0 {
        return [vw, vh];
    }
    let video_aspect = video_w as f32 / video_h as f32;
    let view_aspect = vw / vh;
    if view_aspect > video_aspect {
        // Wider viewport: match height and pillarbox sides.
        [vh * video_aspect, vh]
    } else {
        // Taller viewport: match width and letterbox top/bottom.
        [vw, vw / video_aspect]
    }
}

/// Decoded full audio track as interleaved `f32` PCM samples normalized to `[-1.0, 1.0]`.
#[derive(Clone, Debug)]
pub struct DecodedAudio {
    pub sample_rate: u32,
    pub channels: u16,
    pub samples: Vec<f32>,
}

impl DecodedAudio {
    /// Total duration in seconds.
    pub fn duration_secs(&self) -> f64 {
        let ch = self.channels.max(1) as f64;
        let sr = self.sample_rate.max(1) as f64;
        self.samples.len() as f64 / (ch * sr)
    }

    /// Root-mean-square energy of the decoded signal.
    pub fn rms(&self) -> f64 {
        if self.samples.is_empty() {
            return 0.0;
        }
        let sum_sq: f64 = self.samples.iter().map(|&s| (s as f64) * (s as f64)).sum();
        (sum_sq / self.samples.len() as f64).sqrt()
    }
}

/// Unified streaming Bink 1 video + audio player.
///
/// Only the header/offset table, decoder prediction buffers, and a single compressed frame buffer
/// are kept in RAM at any time.
pub struct BinkStream<R: Read + Seek> {
    reader: BinkReader<R>,
    video: BinkVideoDecoder,
    audio: Option<(usize, BinkAudioDecoder)>,
    frame_buf: Vec<u8>,
    next_frame: usize,
}

impl BinkStream<BufReader<File>> {
    /// Open a `.bik` file from disk for streaming playback.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let file = File::open(path)?;
        Self::from_reader(BufReader::with_capacity(64 * 1024, file))
    }

    /// Read only the header metadata (dimensions, frame count, FPS, audio tracks) without
    /// allocating decoder buffers.
    pub fn probe(path: impl AsRef<Path>) -> Result<BinkHeader> {
        let file = File::open(path)?;
        let reader = BinkReader::from_reader(BufReader::with_capacity(16 * 1024, file))?;
        Ok(reader.header().clone())
    }
}

impl<R: Read + Seek> BinkStream<R> {
    /// Wrap any seekable byte stream as a streaming Bink 1 decoder.
    pub fn from_reader(reader: R) -> Result<Self> {
        let reader = BinkReader::from_reader(reader)?;
        let video = BinkVideoDecoder::new(reader.header())?;
        let audio = if !reader.header().tracks.is_empty() {
            match BinkAudioDecoder::new(&reader.header().tracks[0]) {
                Ok(dec) => Some((0, dec)),
                Err(_) => None,
            }
        } else {
            None
        };
        Ok(Self {
            reader,
            video,
            audio,
            frame_buf: Vec::new(),
            next_frame: 0,
        })
    }

    /// Parsed container header.
    pub fn header(&self) -> &BinkHeader {
        self.reader.header()
    }

    /// Total number of video frames.
    pub fn frame_count(&self) -> usize {
        self.reader.header().frame_count as usize
    }

    /// Nominal frames per second.
    pub fn fps(&self) -> f32 {
        self.reader.header().fps()
    }

    /// Video frame dimensions `(width, height)`.
    pub fn dimensions(&self) -> (u32, u32) {
        (self.reader.header().width, self.reader.header().height)
    }

    /// Total duration in seconds based on frame count and FPS.
    pub fn duration_secs(&self) -> f64 {
        let fps = self.fps() as f64;
        if fps <= 0.0 {
            0.0
        } else {
            self.frame_count() as f64 / fps
        }
    }

    /// Next frame index that will be decoded.
    pub fn next_frame_index(&self) -> usize {
        self.next_frame
    }

    /// Metadata for an audio track, if present.
    pub fn audio_info(&self, track: usize) -> Option<&AudioTrackInfo> {
        self.reader.header().tracks.get(track)
    }

    /// Reset video and audio decoders back to frame 0 for seamless looping.
    pub fn reset(&mut self) -> Result<()> {
        self.video = BinkVideoDecoder::new(self.reader.header())?;
        if let Some((track, _)) = self.audio {
            self.audio = Some((track, BinkAudioDecoder::new(&self.reader.header().tracks[track])?));
        }
        self.next_frame = 0;
        Ok(())
    }

    /// Select which audio track index [`Self::decode_next_av`] decodes (`None` disables audio).
    pub fn select_audio_track(&mut self, track: Option<usize>) -> Result<()> {
        self.audio = match track {
            Some(idx) => {
                let info = self
                    .reader
                    .header()
                    .tracks
                    .get(idx)
                    .ok_or_else(|| BinkError::InvalidFrame(format!("audio track {idx} out of range")))?;
                Some((idx, BinkAudioDecoder::new(info)?))
            }
            None => None,
        };
        Ok(())
    }

    /// Decode the next sequential frame's video directly into `rgba_out` (reusing its capacity).
    /// Returns `Ok(None)` after the final frame.
    pub fn decode_next_video_into(&mut self, rgba_out: &mut Vec<u8>) -> Result<Option<(u32, u32)>> {
        if self.next_frame >= self.frame_count() {
            return Ok(None);
        }
        let idx = self.next_frame as u32;
        self.reader.read_frame(idx, &mut self.frame_buf)?;
        let (_, video_packet) = self.reader.split_frame(&self.frame_buf)?;
        let dims = self.video.decode_into_rgba(idx, video_packet, rgba_out)?;
        self.next_frame += 1;
        Ok(Some(dims))
    }

    /// Decode the next sequential frame's video into `rgba_out` and, if an audio track is selected,
    /// append its decoded interleaved `f32` PCM samples to `audio_out`.
    pub fn decode_next_av(
        &mut self,
        rgba_out: &mut Vec<u8>,
        audio_out: &mut Vec<f32>,
    ) -> Result<Option<(u32, u32)>> {
        if self.next_frame >= self.frame_count() {
            return Ok(None);
        }
        let idx = self.next_frame as u32;
        self.reader.read_frame(idx, &mut self.frame_buf)?;
        let (audio_records, video_packet) = self.reader.split_frame(&self.frame_buf)?;
        if let Some((track_idx, dec)) = self.audio.as_mut()
            && let Some(rec) = audio_records.get(*track_idx)
            && !rec.is_empty()
        {
            dec.decode_record_f32_append(rec, audio_out)?;
        }
        let dims = self.video.decode_into_rgba(idx, video_packet, rgba_out)?;
        self.next_frame += 1;
        Ok(Some(dims))
    }

    /// Decode frame `index` into `rgba_out`.
    ///
    /// Because Bink inter frames depend on every preceding frame, forward skips decode intermediate
    /// prediction planes without performing YUV→RGBA conversion, and backward seeks reset to frame
    /// 0 cleanly (for looping).
    pub fn decode_frame_at(&mut self, index: usize, rgba_out: &mut Vec<u8>) -> Result<(u32, u32)> {
        if index >= self.frame_count() {
            return Err(BinkError::InvalidFrame(format!(
                "frame {index} out of range (frame_count={})",
                self.frame_count()
            )));
        }
        if index < self.next_frame {
            self.reset()?;
        }
        while self.next_frame < index {
            let i = self.next_frame as u32;
            self.reader.read_frame(i, &mut self.frame_buf)?;
            let (_, video_packet) = self.reader.split_frame(&self.frame_buf)?;
            self.video.decode_skip(i, video_packet)?;
            self.next_frame += 1;
        }
        let i = index as u32;
        self.reader.read_frame(i, &mut self.frame_buf)?;
        let (_, video_packet) = self.reader.split_frame(&self.frame_buf)?;
        let dims = self.video.decode_into_rgba(i, video_packet, rgba_out)?;
        self.next_frame = index + 1;
        Ok(dims)
    }

    /// Stream an entire audio track into interleaved `f32` PCM without decoding video pixels.
    pub fn decode_audio_track_f32(&mut self, track: usize) -> Result<DecodedAudio> {
        let info = self
            .reader
            .header()
            .tracks
            .get(track)
            .cloned()
            .ok_or_else(|| BinkError::InvalidFrame(format!("audio track {track} out of range")))?;
        let mut decoder = BinkAudioDecoder::new(&info)?;
        let mut samples = Vec::new();
        let mut buf = Vec::new();
        let total = self.frame_count() as u32;
        for idx in 0..total {
            self.reader.read_frame(idx, &mut buf)?;
            let (records, _) = self.reader.split_frame(&buf)?;
            if let Some(rec) = records.get(track)
                && !rec.is_empty()
            {
                decoder.decode_record_f32_append(rec, &mut samples)?;
            }
        }
        Ok(DecodedAudio {
            sample_rate: info.sample_rate,
            channels: info.channels as u16,
            samples,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aspect_fit_preserves_ratio_without_stretching() {
        // 512x384 (4:3) inside 1600x900 (16:9) -> pillarboxed to 1200x900.
        let [w, h] = aspect_fit_size(512, 384, 1600.0, 900.0);
        assert!((w - 1200.0).abs() < 0.01 && (h - 900.0).abs() < 0.01);

        // 512x384 (4:3) inside 1024x1024 (1:1) -> letterboxed to 1024x768.
        let [w, h] = aspect_fit_size(512, 384, 1024.0, 1024.0);
        assert!((w - 1024.0).abs() < 0.01 && (h - 768.0).abs() < 0.01);

        // 640x512 (5:4) inside 1920x1080 -> 1350x1080.
        let [w, h] = aspect_fit_size(640, 512, 1920.0, 1080.0);
        assert!((w - 1350.0).abs() < 0.01 && (h - 1080.0).abs() < 0.01);

        // Zero dimensions fall back safely to viewport.
        assert_eq!(aspect_fit_size(0, 384, 800.0, 600.0), [800.0, 600.0]);
    }
}
