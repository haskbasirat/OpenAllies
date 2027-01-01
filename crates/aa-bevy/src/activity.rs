//! Local playtime for the launcher. Each match owns one JSON file, so independent
//! game processes never have to read or update a shared total.
use crate::{
    session::{self, AppState, Battle},
    ui::{
        self,
        front::{Front, Page},
    },
};
use bevy::{prelude::*, window::PrimaryWindow};
use serde::Serialize;
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const CHECKPOINT: Duration = Duration::from_secs(10);

pub struct ActivityPlugin;

impl Plugin for ActivityPlugin {
    fn build(&self, app: &mut App) {
        if automated(|key| std::env::var_os(key).is_some_and(|s| !s.is_empty()))
            || std::env::args_os().any(|arg| arg == "--screenshot")
        {
            return;
        }
        if let Some(profile) = session::own_profile() {
            // ui::quit can exit the process directly, bypassing destructors.
            app.insert_resource(Tracker::new(profile))
                .add_systems(Last, track.before(ui::quit));
        }
    }
}

fn automated(present: impl FnMut(&str) -> bool) -> bool {
    [
        "AA_UI_SCRIPT",
        "AA_BEVY_SCRIPT",
        "AA_BEVY_START",
        "AA_FRAME_PROFILE",
        "AA_BEVY_BENCHMARK",
        "AA_BEVY_FX_BENCH",
        "AA_BEVY_VIEW_TEST",
        "AA_BEVY_SKIRMISH_TEST",
        "AA_BEVY_TERRAIN_CHECK",
        "AA_BEVY_MISSION",
        "AA_QA_FILM_PLAYER",
        "AA_FILM_AUTO",
        "AA_UI_TEST_FILM",
        "AA_LAN_DIGEST",
        "OA_TEST_INSTALL",
    ]
    .into_iter()
    .any(present)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Outside,
    Paused,
    Playing,
}

fn track(
    mut tracker: ResMut<Tracker>,
    clock: Option<Res<session::PresentationClock>>,
    time: Res<Time<Real>>,
    state: Res<State<AppState>>,
    battle: Option<Res<Battle>>,
    front: Option<Res<Front>>,
    quit: Option<Res<ui::Quit>>,
    windows: Query<(), With<PrimaryWindow>>,
) {
    // Loading can still be visible in Battle state. The editor is a menu page.
    let mode = match (battle.as_deref(), front.as_deref()) {
        (Some(b), Some(f))
            if *state.get() == AppState::Battle
                && f.page == Page::Game
                && !b.in_film()
                && !b.observer
                && !windows.is_empty()
                && !quit.as_deref().is_some_and(|q| q.requested) =>
        {
            if b.paused
                || f.options_open()
                || f.ui.message_box.is_some()
                || f.hud.as_ref().is_some_and(|hud| hud.menu_open())
            {
                Mode::Paused
            } else {
                Mode::Playing
            }
        }
        (None, Some(f)) if clock.is_some_and(|c| c.waiting)
            && *state.get() == AppState::Battle && f.page == Page::Game
            && !windows.is_empty() && !quit.is_some_and(|q| q.requested) => {
            if f.options_open() || f.ui.message_box.is_some() || f.hud.as_ref().is_some_and(|hud| hud.menu_open()) {
                Mode::Paused
            } else {
                Mode::Playing
            }
        }
        _ => Mode::Outside,
    };
    tracker.frame(mode, time.delta(), || {
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default()
    });
}

#[derive(Resource)]
struct Tracker {
    directory: PathBuf,
    sequence: u64,
    current: Option<Session>,
}

impl Tracker {
    fn new(profile: PathBuf) -> Self {
        Self {
            directory: profile.join("OpenAlliesActivity"),
            sequence: 0,
            current: None,
        }
    }

    fn frame(&mut self, mode: Mode, delta: Duration, now: impl FnOnce() -> Duration) {
        let playing = mode == Mode::Playing;
        if let Some(session) = &mut self.current {
            if session.clock.advance(playing, delta) {
                session.save(now());
            }
            if mode == Mode::Outside {
                self.current = None;
            }
        } else if playing {
            self.sequence += 1;
            let start = now();
            let file = self.directory.join(format!(
                "{}-{}-{}.json",
                start.as_nanos(),
                std::process::id(),
                self.sequence
            ));
            self.current = Some(Session::start(file, start));
        }
    }
}

#[derive(Default)]
struct Clock {
    playing: bool,
    elapsed: Duration,
    saved: Duration,
}

