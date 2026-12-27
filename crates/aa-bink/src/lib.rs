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

/// Result of advancing [`AvSyncClock`] by one presentation tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AvSyncStep {
    /// Clamped 0-based video frame index to present.
    pub frame_index: usize,
    /// Synchronized video presentation timestamp in seconds.
    pub video_pts_secs: f64,
    /// Signed drift (`video_pts - audio_pts`) measured before clamping (`0.0` when audio PTS is absent).
    pub drift_secs: f64,
    /// True if drift exceeded `max_drift_secs` and was clamped back to audio PTS.
    pub clamped: bool,
    /// True once playback reached or passed the final frame.
    pub finished: bool,
}

/// Video-to-audio synchronization clock with hitch and drift clamping.
///
/// Tracks wall-clock delta with a per-frame step ceiling (`max_step_secs`) so main-thread
/// hitches do not catapult video frames past audio, and locks video PTS against the active
/// audio playback clock within `max_drift_secs` (slewing gently for minor skew and snapping
/// cleanly when drift exceeds the threshold).
#[derive(Clone, Debug)]
pub struct AvSyncClock {
    fps: f64,
    frame_count: usize,
    once: bool,
    max_drift_secs: f64,
    max_step_secs: f64,
    video_clock_secs: f64,
    last_wall_secs: Option<f64>,
    finished: bool,
}

impl AvSyncClock {
    /// Default drift threshold before clamping video PTS back to audio PTS (80 ms, ~2 frames at 24 fps).
    pub const DEFAULT_MAX_DRIFT_SECS: f64 = 0.08;
    /// Default wall-clock step ceiling per update (100 ms) to prevent large skips after hitches.
    pub const DEFAULT_MAX_STEP_SECS: f64 = 0.10;

    pub fn new(fps: f32, frame_count: usize, once: bool) -> Self {
        Self {
            fps: (fps as f64).max(1e-3),
            frame_count,
            once,
            max_drift_secs: Self::DEFAULT_MAX_DRIFT_SECS,
            max_step_secs: Self::DEFAULT_MAX_STEP_SECS,
            video_clock_secs: 0.0,
            last_wall_secs: None,
            finished: frame_count == 0,
        }
    }

    /// Override the A/V drift clamping threshold in seconds.
    pub fn with_max_drift(mut self, max_drift_secs: f64) -> Self {
        self.max_drift_secs = max_drift_secs.max(1e-3);
        self
    }

    /// Override the maximum single-tick wall-clock step in seconds.
    pub fn with_max_step(mut self, max_step_secs: f64) -> Self {
        self.max_step_secs = max_step_secs.max(1e-3);
        self
    }

    /// Reset playback back to PTS 0.0 (e.g. when looping to the next clip).
    pub fn reset(&mut self, fps: f32, frame_count: usize, once: bool) {
        self.fps = (fps as f64).max(1e-3);
        self.frame_count = frame_count;
        self.once = once;
        self.video_clock_secs = 0.0;
        self.last_wall_secs = None;
        self.finished = frame_count == 0;
    }

    /// Nominal presentation timestamp of `frame_index` in seconds.
    pub fn frame_pts_secs(frame_index: usize, fps: f64) -> f64 {
        if fps <= 0.0 { 0.0 } else { frame_index as f64 / fps }
    }

    /// Total duration of the configured clip in seconds.
    pub fn duration_secs(&self) -> f64 {
        Self::frame_pts_secs(self.frame_count, self.fps)
    }

    /// Current synchronized video PTS in seconds.
    pub fn video_pts_secs(&self) -> f64 {
        self.video_clock_secs
    }

    /// True once a `once`-mode clip reached its final frame.
    pub fn finished(&self) -> bool {
        self.finished
    }

