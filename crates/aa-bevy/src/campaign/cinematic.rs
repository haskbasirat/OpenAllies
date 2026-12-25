//! The FullscreenVideoWidget (`UI/Shared/video.tgi`, `0x79D8A0`) of the scripted
//! campaigns: a cinematic mission (`0x641D10`, with the end `0x641400`) and the
//! trigger action play_cutscene (`0x545C60` -> PlayVideo `0x411070`, whose end
//! `SendOrderOnVideoCompletion 0`, `0x60E7A0`, does nothing). The widget is
//! `disconnect_on_completion`, `solo_audio_video_widget` (the other audio groups
//! silent while it plays, `0x79D530` -> `0x747150(7)`) and not repeating.
//!
//! Primary path: streams live `.bik` video AND synchronized audio directly from
//! original game data (extracted `reconstruction/assets/original/` or lazy `.rwd`
//! archive fallback via `preload::resolve_original`) using `aa-bink`, keeping exact
//! source aspect ratio inside a black letterbox/pillarbox backdrop.
//! Secondary fallback: pre-baked flipbook JPEGs + WAV in `assets-cache/video/Campaign`
//! (`research/phase8-ui/bake_campaign_video.py`) when no `.bik` is found.
use crate::audio::mixer::{Mixer, MixerAsset, Pcm};
use crate::ui::front::Front;
use crate::ui::video::{IntroSprite, VideoPlayer};
use aa_bink::{aspect_fit_size, BinkStream};
use bevy::prelude::*;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};

/// The folder of the legacy flipbook bake fallback.
pub fn root() -> Option<PathBuf> {
    crate::ui::find_up("assets-cache/video/Campaign")
}

/// `/Video/Campaign/AlliesIntro.bik` -> `AlliesIntro`.
pub fn stem(path: &str) -> String {
    let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
    file.rsplit_once('.').map_or(file, |(s, _)| s).to_string()
}

/// Search original game data (extracted folders first, then on-demand `.rwd` fallback)
/// for a campaign/metagame/intro `.bik` file matching `name`.
pub fn find_bik(name: &str) -> Option<PathBuf> {
    let recon = crate::ui::reconstruction_root();
    let candidates = [
        ("Video", format!("Video/Campaign/{name}.bik")),
        ("Video_En", format!("Video/MetaGame/{name}.bik")),
        ("Video", format!("Video/MetaGame/{name}.bik")),
        ("Video", format!("Video/Intro/{name}.bik")),
    ];
    for (mount, rel) in candidates {
        if let Some(p) = find_case_insensitive_in_recon(recon.as_deref(), mount, &rel) {
            return Some(p);
        }
        if let Some(p) = crate::preload::resolve_original(recon.as_deref(), mount, &rel) {
            return Some(p);
        }
    }
    None
}

fn find_case_insensitive_in_recon(recon: Option<&Path>, mount: &str, rel: &str) -> Option<PathBuf> {
    let mut cur = recon?.join("assets/original").join(mount);
    for seg in rel.split('/').filter(|s| !s.is_empty()) {
        let direct = cur.join(seg);
        if direct.exists() {
            cur = direct;
            continue;
        }
        let entries = std::fs::read_dir(&cur).ok()?;
        let matched = entries
            .flatten()
            .find(|e| e.file_name().to_str().is_some_and(|s| s.eq_ignore_ascii_case(seg)))?
            .file_name();
        cur.push(matched);
    }
    cur.is_file().then_some(cur)
}

/// Whether the movie can play (live `.bik` preferred, baked flipbook fallback).
pub fn baked(name: &str) -> bool {
    find_bik(name).is_some() || root().and_then(|d| VideoPlayer::once(&d, name)).is_some()
}

struct LiveStream {
    frames: usize,
    fps: f32,
    width: u32,
    height: u32,
    started: f64,
    shown: Option<usize>,
    pending: Option<usize>,
    finished: bool,
    image: Option<(Handle<Image>, [u32; 2])>,
    req: mpsc::Sender<usize>,
    video_rx: Mutex<mpsc::Receiver<(usize, Option<(u32, u32, Vec<u8>)>)>>,
    audio_rx: Mutex<Option<mpsc::Receiver<Option<Pcm>>>>,
    audio_started: bool,
}

