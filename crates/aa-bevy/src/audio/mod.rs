//! The original sound of the battle. Owner: effects and sound.
//! - `manager`: the original audio manager's rules (categories, volumes,
//!   3-D falloff by range, simultaneous limits, interrupts, voices, random
//!   variants, fades) over `mixer`, a Miles-like software mixer played
//!   through Bevy's audio output.
//! - Sound requests come from the FX system (FXC PLAY_SFX of weapons,
//!   deaths, explosions, movers; see crate::effects) through [`SfxQueue`].
//! - Music: at the first battle frame the local player's nation
//!   `game_music` (Nations/*.tgi, e.g. rus_ambient) plays looping as
//!   4F96D0 -> 747630 does: each repeat draws a random file of its list.
//! - Ambient: map-placed audio doodads (Doodads/Audio) play their
//!   ObjectAnimation PlaySFX at random intervals (RANDOM start_min..max),
//!   and disturbable doodads play when units come within affect_radius
//!   (DisturbableDynamicDoodadComponent, recharge_time_min..max).
//! - Unit responses: a new selection plays the selected organization's View
//!   WhenSelected PlaySFX; a local Move / Attack command its WhenCommanded or
//!   WhenCommandedAggressive (attack moves and attacks).
pub mod manager;
pub mod mixer;

use crate::effects::FxData;
use crate::effects::data::{AmbientDef, Fxc};
use crate::session::{AppState, Battle};
use aa_play::{Command, Unit, World};
use bevy::audio::{AddAudioSource, AudioPlayer, PlaybackSettings};
use bevy::prelude::*;
pub use manager::Place;
use manager::{Camera, Manager, Vars};
use mixer::{Mixer, MixerAsset, Pcm};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};

/// A sound request (FXC PLAY_SFX and the game's own plays).
#[derive(Clone, Debug)]
pub struct Sfx {
    pub ids: String,
    pub place: Place,
    /// The owning kingdom (who_flags).
    pub owner: Option<u32>,
    /// The object whose single voice a VOICE sound takes.
    pub voice: Option<u64>,
    pub looping: bool,
}

/// Sounds requested this frame (consumed by the sound update).
#[derive(Resource, Default)]
pub struct SfxQueue {
    pub play: Vec<Sfx>,
    /// Stop requests: (IDS, place).
    pub stop: Vec<(String, Option<Place>)>,
    /// Native positions of the effects' own sound objects (air transports).
    pub objects: HashMap<u64, Vec3>,
}

/// Organization handles for sound objects (actors use their id).
pub fn org_object(org: u32) -> u64 {
    (1u64 << 32) | org as u64
}

/// Handles of the effects' own moving sound objects (not sim actors).
pub fn effect_object(n: u32) -> u64 {
    (2u64 << 32) | n as u64
}

pub struct SoundPlugin;

impl Plugin for SoundPlugin {
    fn build(&self, app: &mut App) {
        app.add_audio_source::<MixerAsset>()
            .init_resource::<SfxQueue>()
            .init_resource::<VoiceSeen>()
            .init_resource::<CarriedMusic>()
            .add_systems(Startup, start_output)
            .add_systems(OnExit(AppState::Battle), leave_battle)
            .add_systems(
                Update,
                (
                    voices.after(crate::input::battle_input).before(crate::session::step_battle),
                    voices_consumed.after(crate::session::step_battle),
                    update.after(crate::effects::EffectsSet).run_if(in_state(AppState::Battle)),
                    menu_sound.after(crate::ui::front::frame),
                ),
            );
    }
}

/// The sound of the interfaces outside a battle. `interface_music` of an interface
/// (`0x5C0B50`, Interface +0xB0: `UI/Menus/main.tgi` main_title_music) plays when it
/// shows; a NULL keeps what is playing, so the title music goes on through single
/// player, staging and credits, and the game's silent interface ends it. The buttons'
/// `set_sound` and the other UI sounds come through [`SfxQueue`].
///
/// The game's music is LOCAL, so the world's end (0x43E400 -> 0x7459F0) leaves it playing,
/// and `victory_music` and `defeat_music` are `null` (0x747630 of NULL does nothing;
/// `win_interface_music` and `loss_interface_music` are defined but no data or code names
/// them): it goes on behind the score, the debriefing, staging and the chooser until the
/// title music replaces it, or the next game's. Compare against the original (labelled
/// rendition): the music is another manager's here, so it starts its track again ([`CarriedMusic`]).
#[derive(Resource)]
struct MenuSound {
    manager: Manager,
    files: Files,
    music: bool,
    /// What plays is the last game's music.
    carried: bool,
}