    /// Advance the clock to `wall_secs`, optionally locking against the authoritative
    /// `audio_pts_secs` elapsed playback position of the accompanying soundtrack.
    pub fn advance(&mut self, wall_secs: f64, audio_pts_secs: Option<f64>) -> AvSyncStep {
        if self.frame_count == 0 {
            self.finished = true;
            return AvSyncStep {
                frame_index: 0,
                video_pts_secs: 0.0,
                drift_secs: 0.0,
                clamped: false,
                finished: true,
            };
        }
        let dt = match self.last_wall_secs {
            None => 0.0,
            Some(prev) => (wall_secs - prev).clamp(0.0, self.max_step_secs),
        };
        self.last_wall_secs = Some(wall_secs);
        self.video_clock_secs = (self.video_clock_secs + dt).max(0.0);

        let mut drift_secs = 0.0;
        let mut clamped = false;
        if let Some(audio_pts) = audio_pts_secs.filter(|t| t.is_finite() && *t >= 0.0) {
            drift_secs = self.video_clock_secs - audio_pts;
            if drift_secs.abs() > self.max_drift_secs {
                self.video_clock_secs = audio_pts;
                clamped = true;
            } else if drift_secs.abs() > 0.015 {
                self.video_clock_secs -= drift_secs * 0.25;
            }
        }

        let raw_index = (self.video_clock_secs * self.fps + 1e-6).floor().max(0.0) as usize;
        let frame_index = if raw_index >= self.frame_count {
            if self.once {
                self.finished = true;
                self.frame_count - 1
            } else {
                let dur = self.duration_secs().max(1e-6);
                self.video_clock_secs %= dur;
                raw_index % self.frame_count
            }
        } else {
            raw_index
        };

        AvSyncStep {
            frame_index,
            video_pts_secs: self.video_clock_secs,
            drift_secs,
            clamped,
            finished: self.finished,
        }
    }
}

/// One timed subtitle entry synchronized against cutscene/speech PTS.
#[derive(Clone, Debug, PartialEq)]
pub struct SubtitleCue {
    pub start_secs: f64,
    pub end_secs: f64,
    pub text: String,
    pub portrait_ids: Option<String>,
}

/// Authored subtitle cue input before automatic duration resolution.
#[derive(Clone, Debug, PartialEq)]
pub struct SubtitleSpec {
    /// Authored duration in seconds; `<= 0.0` automatically derives duration from audio length
    /// proportionally to text character count (matching `template_audio.tgi`).
    pub duration_secs: f64,
    pub text: String,
    pub portrait_ids: Option<String>,
}

/// Ordered, non-overlapping subtitle timeline synced to audio/video PTS.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SubtitleTrack {
    pub cues: Vec<SubtitleCue>,
}

impl SubtitleTrack {
    /// Resolve authored `[Subtitle]` specs against the authoritative audio duration.
    ///
    /// Specs with `duration_secs > 0.0` keep their authored spans; specs with
    /// `duration_secs <= 0.0` split the remaining audio duration proportionally by character
    /// count (at least 1 weight per cue so short lines remain readable).
    pub fn build(specs: &[SubtitleSpec], audio_duration_secs: f64) -> Self {
        let total = audio_duration_secs.max(0.0);
        let explicit_sum: f64 = specs
            .iter()
            .filter(|s| s.duration_secs > 0.0)
            .map(|s| s.duration_secs)
            .sum();
        let remaining = (total - explicit_sum).max(0.0);
        let auto_weights: Vec<usize> = specs
            .iter()
            .map(|s| {
                if s.duration_secs > 0.0 {
                    0
                } else {
                    s.text.trim().chars().count().max(1)
                }
            })
            .collect();
        let total_auto_weight: usize = auto_weights.iter().sum();

        let mut cursor = 0.0;
        let mut cues = Vec::with_capacity(specs.len());
        for (spec, weight) in specs.iter().zip(auto_weights) {
            let dur = if spec.duration_secs > 0.0 {
                spec.duration_secs
            } else if total_auto_weight > 0 && remaining > 0.0 {
                remaining * (weight as f64 / total_auto_weight as f64)
            } else {
                (weight as f64 * 0.06).clamp(1.5, 6.0)
            };
            let start = cursor;
            let end = start + dur;
            cursor = end;
            cues.push(SubtitleCue {
                start_secs: start,
                end_secs: end,
                text: spec.text.clone(),
                portrait_ids: spec.portrait_ids.clone(),
            });
        }
        Self { cues }
    }