impl Clock {
    fn advance(&mut self, playing: bool, delta: Duration) -> bool {
        // Real time between frames belongs to the preceding state. Skip long
        // gaps such as suspend/resume, and keep sub-millisecond frame time.
        if self.playing && delta <= CHECKPOINT {
            self.elapsed += delta;
        }
        let save = playing != self.playing || self.elapsed - self.saved >= CHECKPOINT;
        self.playing = playing;
        if save {
            self.saved = self.elapsed;
        }
        save
    }
}

#[derive(Serialize)]
struct Record {
    started_unix: u64,
    last_played_unix: u64,
    played_ms: u64,
}

struct Session {
    started_unix: u64,
    clock: Clock,
    output: Option<mpsc::Sender<Record>>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Session {
    fn start(file: PathBuf, start: Duration) -> Self {
        // A single ordered writer keeps filesystem latency off the frame loop.
        let (output, records) = mpsc::channel();
        let worker = thread::Builder::new().name("playtime".into()).spawn(move || {
            let mut warned = false;
            for record in records {
                if let Err(err) = publish(&file, &record)
                    && !warned
                {
                    warn!("Could not save local playtime: {err}");
                    warned = true;
                }
            }
        });
        let session = Self {
            started_unix: start.as_secs(),
            clock: Clock {
                playing: true,
                ..default()
            },
            output: Some(output),
            worker: worker
                .map_err(|err| warn!("Could not start playtime writer: {err}"))
                .ok(),
        };
        session.save(start);
        session
    }

    fn save(&self, now: Duration) {
        if let Some(output) = &self.output {
            let _ = output.send(Record {
                started_unix: self.started_unix,
                last_played_unix: now.as_secs().max(self.started_unix),
                played_ms: self.clock.elapsed.as_millis() as u64,
            });
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.output.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn publish(file: &Path, record: &Record) -> io::Result<()> {
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder)?;
    }
    let temp = file.with_extension("tmp");
    let bytes = serde_json::to_vec(record)?;
    let mut output = fs::File::create_new(&temp)?;
    let written = output.write_all(&bytes);
    drop(output);
    // Never remove the previous checkpoint before the new one is ready.
    let result = written.and_then(|()| fs::rename(&temp, file));
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qa_runs_are_excluded_but_launcher_preferences_are_not() {
        for key in ["AA_UI_SCRIPT", "AA_BEVY_BENCHMARK", "AA_BEVY_START", "AA_FRAME_PROFILE"] {
            assert!(automated(|name| name == key));
        }
        assert!(!automated(|name| matches!(
            name,
            "OA_PROFILE_DIR" | "AA_BEVY_WINDOW" | "OA_NO_AUTO_UPDATE_CHECK"
        )));
    }

    #[test]
    fn checkpoints_follow_real_time_without_counting_pauses_or_sleep() {
        let mut clock = Clock::default();
        assert!(clock.advance(true, Duration::from_secs(5)));
        for _ in 0..20_000 {
            clock.advance(true, Duration::from_micros(500));
        }
        assert_eq!(clock.saved, CHECKPOINT);
        assert!(!clock.advance(true, Duration::from_secs(600)));
        assert!(clock.advance(false, Duration::from_millis(20)));
        assert!(!clock.advance(false, Duration::from_secs(3)));
        assert!(clock.advance(true, Duration::from_secs(2)));
        assert_eq!(clock.elapsed, CHECKPOINT + Duration::from_millis(20));
    }

    #[test]
    fn each_match_has_one_complete_record_even_with_repeated_checkpoints() {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let profile = std::env::temp_dir().join(format!("oa-activity-{}-{stamp}", std::process::id()));
        let mut tracker = Tracker::new(profile.clone());
        tracker.frame(Mode::Outside, Duration::ZERO, || unreachable!());
        tracker.frame(Mode::Paused, Duration::ZERO, || unreachable!());
        assert!(!profile.exists());
        for _ in 0..2 {
            tracker.frame(Mode::Playing, Duration::from_secs(3), || Duration::from_secs(100));
            tracker.frame(Mode::Playing, CHECKPOINT, || Duration::from_secs(110));
            tracker.frame(Mode::Paused, Duration::from_secs(2), || Duration::from_secs(112));
            tracker.frame(Mode::Playing, Duration::from_secs(5), || Duration::from_secs(117));
            tracker.frame(Mode::Outside, Duration::from_secs(1), || Duration::from_secs(118));
        }
        let files = fs::read_dir(&tracker.directory)
            .unwrap()
            .collect::<io::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(files.len(), 2);
        for file in files {
            let file = file.path();
            assert_eq!(file.extension().unwrap(), "json");
            let record: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
            assert_eq!(
                record,
                serde_json::json!({"started_unix":100, "last_played_unix":118, "played_ms":13000})
            );
            fs::remove_file(file).unwrap();
        }
        fs::remove_dir(tracker.directory).unwrap();
        fs::remove_dir(profile).unwrap();
    }
}