impl LiveStream {
    fn open(path: PathBuf) -> Option<Self> {
        let hdr = BinkStream::probe(&path).ok()?;
        let frames = hdr.frame_count as usize;
        let fps = hdr.fps();
        let (width, height) = (hdr.width, hdr.height);
        let has_audio = !hdr.tracks.is_empty();

        let (req_tx, req_rx) = mpsc::channel::<usize>();
        let (vid_tx, vid_rx) = mpsc::channel::<(usize, Option<(u32, u32, Vec<u8>)>)>();
        let (aud_tx, aud_rx) = mpsc::channel::<Option<Pcm>>();

        let audio_path = path.clone();
        if has_audio {
            std::thread::spawn(move || {
                let pcm = BinkStream::open(&audio_path)
                    .ok()
                    .and_then(|mut s| s.decode_audio_track_f32(0).ok())
                    .filter(|a| !a.samples.is_empty())
                    .map(|a| Pcm {
                        samples: a
                            .samples
                            .into_iter()
                            .map(|s| (s.clamp(-1.0, 1.0) * 32767.0) as i16)
                            .collect(),
                        channels: a.channels,
                        rate: a.sample_rate,
                    });
                let _ = aud_tx.send(pcm);
            });
        } else {
            let _ = aud_tx.send(None);
        }

        std::thread::spawn(move || {
            let Ok(mut stream) = BinkStream::open(&path) else {
                return;
            };
            let mut rgba = Vec::new();
            while let Ok(index) = req_rx.recv() {
                let res = stream
                    .decode_frame_at(index, &mut rgba)
                    .ok()
                    .map(|(w, h)| (w, h, rgba.clone()));
                if vid_tx.send((index, res)).is_err() {
                    break;
                }
            }
        });

        Some(Self {
            frames,
            fps,
            width,
            height,
            started: -1.0,
            shown: None,
            pending: None,
            finished: false,
            image: None,
            req: req_tx,
            video_rx: Mutex::new(vid_rx),
            audio_rx: Mutex::new(Some(aud_rx)),
            audio_started: false,
        })
    }

    fn poll_audio(&mut self) -> Option<Option<Pcm>> {
        let mut slot = self.audio_rx.lock().ok()?;
        let rx = slot.as_ref()?;
        match rx.try_recv() {
            Ok(pcm) => {
                *slot = None;
                self.audio_started = true;
                Some(pcm)
            }
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                *slot = None;
                self.audio_started = true;
                Some(None)
            }
        }
    }

    fn frame(&mut self, now: f64, images: &mut Assets<Image>) -> Option<(Handle<Image>, u32, u32)> {
        if self.frames == 0 || self.fps <= 0.0 {
            self.finished = true;
            return None;
        }
        if !self.audio_started {
            return None;
        }
        if self.started < 0.0 {
            self.started = now;
        }
        let mut index = ((now - self.started) * self.fps as f64) as usize;
        if index >= self.frames {
            self.finished = true;
            index = self.frames - 1;
        }
        let received: Vec<_> = self
            .video_rx
            .lock()
            .ok()
            .map(|rx| rx.try_iter().collect())
            .unwrap_or_default();
        for (at, decoded) in received {
            if self.pending == Some(at) {
                self.pending = None;
            }
            let Some((w, h, data)) = decoded else { continue };
            self.width = w;
            self.height = h;
            match &self.image {
                Some((handle, size)) if *size == [w, h] => {
                    if let Some(mut img) = images.get_mut(handle) {
                        img.data = Some(data);
                    }
                }
                _ => {
                    let mut image = crate::ui::tex::make_image(w, h, data, crate::ui::tex::Variant::default(), true);
                    image.sampler = bevy::image::ImageSampler::linear();
                    let handle = images.add(image);
                    self.image = Some((handle, [w, h]));
                }
            }
            self.shown = Some(at);
        }
        if self.shown != Some(index) && self.pending.is_none() && self.req.send(index).is_ok() {
            self.pending = Some(index);
        }
        self.image.as_ref().map(|(h, [w, ht])| (h.clone(), *w, *ht))
    }
}