    /// Return the subtitle cue active at `pts_secs` (`start <= pts < end`).
    pub fn active_at(&self, pts_secs: f64) -> Option<&SubtitleCue> {
        if !pts_secs.is_finite() || pts_secs < 0.0 {
            return None;
        }
        self.cues
            .iter()
            .find(|c| pts_secs >= c.start_secs && pts_secs < c.end_secs)
    }

    /// Total spanned duration in seconds.
    pub fn total_duration_secs(&self) -> f64 {
        self.cues.last().map_or(0.0, |c| c.end_secs)
    }
}

/// Summary of an audio/video PTS alignment audit over a `.bik` stream.
#[derive(Clone, Debug)]
pub struct AvAlignmentReport {
    pub frame_count: usize,
    pub fps: f32,
    pub video_duration_secs: f64,
    pub audio_duration_secs: f64,
    /// Absolute difference between final audio duration and video duration.
    pub end_delta_secs: f64,
    /// Maximum signed `(cumulative_audio_pts - video_pts)` across frames (pre-buffering lead).
    pub max_audio_lead_secs: f64,
    /// Maximum signed `(video_pts - cumulative_audio_pts)` across frames (audio lag).
    pub max_audio_lag_secs: f64,
    /// Audio sample count decoded.
    pub total_audio_samples: usize,
    /// Root-mean-square energy of the decoded audio track.
    pub audio_rms: f64,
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