/// The music of the game that ended, for [`menu_sound`].
#[derive(Resource, Default)]
struct CarriedMusic(Option<String>);

struct NoWorld;
impl manager::World for NoWorld {
    fn object_position(&self, _object: u64) -> Option<Vec3> {
        None
    }
    fn relation(&self, _kingdom: Option<u32>) -> Option<u32> {
        None
    }
}

static MENU_DEFS: std::sync::OnceLock<Option<Arc<std::collections::BTreeMap<String, crate::effects::data::AudioDef>>>> = std::sync::OnceLock::new();

/// The user's volumes as the options dialog leaves them (with live slider preview).
fn user_volumes(front: &crate::ui::front::Front, manager: &mut Manager) {
    if let Some([main, d2, d3, speech, music]) = front.volume_preview {
        manager.set_user_volumes(main, d2, d3, speech, music);
    } else {
        let v = &front.ui.uvars;
        manager.set_user_volumes(
            v.get_f32("AudioMainVolume"),
            v.get_f32("Audio2DVolume"),
            v.get_f32("Audio3DVolume"),
            v.get_f32("AudioSpeechVolume"),
            v.get_f32("AudioMusicVolume"),
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn menu_sound(
    mut commands: Commands,
    time: Res<Time>,
    state: Res<State<AppState>>,
    front: Option<Res<crate::ui::front::Front>>,
    output: Option<Res<Output>>,
    menu: Option<ResMut<MenuSound>>,
    mut queue: ResMut<SfxQueue>,
    mut started: Local<bool>,
    mut carried: ResMut<CarriedMusic>,
) {
    use crate::ui::front::Page;
    let Some(front) = front else { return };
    let in_battle = *state.get() == AppState::Battle;
    let Some(mut menu) = menu else {
        if in_battle {
            return;
        }
        let Some(reconstruction) = crate::effects::reconstruction_root() else { return };
        if !*started {
            *started = true;
            crate::preload::sounds_request(reconstruction.clone());
            let install = reconstruction.parent().map(std::path::Path::to_path_buf).unwrap_or_default();
            std::thread::spawn(move || {
                let defs = crate::effects::data::load_audio(&install).map_err(|e| warn!("sound: the menus' definitions: {e:#}")).ok();
                let _ = MENU_DEFS.set(defs.map(Arc::new));
            });
        }
        let (Some(bank), Some(Some(defs)), Some(output)) = (crate::preload::sounds_ready(), MENU_DEFS.get(), output) else {
            queue.play.clear();
            return;
        };
        let manager = Manager::new(bank.vars.clone(), defs.clone(), output.0.clone());
        commands.insert_resource(MenuSound { manager, files: Files::new(&reconstruction, Some(bank)), music: false, carried: false });
        return;
    };
    let menu = &mut *menu;
    let world = NoWorld;
    menu.files.poll();
    user_volumes(&front, &mut menu.manager);
    // the loading page has no music of its own: the game's first tick replaces what plays (4F96D0)
    let music = front.page != Page::Game;
    if menu.music && (!music || (menu.carried && front.page == Page::MainMenu)) {
        menu.manager.stop_all();
        menu.music = false;
        menu.carried = false;
    }
    if music && !menu.music && !in_battle && front.page != Page::MainMenu
        && let Some(ids) = carried.0.take()
    {
        menu.music = true;
        menu.carried = true;
        menu.manager.play(&ids, Place::Global, None, None, true, &world);
    }
    if music && !menu.music && front.page == Page::MainMenu {
        menu.music = true;
        let id = menu.manager.play("main_title_music", Place::Global, None, None, true, &world);
        info!("sound: interface music main_title_music, {id:?}");
    }
    if !in_battle {
        for s in std::mem::take(&mut queue.play) {
            menu.manager.play(&s.ids, s.place, s.owner, s.voice, s.looping, &world);
        }
        queue.stop.clear();
    }
    menu.manager.update(time.elapsed_secs_f64(), None, &mut menu.files, &world);
    for m in menu.manager.missing.drain(..) {
        warn!("sound: {m}");
    }
}

#[derive(Resource, Clone)]
struct Output(Mixer);

fn start_output(mut commands: Commands, mut assets: ResMut<Assets<MixerAsset>>) {
    let mixer = Mixer::default();
    let handle = assets.add(MixerAsset { mixer: mixer.clone() });
    commands.spawn((AudioPlayer::<MixerAsset>(handle), PlaybackSettings::ONCE));
    commands.insert_resource(Output(mixer));
}

/// The battle-independent sound data, loaded once per run on a preload
/// thread (crate::preload::sounds): the audio variables, the files of the
/// sound folders by lower-case relative path, and every WAV decoded.
pub struct SoundBank {
    vars: Vars,
    files: HashMap<String, PathBuf>,
    pcm: HashMap<String, Arc<Pcm>>,
}

impl SoundBank {
    pub fn load(reconstruction: &std::path::Path) -> anyhow::Result<Self> {
        use rayon::prelude::*;
        let vars = read_vars(reconstruction);
        let base = reconstruction.join("assets/original");
        let mut files = HashMap::new();
        for root in [base.join("Data"), base.join("Music"), base.join("Speech")] {
            let mut stack = vec![root.clone()];
            while let Some(dir) = stack.pop() {
                let Ok(entries) = std::fs::read_dir(&dir) else { continue };
                for e in entries.flatten() {
                    let path = e.path();
                    if path.is_dir() {
                        stack.push(path);
                    } else if let Ok(rel) = path.strip_prefix(&root) {
                        let key = rel.to_string_lossy().replace('\\', "/").to_ascii_lowercase();
                        if key.ends_with(".wav") || key.ends_with(".mp3") {
                            files.entry(key).or_insert(path);
                        }
                    }
                }
            }
        }
        let wavs: Vec<(&String, &PathBuf)> = files.iter().filter(|(k, _)| k.ends_with(".wav")).collect();
        let pcm: HashMap<String, Arc<Pcm>> = wavs.par_iter().filter_map(|(k, p)| std::fs::read(p).ok().and_then(|b| mixer::decode_wav(&b).ok()).map(|x| ((*k).clone(), Arc::new(x)))).collect();
        Ok(Self { vars, files, pcm })
    }
}

/// Sound files below the original Audio mount (Data.rwd, Music.rwd and
/// Speech.rwd all mount over `Audio/`; here their extracted folders).
struct Files {
    roots: Vec<PathBuf>,
    bank: Option<Arc<SoundBank>>,
    pcm: HashMap<String, Option<Arc<Pcm>>>,
    streams: HashMap<String, Option<Arc<Pcm>>>,
    pending: HashMap<String, ()>,
    tx: mpsc::Sender<(String, Option<Arc<Pcm>>)>,
    rx: Mutex<mpsc::Receiver<(String, Option<Arc<Pcm>>)>>,
}

impl Files {
    fn new(reconstruction: &std::path::Path, bank: Option<Arc<SoundBank>>) -> Self {
        let base = reconstruction.join("assets/original");
        let (tx, rx) = mpsc::channel();
        Self {
            roots: vec![base.join("Data"), base.join("Music"), base.join("Speech")],
            bank,
            pcm: HashMap::new(),
            streams: HashMap::new(),
            pending: HashMap::new(),
            tx,
            rx: Mutex::new(rx),
        }
    }
    fn locate(&self, path: &str) -> Option<PathBuf> {
        let find = |name: &str| self.own(name).or_else(|| {
            if let Some(bank) = &self.bank {
                return bank.files.get(&name.replace('\\', "/").to_ascii_lowercase()).cloned();
            }
            self.roots.iter().find_map(|r| crate::effects::bones::find_file(r, name))
        });
        // music_aa.tgi spells these two entries "Fall", while the installed
        // music archive uses "Falls". Always honor an exact (including mod)
        // match before resolving the stock catalogue's alternate spelling.
        find(path).or_else(|| match path.replace('\\', "/").to_ascii_lowercase().as_str() {
            "audio/music/cinematicaxismoscowfall.mp3" => find("Audio/Music/CinematicAxisMoscowFalls.mp3"),
            "audio/music/cinematicaxislondonfall.mp3" => find("Audio/Music/CinematicAxisLondonFalls.mp3"),
            _ => None,
        })
    }
    /// The sound as the battle's data folder holds it (`bones::folder`).
    fn own(&self, path: &str) -> Option<PathBuf> {
        let folder = crate::effects::bones::folder()?;
        crate::effects::bones::find_in(&folder, path)
    }
    fn poll(&mut self) {
        let done: Vec<_> = self.rx.lock().map(|rx| rx.try_iter().collect()).unwrap_or_default();
        for (path, pcm) in done {
            self.pending.remove(&path);
            self.streams.insert(path, pcm);
        }
    }
}

#[test]
fn original_music_list_resolves_both_cinematic_spellings() {
    let mut bank = SoundBank { vars: Vars::default(), files: HashMap::new(), pcm: HashMap::new() };
    for city in ["London", "Moscow"] {
        let name = format!("Audio/Music/CinematicAxis{city}Falls.mp3");
        bank.files.insert(name.to_ascii_lowercase(), PathBuf::from(name));
    }
    let mut files = Files::new(std::path::Path::new(""), Some(Arc::new(bank)));
    for city in ["London", "Moscow"] {
        let request = format!("Audio/Music/CinematicAxis{city}Fall.mp3");
        let installed = PathBuf::from(format!("Audio/Music/CinematicAxis{city}Falls.mp3"));
        assert_eq!(files.locate(&request), Some(installed));
    }
    let exact = "audio/music/cinematicaxislondonfall.mp3";
    Arc::get_mut(files.bank.as_mut().unwrap()).unwrap().files.insert(exact.into(), "custom.mp3".into());
    assert_eq!(files.locate(exact), Some("custom.mp3".into()));
    assert!(files.locate("Audio/Music/UnknownFall.mp3").is_none());
}

impl manager::Files for Files {
    fn pcm(&mut self, path: &str) -> Option<Arc<Pcm>> {
        let key = path.to_ascii_lowercase();
        if let Some(p) = self.pcm.get(&key) {
            return p.clone();
        }
        if self.own(path).is_none()
            && let Some(p) = self.bank.as_ref().and_then(|b| b.pcm.get(&key.replace('\\', "/")))
        {
            self.pcm.insert(key, Some(p.clone()));
            return Some(p.clone());
        }
        let pcm = self.locate(path).and_then(|f| std::fs::read(f).ok()).and_then(|b| mixer::decode_wav(&b).ok()).map(Arc::new);
        self.pcm.insert(key, pcm.clone());
        pcm
    }
    fn stream(&mut self, path: &str) -> Option<Option<Arc<Pcm>>> {
        let key = path.to_ascii_lowercase();
        if let Some(p) = self.streams.get(&key) {
            return p.clone().map(Some);
        }
        if !self.pending.contains_key(&key) {
            let Some(file) = self.locate(path) else {
                self.streams.insert(key, None);
                return None;
            };
            self.pending.insert(key.clone(), ());
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let pcm = std::fs::read(&file).ok().and_then(|b| mixer::decode_mp3(b).ok()).map(Arc::new);
                let _ = tx.send((key, pcm));
            });
        }
        Some(None)
    }
}

struct Emitter {
    pos: Vec3,
    def: AmbientDef,
    next_random: f32,
    next_check: f32,
    ready_at: f32,
}

#[derive(Resource)]
struct Sound {
    manager: Manager,
    files: Files,
    emitters: Vec<Emitter>,
    /// Spatial buckets of the emitters that react to units (8 m cells).
    disturbable: HashMap<(i32, i32), Vec<usize>>,
    music_started: bool,
    /// The game's music (4F96D0).
    music: Option<String>,
    capturing: bool,
    time: f32,
    rng: u32,
}

impl Sound {
    fn unit(&mut self) -> f32 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng = x;
        (x >> 8) as f32 / (1u32 << 24) as f32
    }
}

