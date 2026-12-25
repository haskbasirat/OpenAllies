//! Streaming Bink 1 video decoder with zero per-frame RGBA allocation and no file-size,
//! frame-count, or 512×384 resolution cap.
//!
//! Uses `mercs2_bink::VideoDecoder` internally for `BIKi` frame packets, feeding it a minimal
//! reusable single-frame container view (`track_count = 0`) so only the prediction buffers and
//! one compressed video packet reside in memory instead of the whole `.bik` file.

use crate::container::{BinkHeader, BinkVersion};
use crate::{BinkError, Result};

/// Stateful streaming video decoder for one Bink 1 stream.
pub struct BinkVideoDecoder {
    version: BinkVersion,
    width: u32,
    height: u32,
    fps_num: u32,
    fps_den: u32,
    video_flags: u32,
    inner: mercs2_bink::VideoDecoder,
    /// Compact reusable `BIKi` wrapper buffer (header + offset table + one video packet).
    scratch: Vec<u8>,
}

impl BinkVideoDecoder {
    pub fn new(header: &BinkHeader) -> Result<Self> {
        // Note: all shipped Axis & Allies 2004 movies are BIKi.
        // BIKf/BIKg/BIKh containers are parsed cleanly in `container.rs` (including audio
        // splitting and decoding), while video packet decoding currently supports BIKi.
        if header.version != BinkVersion::Biki {
            return Err(BinkError::UnsupportedVersion(header.version));
        }
        let mut init_buf = Vec::with_capacity(52);
        write_mini_header(
            &mut init_buf,
            0,
            header.width,
            header.height,
            header.fps_num,
            header.fps_den,
            header.video_flags,
            &[],
        );
        let movie = mercs2_bink::Movie::parse(&init_buf).map_err(BinkError::Decode)?;
        let inner = mercs2_bink::VideoDecoder::new(&movie).map_err(BinkError::Decode)?;
        Ok(Self {
            version: header.version,
            width: header.width,
            height: header.height,
            fps_num: header.fps_num,
            fps_den: header.fps_den,
            video_flags: header.video_flags,
            inner,
            scratch: init_buf,
        })
    }

    pub fn version(&self) -> BinkVersion {
        self.version
    }

    pub fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    fn decode_raw(&mut self, frame_index: u32, video_packet: &[u8]) -> Result<&mercs2_bink::Frame> {
        write_mini_header(
            &mut self.scratch,
            frame_index,
            self.width,
            self.height,
            self.fps_num,
            self.fps_den,
            self.video_flags,
            video_packet,
        );
        let movie = mercs2_bink::Movie::parse(&self.scratch).map_err(BinkError::Decode)?;
        self.inner.decode(&movie, frame_index).map_err(BinkError::Decode)
    }

    /// Decode an intermediate frame's prediction buffers without converting YUV to RGBA.
    pub fn decode_skip(&mut self, frame_index: u32, video_packet: &[u8]) -> Result<()> {
        let _ = self.decode_raw(frame_index, video_packet)?;
        Ok(())
    }

    /// Decode frame `frame_index` and write tightly packed RGBA8 pixels directly into `rgba_out`
    /// (reusing its allocation).
    pub fn decode_into_rgba(
        &mut self,
        frame_index: u32,
        video_packet: &[u8],
        rgba_out: &mut Vec<u8>,
    ) -> Result<(u32, u32)> {
        let frame = self.decode_raw(frame_index, video_packet)?;
        let (w, h) = (frame.width as usize, frame.height as usize);
        let cw = w.div_ceil(2);
        rgba_out.resize(w * h * 4, 255);
        for row in 0..h {
            let y_row = &frame.y[row * w..(row + 1) * w];
            let c_row = (row / 2) * cw;
            let dst_row = &mut rgba_out[row * w * 4..(row + 1) * w * 4];
            for col in 0..w {
                let c = c_row + col / 2;
                let [r, g, b] = mercs2_bink::rgb::pixel(y_row[col], frame.u[c], frame.v[c]);
                let di = col * 4;
                dst_row[di] = r;
                dst_row[di + 1] = g;
                dst_row[di + 2] = b;
                dst_row[di + 3] = 255;
            }
        }
        Ok((frame.width, frame.height))
    }
}

#[allow(clippy::too_many_arguments)]
fn write_mini_header(
    out: &mut Vec<u8>,
    frame_index: u32,
    width: u32,
    height: u32,
    fps_num: u32,
    fps_den: u32,
    video_flags: u32,
    video_packet: &[u8],
) {
    let count = frame_index + 1;
    let table_len = (count as usize + 1) * 4;
    let payload_off = 44 + table_len;
    let total_len = payload_off + video_packet.len();
    out.clear();
    out.reserve(total_len);
    out.extend_from_slice(b"BIKi");
    out.extend_from_slice(&((total_len - 8) as u32).to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&(video_packet.len() as u32).to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
    out.extend_from_slice(&fps_num.to_le_bytes());
    out.extend_from_slice(&fps_den.to_le_bytes());
    out.extend_from_slice(&video_flags.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // track_count = 0 (video packet only)
    // Zero-filled offsets up to frame_index, then [start, end] for this single frame.
    out.resize(44 + frame_index as usize * 4, 0);
    out.extend_from_slice(&(payload_off as u32).to_le_bytes());
    out.extend_from_slice(&(total_len as u32).to_le_bytes());
    out.extend_from_slice(video_packet);
}
