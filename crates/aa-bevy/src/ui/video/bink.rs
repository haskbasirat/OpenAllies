//! The player's menu movies are short BIKi clips. Keep one compressed movie
//! and its prediction buffers on the video worker, never a list of RGBA frames.
use super::{Frame, Movie};
use aa_ui::fs::DataRoot;
use mercs2_bink::{Movie as Bink, VideoDecoder};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

const MAX_BYTES: u64 = 8 * 1024 * 1024;
const NATIONS: [&str; 5] = ["USA", "JPN", "GER", "RUS", "GBR"];

// Validate before the decoder allocates its frame index or prediction buffers.
// The largest shipped menu clip is 512x384, the longest is 501 frames.
fn timing(header: &[u8]) -> Option<(usize, f32)> {
    if header.len() < 44 || &header[..4] != b"BIKi" {
        return None;
    }
    let word = |i: usize| u32::from_le_bytes(header[i..i + 4].try_into().unwrap());
    let frames = word(8);
    let fps = word(28) as f32 / word(32) as f32;
    (frames > 0 && (frames..=600).contains(&word(16))
        && (1..=512).contains(&word(20)) && (1..=384).contains(&word(24))
        && (1.0..=60.0).contains(&fps) && word(40) <= 1)
        .then_some((frames as usize, fps))
}

fn clip(mounts: &DataRoot, depot: &str, name: &str) -> Option<Movie> {
    let path = mounts.find(&format!("{depot}/Video/MainMenu/{name}.bik"))?;
    let mut file = File::open(&path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return None;
    }
    let mut header = [0; 44];
    file.read_exact(&mut header).ok()?;
    let (frames, fps) = timing(&header)?;
    Some(Movie { name: name.to_owned(), frames, fps, bink: Some(path), audio: None })
}

pub(super) fn playlist(mounts: &DataRoot, globe: bool) -> Vec<Movie> {
    if globe {
        return clip(mounts, "Data", "AAGlobeBig").into_iter().collect();
    }
    let mut movies: Vec<_> = NATIONS.iter()
        .filter_map(|nation| clip(mounts, "Video", &format!("{nation}IntroMovie")))
        .collect();
    if movies.is_empty() {
        // Older installations only extracted Data.rwd. Its five identically
        // named single-frame versions are all the same authored backdrop.
        if let Some(still) = NATIONS.iter().find_map(|nation| clip(mounts, "Data", &format!("{nation}IntroMovie"))) {
            movies.push(still);
        }
    }
    movies
}

#[derive(Default)]
pub(super) struct Stream {
    path: PathBuf,
    bytes: Vec<u8>,
    decoder: Option<VideoDecoder>,
    next: usize,
}

impl Stream {
    pub(super) fn frame(&mut self, path: &Path, index: usize) -> Option<Frame> {
        if self.path != path {
            self.bytes.clear();
            self.decoder = None;
            self.path = path.to_owned();
            File::open(path).ok()?.take(MAX_BYTES + 1).read_to_end(&mut self.bytes).ok()?;
        }
        if self.bytes.len() as u64 > MAX_BYTES || index >= timing(&self.bytes)?.0 {
            return None;
        }
        let movie = Bink::parse(&self.bytes).ok()?;
        if self.decoder.is_none() || index < self.next {
            self.decoder = Some(VideoDecoder::new(&movie).ok()?);
            self.next = 0;
        }
        let decoder = self.decoder.as_mut()?;
        // Inter frames depend on every preceding frame, even when the game
        // clock skipped ahead. Only the requested frame needs RGB conversion.
        while self.next < index {
            decoder.decode(&movie, self.next as u32).ok()?;
            self.next += 1;
        }
        let frame = decoder.decode(&movie, index as u32).ok()?;
        self.next += 1;
        Some((frame.width, frame.height, mercs2_bink::rgb::to_rgba(frame)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(width: u32, frames: u32, fps_denominator: u32) -> Vec<u8> {
        let mut bytes = b"BIKi".to_vec();
        for value in [100, frames, 32, frames, width, 384, 24, fps_denominator, 0, 0] {
            bytes.extend(value.to_le_bytes());
        }
        bytes
    }

    #[test]
    fn refuses_invalid_metadata_before_decoding() {
        assert_eq!(timing(&header(512, 240, 1)), Some((240, 24.0)));
        assert_eq!(timing(&header(512, 1, 1)), Some((1, 24.0)));
        assert_eq!(timing(&header(512, 1, 0)), None);
        assert_eq!(timing(&header(512, u32::MAX, 1)), None);
        assert_eq!(timing(&header(u32::MAX, 240, 1)), None);
        assert_eq!(timing(&header(512, 240, 1)[..43]), None);
    }

    #[test]
    fn fallback_uses_the_data_still_and_globe_when_video_is_missing() {
        let root = std::env::temp_dir().join(format!("aa-menu-clips-{}", std::process::id()));
        let data = root.join("data/video/mainmenu");
        let video = root.join("video/video/mainmenu");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&video).unwrap();
        std::fs::write(data.join("usaintromovie.BIK"), header(512, 1, 1)).unwrap();
        std::fs::write(data.join("aaglobebig.bik"), header(90, 501, 1)).unwrap();
        let source = DataRoot::new(&root);
        assert_eq!(playlist(&source, false)[0].frames, 1);
        assert_eq!(playlist(&source, true)[0].frames, 501);
        std::fs::write(video.join("jpnintromovie.bik"), header(512, 239, 1)).unwrap();
        let source = DataRoot::new(&root);
        let movies = playlist(&source, false);
        assert_eq!(movies.len(), 1);
        assert_eq!(movies[0].frames, 239);
        assert_eq!(playlist(&source, true)[0].frames, 501);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore = "requires local menu media from the installed game"]
    fn installed_movies_decode_in_order_and_loop() {
        let root = PathBuf::from(std::env::var_os("AA_GAME_ROOT").unwrap());
        let mounts = DataRoot::new(root.join("reconstruction/assets/original"));
        let mut stream = Stream::default();
        let mut movies = playlist(&mounts, false);
        assert_eq!(movies.len(), 5);
        movies.extend(playlist(&mounts, true));
        assert_eq!(movies.len(), 6);
        for movie in movies {
            let path = movie.bink.unwrap();
            let first = stream.frame(&path, 0).unwrap();
            // Each parade starts with a fade from black.
            let sample = stream.frame(&path, 24).unwrap();
            assert!(sample.2.chunks_exact(4).any(|p| p[0] > 32), "{}", movie.name);
            assert!(first.2 != sample.2, "{}", movie.name);
            stream.frame(&path, movie.frames - 1).unwrap();
            assert!(first.2 == stream.frame(&path, 0).unwrap().2, "{}", movie.name);
        }
    }
}