/// The manager's world reads over the battle.
struct BattleWorld<'a> {
    world: &'a World,
    local: u32,
    viewer: Option<u32>,
    objects: HashMap<u64, Vec3>,
}

impl manager::World for BattleWorld<'_> {
    fn object_position(&self, object: u64) -> Option<Vec3> {
        if object >> 32 == 2 {
            return self.objects.get(&object).copied();
        }
        if object >> 32 == 1 {
            let org = self.world.orgs.get((object & 0xffff_ffff) as usize).filter(|o| o.alive)?;
            let member = org.members.iter().find_map(|m| self.world.actor(*m).filter(|a| a.alive && !a.removed))?;
            return Some(member.pos);
        }
        self.world.actor(object as u32).filter(|a| a.alive && !a.removed).map(|a| a.pos)
    }
    fn relation(&self, kingdom: Option<u32>) -> Option<u32> {
        let k = kingdom?;
        Some(aa_play::setup::relation(self.world, Some(self.local), Some(k)) as u32)
    }
    fn fog_audible(&self, pos: Vec3) -> bool {
        aa_play::fog::point_view(self.world, self.viewer, pos.truncate()) == aa_play::fog::TileView::Visible
    }
}

fn read_vars(reconstruction: &std::path::Path) -> Vars {
    let mut texts = Vec::new();
    let overlay = reconstruction.join("native-game/runtime-expanded-v14/Data");
    let data = reconstruction.join("assets/original/Data");
    for name in ["UVars.tgi", "UVars_AA.tgi", "AVars.tgi", "AVars_AA.tgi"] {
        let bytes = std::fs::read(overlay.join(name)).or_else(|_| std::fs::read(data.join(name)));
        if let Ok(b) = bytes {
            texts.push(String::from_utf8_lossy(&b).into_owned());
        }
    }
    Vars::read(&texts)
}