    /// Audit audio/video timestamp alignment across every frame of `track` without full RGBA
    /// conversion of intermediate frames.
    pub fn audit_av_alignment(&mut self, track: usize) -> Result<AvAlignmentReport> {
        let info = self
            .reader
            .header()
            .tracks
            .get(track)
            .cloned()
            .ok_or_else(|| BinkError::InvalidFrame(format!("audio track {track} out of range")))?;
        let mut decoder = BinkAudioDecoder::new(&info)?;
        let mut buf = Vec::new();
        let mut frame_pcm = Vec::new();
        let fps = self.fps();
        let fps_f64 = (fps as f64).max(1e-3);
        let total_frames = self.frame_count();
        let ch = info.channels.max(1) as f64;
        let sr = info.sample_rate.max(1) as f64;

        let mut total_samples: usize = 0;
        let mut sum_sq: f64 = 0.0;
        let mut max_audio_lead_secs = 0.0f64;
        let mut max_audio_lag_secs = 0.0f64;
        let mut prev_audio_pts = 0.0f64;

        for idx in 0..total_frames {
            self.reader.read_frame(idx as u32, &mut buf)?;
            let (records, _) = self.reader.split_frame(&buf)?;
            frame_pcm.clear();
            if let Some(rec) = records.get(track)
                && !rec.is_empty()
            {
                decoder.decode_record_f32_append(rec, &mut frame_pcm)?;
                for &s in &frame_pcm {
                    if !s.is_finite() || !(-1.0..=1.0).contains(&s) {
                        return Err(BinkError::Decode(format!(
                            "non-finite or out-of-range audio sample {s} at frame {idx}"
                        )));
                    }
                    sum_sq += (s as f64) * (s as f64);
                }
                total_samples += frame_pcm.len();
            }
            let audio_pts = total_samples as f64 / (ch * sr);
            if audio_pts + 1e-9 < prev_audio_pts {
                return Err(BinkError::Decode(format!(
                    "non-monotonic audio PTS at frame {idx}: {audio_pts} < {prev_audio_pts}"
                )));
            }
            prev_audio_pts = audio_pts;
            let video_pts = AvSyncClock::frame_pts_secs(idx + 1, fps_f64);
            let lead = audio_pts - video_pts;
            if lead > max_audio_lead_secs {
                max_audio_lead_secs = lead;
            }
            if -lead > max_audio_lag_secs {
                max_audio_lag_secs = -lead;
            }
        }
        let video_duration_secs = AvSyncClock::frame_pts_secs(total_frames, fps_f64);
        let audio_duration_secs = total_samples as f64 / (ch * sr);
        let audio_rms = if total_samples == 0 {
            0.0
        } else {
            (sum_sq / total_samples as f64).sqrt()
        };
        Ok(AvAlignmentReport {
            frame_count: total_frames,
            fps,
            video_duration_secs,
            audio_duration_secs,
            end_delta_secs: (audio_duration_secs - video_duration_secs).abs(),
            max_audio_lead_secs,
            max_audio_lag_secs,
            total_audio_samples: total_samples,
            audio_rms,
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

    #[test]
    fn av_sync_clock_clamps_hitches_and_locks_drift_to_audio_pts() {
        let mut clock = AvSyncClock::new(24.0, 240, true)
            .with_max_drift(0.08)
            .with_max_step(0.10);

        let s0 = clock.advance(100.0, Some(0.0));
        assert_eq!(s0.frame_index, 0);
        assert!(!s0.clamped);
        assert!(!s0.finished);

        let mut wall = 100.0;
        let mut audio = 0.0;
        for _ in 0..60 {
            wall += 1.0 / 60.0;
            audio += 1.0 / 60.0;
            let step = clock.advance(wall, Some(audio));
            assert!(!step.clamped);
            assert!((step.video_pts_secs - audio).abs() < 0.02);
        }
        assert_eq!(clock.advance(wall, Some(audio)).frame_index, 24);

        // Simulate a 2.5-second main-thread hitch while audio stayed at 1.05s.
        wall += 2.5;
        audio = 1.05;
        let after_hitch = clock.advance(wall, Some(audio));
        assert!((after_hitch.video_pts_secs - audio).abs() < 0.06);

        // Simulate severe audio jump ahead by 1.5s: clamps immediately to audio PTS.
        wall += 1.0 / 60.0;
        audio = 2.60;
        let resynced = clock.advance(wall, Some(audio));
        assert!(resynced.clamped);
        assert!((resynced.video_pts_secs - audio).abs() < 1e-6);
        assert_eq!(resynced.frame_index, (2.60 * 24.0_f64).floor() as usize);

        // Reaching end marks `once` clip finished and clamps at last frame.
        let end = clock.advance(wall + 0.05, Some(10.5));
        assert!(end.finished);
        assert_eq!(end.frame_index, 239);
    }

    #[test]
    fn subtitle_track_auto_assigns_durations_and_tracks_active_cue_by_pts() {
        let specs = [
            SubtitleSpec { duration_secs: 2.0, text: "Briefing intro.".into(), portrait_ids: Some("eisenhower".into()) },
            SubtitleSpec { duration_secs: 0.0, text: "Ten chars!".into(), portrait_ids: None },
            SubtitleSpec { duration_secs: 0.0, text: "Twenty characters!!!".into(), portrait_ids: None },
        ];
        let track = SubtitleTrack::build(&specs, 8.0);
        assert_eq!(track.cues.len(), 3);
        assert!((track.cues[0].start_secs - 0.0).abs() < 1e-6 && (track.cues[0].end_secs - 2.0).abs() < 1e-6);
        assert!((track.cues[1].start_secs - 2.0).abs() < 1e-6 && (track.cues[1].end_secs - 4.0).abs() < 1e-6);
        assert!((track.cues[2].start_secs - 4.0).abs() < 1e-6 && (track.cues[2].end_secs - 8.0).abs() < 1e-6);
        assert!((track.total_duration_secs() - 8.0).abs() < 1e-6);

        assert_eq!(track.active_at(0.5).map(|c| c.text.as_str()), Some("Briefing intro."));
        assert_eq!(track.active_at(2.5).map(|c| c.text.as_str()), Some("Ten chars!"));
        assert_eq!(track.active_at(6.0).map(|c| c.text.as_str()), Some("Twenty characters!!!"));
        assert_eq!(track.active_at(8.0), None);
        assert_eq!(track.active_at(-0.1), None);
    }
}