enum Source {
    Live(LiveStream),
    Baked(VideoPlayer),
}

impl Source {
    fn finished(&self) -> bool {
        match self {
            Self::Live(s) => s.finished,
            Self::Baked(p) => p.finished(),
        }
    }
}

#[derive(Default)]
pub struct Run {
    name: Option<String>,
    source: Option<Source>,
    sprite: Option<Entity>,
    backdrop: Option<Entity>,
    audio: Option<(Entity, Mixer)>,
    started_at: f64,
}

impl Run {
    fn stop(&mut self, commands: &mut Commands) {
        if let Some(e) = self.sprite.take() {
            commands.entity(e).despawn();
        }
        if let Some(e) = self.backdrop.take() {
            commands.entity(e).despawn();
        }
        if let Some((e, m)) = self.audio.take() {
            m.stop(1);
            commands.entity(e).despawn();
        }
        self.source = None;
        self.name = None;
    }
}

/// One frame of the movie asked for by [`crate::campaign::CampaignUi::movie`].
#[allow(clippy::too_many_arguments)]
pub fn play(
    mut front: ResMut<Front>,
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    mut images: ResMut<Assets<Image>>,
    mut mixers: Option<ResMut<Assets<MixerAsset>>>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    mut sprites: Query<&mut Sprite, With<IntroSprite>>,
    mut commands: Commands,
    mut run: Local<Run>,
) {
    let Some(name) = front.campaign.movie.clone() else {
        if run.name.is_some() {
            run.stop(&mut commands);
        }
        return;
    };
    let now = time.elapsed_secs_f64();
    if run.name.as_deref() != Some(name.as_str()) {
        run.stop(&mut commands);
        run.name = Some(name.clone());
        run.started_at = now;

        if let Some(bik_path) = find_bik(&name)
            && let Some(live) = LiveStream::open(bik_path)
        {
            run.source = Some(Source::Live(live));
        } else {
            let player = root().and_then(|d| VideoPlayer::once(&d, &name));
            if player.is_none() {
                warn!("campaign movie {name} not found as .bik or baked flipbook");
            }
            if let (Some(p), Some(mixers)) = (player.as_ref(), mixers.as_deref_mut())
                && let Some(pcm) = p
                    .audio()
                    .and_then(|path| std::fs::read(path).ok())
                    .and_then(|b| crate::audio::mixer::decode_wav(&b).ok())
            {
                let mixer = Mixer::default();
                let handle = mixers.add(MixerAsset { mixer: mixer.clone() });
                let e = commands
                    .spawn((
                        bevy::audio::AudioPlayer::<MixerAsset>(handle),
                        bevy::audio::PlaybackSettings::ONCE,
                    ))
                    .id();
                let gain = front.ui.uvars.get_f32("AudioMainVolume").clamp(0.0, 1.0);
                mixer.start(1, Arc::new(pcm), [gain, gain], 1.0);
                run.audio = Some((e, mixer));
            }
            run.source = player.map(Source::Baked);
        }
    }

    // Start live audio as soon as the worker finishes decoding the track, locking video start time
    // to audio start time for tight A/V sync.
    if let Some(Source::Live(live)) = run.source.as_mut()
        && let Some(maybe_pcm) = live.poll_audio()
        && let (Some(pcm), Some(mixers)) = (maybe_pcm, mixers.as_deref_mut())
    {
        let mixer = Mixer::default();
        let handle = mixers.add(MixerAsset { mixer: mixer.clone() });
        let e = commands
            .spawn((
                bevy::audio::AudioPlayer::<MixerAsset>(handle),
                bevy::audio::PlaybackSettings::ONCE,
            ))
            .id();
        let gain = front.ui.uvars.get_f32("AudioMainVolume").clamp(0.0, 1.0);
        mixer.start(1, Arc::new(pcm), [gain, gain], 1.0);
        run.audio = Some((e, mixer));
    }

    // Allow skipping campaign movies cleanly with Escape / Space / Enter / Left Click.
    let skip_pressed = now - run.started_at >= 0.25
        && (keys.just_pressed(KeyCode::Escape)
            || keys.just_pressed(KeyCode::Space)
            || keys.just_pressed(KeyCode::Enter)
            || keys.just_pressed(KeyCode::NumpadEnter)
            || mouse.just_pressed(MouseButton::Left));
    if skip_pressed {
        run.stop(&mut commands);
        front.campaign.movie = None;
        front.ui.events.push(aa_ui::ui::UiEvent::Command {
            widget: String::new(),
            command: super::CINEMATIC_ENDED.into(),
        });
        return;
    }

    // disconnect_on_completion, then the end's callback
    if run.source.as_ref().is_none_or(Source::finished) {
        run.stop(&mut commands);
        front.campaign.movie = None;
        front.ui.events.push(aa_ui::ui::UiEvent::Command {
            widget: String::new(),
            command: super::CINEMATIC_ENDED.into(),
        });
        return;
    }

    let (frame, src_w, src_h) = match run.source.as_mut() {
        Some(Source::Live(live)) => {
            let Some((h, w, ht)) = live.frame(now, &mut images) else { return };
            (h, w, ht)
        }
        Some(Source::Baked(player)) => {
            let Some(h) = player.frame(now, &mut images) else { return };
            let (w, ht) = images
                .get(&h)
                .map(|i| (i.width(), i.height()))
                .unwrap_or((4, 3));
            (h, w, ht)
        }
        None => return,
    };

    let Ok(window) = windows.single() else { return };
    let view_w = window.physical_width().max(1) as f32;
    let view_h = window.physical_height().max(1) as f32;
    let [fit_w, fit_h] = aspect_fit_size(src_w, src_h, view_w, view_h);
    let size = Vec2::new(fit_w, fit_h);
    let full = Vec2::new(view_w, view_h);

    match run.backdrop.and_then(|e| sprites.get_mut(e).ok()) {
        Some(mut b) => {
            if b.custom_size != Some(full) {
                b.custom_size = Some(full);
            }
        }
        None => {
            let e = commands
                .spawn((
                    Sprite {
                        color: Color::BLACK,
                        custom_size: Some(full),
                        ..default()
                    },
                    Transform::from_xyz(0.0, 0.0, 899.0),
                    bevy::camera::visibility::RenderLayers::layer(crate::ui::render::UI_LAYER),
                    IntroSprite,
                ))
                .id();
            run.backdrop = Some(e);
        }
    }

    match run.sprite.and_then(|e| sprites.get_mut(e).ok()) {
        Some(mut s) => {
            if s.image != frame {
                s.image = frame;
            }
            if s.custom_size != Some(size) {
                s.custom_size = Some(size);
            }
        }
        None => {
            let e = commands
                .spawn((
                    Sprite { image: frame, custom_size: Some(size), ..default() },
                    Transform::from_xyz(0.0, 0.0, 900.0),
                    bevy::camera::visibility::RenderLayers::layer(crate::ui::render::UI_LAYER),
                    IntroSprite,
                ))
                .id();
            run.sprite = Some(e);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn movie_names_are_the_file_stems() {
        assert_eq!(super::stem("/Video/Campaign/AlliesVictory.bik"), "AlliesVictory");
    }

    #[test]
    fn cinematic_preserves_aspect_ratio_on_widescreen() {
        let [w, h] = aa_bink::aspect_fit_size(512, 384, 1600.0, 900.0);
        assert!((w - 1200.0).abs() < 0.01);
        assert!((h - 900.0).abs() < 0.01);
    }

    #[test]
    fn locates_installed_campaign_bik_directly() {
        if crate::ui::reconstruction_root().is_none() {
            return;
        }
        assert!(super::find_bik("AlliesIntro").is_some());
        assert!(super::baked("AlliesIntro"));
    }
}