fn leave_battle(mut commands: Commands, sound: Option<ResMut<Sound>>, mut queue: ResMut<SfxQueue>, mut carried: ResMut<CarriedMusic>) {
    if let Some(mut s) = sound {
        s.manager.stop_all();
        carried.0 = s.music.take();
    }
    queue.objects.clear();
    commands.remove_resource::<Sound>();
}

/// The FXC PLAY_SFX entries of a View list as requests.
fn list_sfx(list: &[Fxc], place: Place, owner: Option<u32>, voice: Option<u64>, out: &mut Vec<Sfx>) {
    for f in list.iter().filter(|f| f.kind == "PLAY_SFX" && f.frequency > 0) {
        out.push(Sfx { ids: f.ids.clone(), place, owner, voice, looping: f.looping });
    }
}

#[derive(Default)]
struct VoiceState {
    selection: Vec<Unit>,
}

/// How many of `Battle::pending` the voices have seen (reset after the
/// tick that consumed them).
#[derive(Resource, Default)]
struct VoiceSeen(usize);

/// Unit responses to selection and to the player's commands.
fn voices(battle: Option<Res<Battle>>, data: Option<Res<FxData>>, front: Option<Res<crate::ui::front::Front>>, mut queue: ResMut<SfxQueue>, mut state: Local<VoiceState>, mut seen: ResMut<VoiceSeen>) {
    let (Some(battle), Some(data)) = (battle, data) else { return };
    if front.as_deref().is_some_and(|f| !f.ui.uvars.get_bool("UnitAcknowledgement")) {
        state.selection = battle.selection.clone();
        seen.0 = battle.pending.len();
        return;
    }
    let world = &battle.world;
    let unit_fx = |u: &Unit| -> Option<(&crate::effects::data::ActorFx, Place, Option<u32>)> {
        match *u {
            Unit::Org(o) => {
                let org = world.orgs.get(o as usize)?;
                let def = world.data.def(org.def);
                Some((data.0.actors.get(&def.id.to_ascii_lowercase())?, Place::Object(org_object(o)), Some(org.kingdom)))
            }
            Unit::Actor(a) => {
                let actor = world.actor(a)?;
                let def = world.data.def(actor.def);
                Some((data.0.actors.get(&def.id.to_ascii_lowercase())?, Place::Object(a as u64), actor.kingdom))
            }
        }
    };
    if battle.selection != state.selection {
        let new = !battle.selection.is_empty() && battle.selection.iter().any(|u| !state.selection.contains(u));
        state.selection = battle.selection.clone();
        if new
            && let Some((fx, place, owner)) = battle.selection.first().and_then(unit_fx)
        {
            let voice = match place {
                Place::Object(o) => Some(o),
                _ => None,
            };
            list_sfx(&fx.selected, place, owner, voice, &mut queue.play);
            // Corps HQ general selection callouts: `AABuildingPackableCorpHQ` fires
            // `PLAY_OBJECT_ANIMATION` (`talk1`) which plays `<nation>_<general>_select`
            // from the kingdom's general portrait definition.
            if let Some(k) = owner
                && k == battle.local
                && fx.selected.iter().any(|f| f.kind == "PLAY_OBJECT_ANIMATION" && f.frequency > 0)
                && let Some(general) = aa_play::special_ops::general(world, k)
                && let Some(portrait_id) = general.portrait.as_deref()
                && let Some(amb) = data.0.ambient.get(&portrait_id.to_ascii_lowercase())
            {
                for ids in &amb.sounds {
                    queue.play.push(Sfx { ids: ids.clone(), place: Place::Global, owner, voice, looping: false });
                }
            }
        }
    }
    if battle.pending.len() < seen.0 {
        seen.0 = 0;
    }
    for c in &battle.pending[seen.0..] {
        let (kingdom, first_unit, aggressive): (u32, Option<Unit>, bool) = match c {
            Command::Move { kingdom, units, attack_move, .. } => (*kingdom, units.first().copied(), *attack_move),
            Command::Attack { kingdom, units, .. } => (*kingdom, units.first().copied(), true),
            Command::Bombard { kingdom, units, .. } => (*kingdom, units.first().copied(), true),
            Command::AirAttack { kingdom, building, .. } => (*kingdom, Some(Unit::Actor(*building)), true),
            Command::AirRecon { kingdom, building, .. } => (*kingdom, Some(Unit::Actor(*building)), false),
            Command::Deploy { kingdom, truck, .. } => (*kingdom, Some(Unit::Actor(*truck)), false),
            Command::Pack { kingdom, building } => (*kingdom, Some(Unit::Actor(*building)), false),
            Command::Construct { kingdom, units, .. } | Command::Repair { kingdom, units, .. } | Command::Follow { kingdom, units, .. } | Command::Order { kingdom, units, .. } => (*kingdom, units.first().copied(), false),
            // 0x61EEF0: the attack voice when the target is hostile (vt+0x140),
            // else the move voice; the voice of the selection's 0x436600 object
            Command::Hot { kingdom, units, target, .. } => {
                let hostile = target.and_then(|t| match t {
                    Unit::Org(o) => world.orgs.get(o as usize).map(|o| o.kingdom),
                    Unit::Actor(a) => world.actor(a).and_then(|a| a.kingdom),
                });
                (*kingdom, units.first().copied(), aa_play::setup::relation(world, Some(*kingdom), hostile) == aa_play::books::ENEMY && target.is_some())
            }
            _ => continue,
        };
        if kingdom != battle.local {
            continue;
        }
        if let Some((fx, place, owner)) = first_unit.as_ref().and_then(unit_fx) {
            let voice = match place {
                Place::Object(o) => Some(o),
                _ => None,
            };
            let list = if aggressive { &fx.commanded_aggressive } else { &fx.commanded };
            list_sfx(list, place, owner, voice, &mut queue.play);
        }
    }
    seen.0 = battle.pending.len();
}

