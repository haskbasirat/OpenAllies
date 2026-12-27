//! The film behind the home page: the parades the original shows behind its
//! main menu, read from the player's own prepared game files.
use super::*;
use egui::{ColorImage, TextureHandle, TextureOptions};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, sync_channel};
use std::time::{Duration, Instant};

const NATIONS: [&str; 5] = ["USA", "JPN", "GER", "RUS", "GBR"];

struct Shot {
    image: ColorImage,
    period: f32,
}

pub struct Film {
    shots: Receiver<Shot>,
    picture: Option<TextureHandle>,
    next: Instant,
    /// How much of it is seen, from 0 to 1.
    pub seen: f32,
}

fn reels(root: &Path) -> Vec<PathBuf> {
    let dir = root.join("reconstruction/assets/original/Video/Video/MainMenu");
    let Ok(files) = dir.read_dir() else {
        return Vec::new();
    };
    let files: Vec<_> = files.flatten().map(|f| f.path()).collect();
    NATIONS
        .iter()
        .filter_map(|nation| {
            let name = format!("{nation}IntroMovie.bik");
            files
                .iter()
                .find(|f| f.file_name().is_some_and(|n| n.eq_ignore_ascii_case(&name)))
                .cloned()
        })
        .collect()
}

impl Film {
    /// Nothing when the player's films are not on this computer.
    pub fn open(ctx: &egui::Context, root: &Path) -> Option<Self> {
        let reels = reels(root);
        if reels.is_empty() {
            return None;
        }
        // Three pictures wait at most. While nobody takes them, as when the
        // page is closed or a battle runs, the reader waits too.
        let (tx, shots) = sync_channel(3);
        let wake = ctx.clone();
        std::thread::Builder::new()
            .name("menu-film".into())
            .spawn(move || {
                let mut first = true;
                // The first film comes up from black. A launcher that has
                // just opened should not look empty for so long.
                let mut dark = 60;
                loop {
                    let mut shown = false;
                    for reel in &reels {
                        let Ok(mut film) = aa_bink::BinkStream::open(reel) else {
                            continue;
                        };
                        let period = 1. / film.fps().clamp(5., 60.);
                        let mut pixels = Vec::new();
                        while let Ok(Some((w, h))) = film.decode_next_video_into(&mut pixels) {
                            let size = [w as usize, h as usize];
                            if pixels.len() != size[0] * size[1] * 4 {
                                break;
                            }
                            if dark > 0 {
                                dark -= 1;
                                let some = pixels.chunks_exact(4).step_by(61);
                                let n = some.len().max(1) as u32;
                                let sum: u32 = some.map(|p| u32::from(p[1])).sum();
                                if sum / n < 48 {
                                    continue;
                                }
                                dark = 0;
                            }
                            let image = ColorImage::from_rgba_unmultiplied(size, &pixels);
                            if tx.send(Shot { image, period }).is_err() {
                                return;
                            }
                            shown = true;
                            if std::mem::take(&mut first) {
                                wake.request_repaint();
                            }
                        }
                    }
                    if !shown {
                        return;
                    }
                }
            })
            .ok()?;
        Some(Self {
            shots,
            picture: None,
            next: Instant::now(),
            seen: 0.,
        })
    }

    /// The picture for now. `running` moves the film on. Gives nothing once
    /// the film turned out unreadable.
    pub fn picture(&mut self, ctx: &egui::Context, running: bool) -> Result<Option<&TextureHandle>, ()> {
        if running || self.picture.is_none() {
            let now = Instant::now();
            if now >= self.next {
                match self.shots.try_recv() {
                    Ok(shot) => {
                        let period = Duration::from_secs_f32(shot.period);
                        // A late picture is followed at the film's own pace.
                        self.next = (self.next + period).max(now - period);
                        match &mut self.picture {
                            Some(t) => t.set(shot.image, TextureOptions::LINEAR),
                            none => {
                                *none = Some(ctx.load_texture("film", shot.image, TextureOptions::LINEAR))
                            }
                        }
                    }
                    Err(TryRecvError::Empty) => {}
                    Err(TryRecvError::Disconnected) => return Err(()),
                }
            }
            let wait = self.next.saturating_duration_since(now);
            ctx.request_repaint_after(wait.max(Duration::from_millis(8)));
        }
        Ok(self.picture.as_ref())
    }

    /// Moves on to a picture worth showing, for screenshots.
    pub fn skip(&mut self, ctx: &egui::Context, pictures: usize) {
        for _ in 0..pictures {
            if let Ok(shot) = self.shots.recv_timeout(Duration::from_secs(3)) {
                self.picture = Some(ctx.load_texture("film", shot.image, TextureOptions::LINEAR));
            }
        }
        self.seen = 1.;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_computer_without_the_films_shows_none() {
        let ctx = egui::Context::default();
        let nowhere = std::env::temp_dir().join("oa-no-films-here");
        assert!(reels(&nowhere).is_empty());
        assert!(Film::open(&ctx, &nowhere).is_none());
    }

    #[test]
    fn an_unreadable_film_ends_instead_of_waiting_for_ever() {
        let root = std::env::temp_dir().join(format!("oa-bad-film-{}", std::process::id()));
        let dir = root.join("reconstruction/assets/original/Video/Video/MainMenu");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("usaintromovie.BIK"), b"not a film").unwrap();
        std::fs::write(dir.join("Other.bik"), b"not ours").unwrap();
        assert_eq!(reels(&root).len(), 1);
        let ctx = egui::Context::default();
        let mut film = Film::open(&ctx, &root).unwrap();
        let since = Instant::now();
        while film.picture(&ctx, true).is_ok() {
            assert!(since.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(5));
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore = "requires AA_GAME_ROOT with the prepared films"]
    fn the_players_films_play_in_turn() {
        let root = PathBuf::from(std::env::var_os("AA_GAME_ROOT").unwrap());
        assert_eq!(reels(&root).len(), 5);
        let ctx = egui::Context::default();
        let mut film = Film::open(&ctx, &root).unwrap();
        film.skip(&ctx, 260);
        let picture = film.picture(&ctx, false).unwrap().unwrap();
        assert_eq!(picture.size(), [512, 384]);
    }
}
