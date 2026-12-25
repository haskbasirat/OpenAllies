//! Streaming menu and globe movies backed by `aa-bink`.
//!
//! No 8 MB / 600-frame / 512×384 cap and no whole-file RAM buffer: only the container header,
//! offset table, prediction buffers, and a single compressed frame live on the video worker.
use super::{Frame, Movie};
use aa_bink::container::parse_base_header;
use aa_bink::BinkStream;
use aa_ui::fs::DataRoot;
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};

const NATIONS: [&str; 5] = ["USA", "JPN", "GER", "RUS", "GBR"];

// Validate the 44-byte Bink 1 base header (BIKf/BIKg/BIKh/BIKi) without enforcing legacy
// 8 MB / 600-frame / 512x384 caps.
fn timing(header: &[u8]) -> Option<(usize, f32)> {
    let (hdr, _tracks) = parse_base_header(header).ok()?;
    Some((hdr.frame_count as usize, hdr.fps()))
}

fn clip(mounts: &DataRoot, depot: &str, name: &str) -> Option<Movie> {
    let path = mounts.find(&format!("{depot}/Video/MainMenu/{name}.bik"))?;
    let mut file = File::open(&path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() {
        return None;
    }
    let mut header = [0u8; 44];
    file.read_exact(&mut header).ok()?;
    let (frames, fps) = timing(&header)?;
    Some(Movie { name: name.to_owned(), frames, fps, bink: Some(path), audio: None })
}

pub(super) fn playlist(mounts: &DataRoot, globe: bool) -> Vec<Movie> {
    if globe {
        return clip(mounts, "Data", "AAGlobeBig").into_iter().collect();
    }
    let mut movies: Vec<_> = NATIONS
        .iter()
        .filter_map(|nation| clip(mounts, "Video", &format!("{nation}IntroMovie")))
        .collect();
    if movies.is_empty() {
        // Older installations only extracted Data.rwd. Its five identically
        // named single-frame versions are all the same authored backdrop.
        if let Some(still) = NATIONS
            .iter()
            .find_map(|nation| clip(mounts, "Data", &format!("{nation}IntroMovie")))
        {
            movies.push(still);
        }
    }
    movies
}

#[derive(Default)]
pub(super) struct Stream {
    path: PathBuf,
    decoder: Option<BinkStream<BufReader<File>>>,
    rgba: Vec<u8>,
}

impl Stream {
    pub(super) fn frame(&mut self, path: &Path, index: usize) -> Option<Frame> {
        if self.path != path || self.decoder.is_none() {
            self.decoder = None;
            self.path = path.to_owned();
            self.decoder = BinkStream::open(path).ok();
        }
        let decoder = self.decoder.as_mut()?;
        if index >= decoder.frame_count() {
            return None;
        }
        let (w, h) = decoder.decode_frame_at(index, &mut self.rgba).ok()?;
        Some((w, h, self.rgba.clone()))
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
    fn refuses_invalid_metadata_and_allows_large_dimensions() {
        assert_eq!(timing(&header(512, 240, 1)), Some((240, 24.0)));
        assert_eq!(timing(&header(800, 1852, 1)), Some((1852, 24.0)));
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