/// After the tick that consumed the pending commands.
fn voices_consumed(battle: Option<Res<Battle>>, mut seen: ResMut<VoiceSeen>) {
    seen.0 = battle.map_or(0, |b| b.pending.len());
}

#[allow(clippy::too_many_arguments)]
fn update(
    mut commands: Commands,
    time: Res<Time>,
    battle: Option<Res<Battle>>,
    data: Option<Res<FxData>>,
    output: Option<Res<Output>>,
    sound: Option<ResMut<Sound>>,
    mut queue: ResMut<SfxQueue>,
    cameras: Query<&crate::camera::NativeCamera>,
    front: Res<crate::ui::front::Front>,
) {
    let (Some(battle), Some(data), Some(output)) = (battle, data, output) else {
        queue.play.clear();
        queue.stop.clear();
        return;
    };
    let Some(mut sound) = sound else {
        let Some(reconstruction) = crate::effects::reconstruction_root() else { return };
        // The preloaded sound data (variables, file index, decoded WAVs);
        // if its job is still running, wait for it without blocking.
        let Some(bank) = crate::preload::sounds_ready() else {
            crate::preload::sounds_request(reconstruction);
            queue.play.clear();
            queue.stop.clear();
            return;
        };
        let started = std::time::Instant::now();
        let vars = bank.vars.clone();
        let defs = Arc::new(data.0.audio.clone());
        let manager = Manager::new(vars, defs, output.0.clone());
        let mut s = Sound { manager, files: Files::new(&reconstruction, Some(bank)), emitters: Vec::new(), disturbable: HashMap::new(), music_started: false, music: None, capturing: false, time: 0.0, rng: 0x2545_F491 };
        // Map-placed audio doodads.
        for p in &battle.world.map.placed {
            if let Some(def) = data.0.ambient.get(&p.thing_id.to_ascii_lowercase()) {
                if def.start[1] <= 0.0 && def.disturb_radius <= 0.0 {
                    continue;
                }
                let first = if def.start[1] > 0.0 { def.start[0] + (def.start[1] - def.start[0]) * s.unit() } else { f32::INFINITY };
                let i = s.emitters.len();
                if def.disturb_radius > 0.0 {
                    s.disturbable.entry(((p.position[0] / 8.0).floor() as i32, (p.position[1] / 8.0).floor() as i32)).or_default().push(i);
                }
                s.emitters.push(Emitter { pos: Vec3::from(p.position), def: def.clone(), next_random: first, next_check: 0.0, ready_at: 0.0 });
            }
        }
        info!("sound: {} definitions, {} ambient emitters, set up in {:.1} ms", data.0.audio.len(), s.emitters.len(), started.elapsed().as_secs_f32() * 1000.0);
        commands.insert_resource(s);
        return;
    };
    let sound = &mut *sound;
    let world = &battle.world;
    let bw = BattleWorld { world, local: battle.local, viewer: battle.view_kingdom(), objects: queue.objects.clone() };
    sound.files.poll();
    user_volumes(&front, &mut sound.manager);
    // 4F96D0 first-tick music: the local player's nation game_music, looping.
    if !sound.music_started {
        sound.music_started = true;
        let nation = world.kingdoms.get(battle.local as usize).map(|k| k.nation.to_ascii_lowercase());
        let music = nation.as_ref().and_then(|n| data.0.nation_music.get(n.trim_start_matches("nation_")).cloned());
        if let Some(ids) = music {
            sound.manager.play(&ids, Place::Global, Some(battle.local), None, true, &bw);
            sound.music = Some(ids);
        }
    }
    // Switch to win_interface_music / loss_interface_music when the battle finishes.
    if let Some(winner_team) = world.winner {
        let local_team = world.kingdoms.get(battle.local as usize).map(|k| k.team);
        let want_music = if local_team == Some(winner_team) { "win_interface_music" } else { "loss_interface_music" };
        if sound.music.as_deref() != Some(want_music) {
            if let Some(prev) = sound.music.take() {
                sound.manager.stop_ids(&prev, None);
            }
            sound.manager.play(want_music, Place::Global, Some(battle.local), None, true, &bw);
            sound.music = Some(want_music.to_string());
        }
    }
    let dt = if battle.paused { 0.0 } else { time.delta_secs() * battle.speed };
    sound.time += dt;
    let now = sound.time;
    // Ambient doodads.
    let mut ambient = Vec::new();
    for i in 0..sound.emitters.len() {
        if now >= sound.emitters[i].next_random {
            let (lo, hi) = (sound.emitters[i].def.start[0], sound.emitters[i].def.start[1]);
            let u = sound.unit();
            let e = &mut sound.emitters[i];
            e.next_random = now + lo + (hi - lo) * u;
            for s in &e.def.sounds {
                ambient.push(Sfx { ids: s.clone(), place: Place::Location(e.pos), owner: None, voice: None, looping: false });
            }
        }
    }
    // Disturbable doodads: units within affect_radius, every update_time.
    if !sound.disturbable.is_empty() {
        let mut near: Vec<usize> = Vec::new();
        for a in world.actors.iter().filter(|a| a.alive && !a.removed && a.kingdom.is_some()) {
            let (cx, cy) = ((a.pos.x / 8.0).floor() as i32, (a.pos.y / 8.0).floor() as i32);
            for dx in -1..=1 {
                for dy in -1..=1 {
                    if let Some(list) = sound.disturbable.get(&(cx + dx, cy + dy)) {
                        for &i in list {
                            let e = &sound.emitters[i];
                            if now >= e.next_check && e.pos.truncate().distance(a.pos.truncate()) <= e.def.disturb_radius {
                                near.push(i);
                            }
                        }
                    }
                }
            }
        }
        near.sort_unstable();
        near.dedup();
        for i in near {
            let u = sound.unit();
            let e = &mut sound.emitters[i];
            e.next_check = now + e.def.disturb_update.max(0.1);
            if now >= e.ready_at {
                let (lo, hi) = (e.def.disturb_recharge[0], e.def.disturb_recharge[1]);
                e.ready_at = now + lo + (hi - lo) * u;
                // The Disturbable action plays the object animation once.
                if let Some(s) = e.def.sounds.first() {
                    ambient.push(Sfx { ids: s.clone(), place: Place::Location(e.pos), owner: None, voice: None, looping: false });
                }
            }
        }
    }
    let camera = cameras.iter().next().map(|c| Camera { center: c.target, eye: c.eye(), zoom: c.zoom });
    sound.manager.set_paused(battle.paused);
    for (ids, place) in queue.stop.drain(..) {
        sound.manager.stop_ids(&ids, place);
    }
    let requests: Vec<Sfx> = queue.play.drain(..).chain(ambient).collect();
    // 7474F0 queues; the update (747A80) starts them this frame.
    let started = std::time::Instant::now();
    for r in requests {
        sound.manager.play(&r.ids, r.place, r.owner, r.voice, r.looping, &bw);
    }
    let real = time.elapsed_secs_f64();
    sound.manager.update(real, camera, &mut sound.files, &bw);
    let micros = started.elapsed().as_secs_f32() * 1e6;
    if std::env::var_os("AA_BEVY_FX_STATS").is_some() && (real % 2.0) < time.delta_secs_f64() {
        info!("sound stats: {} playing, update {:.0} us", sound.manager.playing_count(), micros);
    }
    for m in sound.manager.missing.drain(..) {
        warn!("sound: {m}");
    }
    if let Some(log) = sound.manager.log.as_mut() {
        for l in log.drain(..) {
            info!("sound: {l}");
        }
    }
    // AA_BEVY_SOUND_WAV=file: the first 30 s of the mix (verification).
    if let Some(path) = std::env::var_os("AA_BEVY_SOUND_WAV") {
        if !sound.capturing {
            sound.capturing = true;
            output.0.start_capture(30.0);
        } else if let Some(samples) = output.0.take_capture() {
            let peak = samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            let rms = (samples.iter().map(|s| s * s).sum::<f32>() / samples.len().max(1) as f32).sqrt();
            let clipped = samples.iter().filter(|s| s.abs() >= 0.999).count();
            info!("sound: captured {} s, peak {peak:.3}, rms {rms:.4}, {clipped} clipped samples", samples.len() / 2 / mixer::OUTPUT_RATE as usize);
            let _ = std::fs::write(path, mixer::wav_bytes(&samples));
        }
    }
}
