//! Scripted runs for verification: `AA_UI_SCRIPT=<file.json>` plays a list
//! of steps through the same input path as the mouse and keyboard, and
//! saves screenshots.
//!
//! Steps (one key each): `{"wait": seconds}`, `{"shot": "out.png"}`,
//! `{"click": "<widget path below Root>"}`, `{"rclick": "<path>"}`,
//! `{"move": "<path>"}`, `{"click_at": [fx, fy]}` / `{"rclick_at": [fx, fy]}`
//! (fractions of the window), `{"drag": [fx0, fy0, fx1, fy1]}`,
//! `{"press_at": [fx, fy]}` / `{"release_at": [fx, fy]}` (only the left
//! press / release there), `{"key": "Escape"}` (a KeyCode name),
//! `{"hold_key": "KeyW", "for": seconds}` (kept down so long, for the camera),
//! `{"text": "abc"}`,
//! `{"until_state": "Battle"}` (wait for an AppState, 120 s at most),
//! `{"until_lan_ready": 1}` (wait for this many remote players to be ready),
//! `{"until_box": seconds}` (wait for a message box, the end of a film),
//! `{"until_tick": n}` (wait for the world's tick n, 600 s at most),
//! `{"look_at": "enemy"}` (camera to the enemy unit nearest the own HQ),
//! `{"click_actor": kind}` / `{"rclick_actor": kind}` / `{"dclick_actor": kind}`
//! (kind "enemy", "enemy_building", "own_unit", "own_building", "own_truck",
//! "own_hq", "own_corps", "city_center", "own_banner",
//! "enemy_banner": the on-screen actor / organization banner of that
//! kind nearest the window centre, clicked where it is drawn, or at
//! `"offset": [dx, dy]` window fractions from there),
//! `{"dclick_at": [fx, fy]}` (double click), `{"zoom": z}` (camera zoom,
//! battle only), `{"exit": true}`; `{"move_at": [fx, fy]}` /
//! `{"move_actor": kind}` move the pointer there without a click
//! (appended by the combat owner); `{"spawn_org": "<Thing IDS>"}` creates
//! an own organization beside the own HQ (`"offset": [dx, dy]` metres), a
//! verification aid for the HUD's order buttons (`{"spawn_actor": ...}` the
//! same for a single actor, a truck); `{"tint_actions": [r, g,
//! b]}` (or null) draws every action button tinted, a verification aid for
//! texture effect modes 2 and 3; `{"stats": "label"}` logs each kingdom's
//! counts and the selection's orders. Add `"scene": true` for camera and actor
//! positions and `"scenery": true` for the on-screen scenery in that scene.
//! For following a mission's script (`"limit"`
//! seconds at most, 300 by default): `{"until_listen": "<UI command>"}` waits until
//! the script listens to that command, `{"until_trigger": "<name prefix>", "on": false}`
//! until that trigger is on or off (off by default); the actor kind `slot:<GTID slot>`
//! is the map's thing of that low word, `name:<name>` the map's named thing, `def:<IDS>`
//! the actors of that definition or of an organization of it; `{"click_command": "<UI command>"}` clicks the
//! action button that shows that command, or logs that none does;
//! `{"rclick_world": [x, y]}` / `{"click_world": [x, y]}` / `{"move_world": [x, y]}` /
//! `{"look_at_point": [x, y]}` take a native ground point; `{"destroy": "enemy"}` kills
//! every hostile actor by the real death path, for the end of a battle. `"track": true` on
//! `click_actor` keeps the pointer on the actor until the click is done, as a hand follows
//! it while the camera moves.
use super::front::PointerInput;
use crate::session::AppState;
use bevy::prelude::*;
use bevy::render::view::screenshot::{Screenshot, save_to_disk};
use serde_json::Value;

#[derive(Resource)]
pub struct Script {
    steps: Vec<Value>,
    at: usize,
    phase: u32,
    timer: f32,
    frames: u32,
    pointer: Option<Vec2>,
    size: Vec2,
    /// What the front end was given in the last frame, for [`mouse`].
    hand: Option<PointerInput>,
    /// The key a `hold_key` step keeps down, for [`mouse`].
    held_key: Option<KeyCode>,
    /// The kingdoms whose first shot was logged.
    fired: Vec<aa_play::KingdomId>,
    /// Frames and their longest time since the last stats line, for its frame rate.
    since_stats: (u32, f32, f32),
}

impl Script {
    pub(crate) fn count_presentation_frame(&mut self, delta: f32) {
        self.since_stats.0 += 1;
        self.since_stats.1 += delta;
        self.since_stats.2 = self.since_stats.2.max(delta);
    }

    pub fn from_env() -> Option<Self> {
        let path = std::env::var_os("AA_UI_SCRIPT")?;
        let text = std::fs::read_to_string(&path).map_err(|e| error!("AA_UI_SCRIPT {:?}: {e}", path)).ok()?;
        let steps: Vec<Value> = serde_json::from_str(&text).map_err(|e| error!("AA_UI_SCRIPT: {e}")).ok()?;
        Some(Self { steps, at: 0, phase: 0, timer: 0.0, frames: 0, pointer: None, size: Vec2::ONE, hand: None, held_key: None, fired: Vec::new(), since_stats: (0, 0.0, 0.0) })
    }

    fn step(&self) -> Option<&Value> {
        self.steps.get(self.at)
    }

    fn next(&mut self) {
        self.at += 1;
        self.phase = 0;
        self.timer = 0.0;
        self.frames = 0;
    }

    fn frac(&self, v: &Value, i: usize) -> f32 {
        v.get(i).and_then(|x| x.as_f64()).unwrap_or(0.5) as f32
    }

    /// Pointer / key injection for the front end's frame. A scripted run reads
    /// only its script: the player's own mouse stays out of it.
    pub fn inject(&mut self, ui: &mut aa_ui::ui::Ui, input: &mut PointerInput, typed: &mut Vec<(KeyCode, Option<String>)>) {
        *input = PointerInput::default();
        self.steer(ui, input, typed);
        self.hand = Some(input.clone());
    }

    fn steer(&mut self, ui: &mut aa_ui::ui::Ui, input: &mut PointerInput, typed: &mut Vec<(KeyCode, Option<String>)>) {
        if let Some(p) = self.pointer {
            input.pos = Some(p);
        }
        let Some(step) = self.step().cloned() else { return };
        // {"select": ["<list box path>", "<entry text>"]}: select an entry as
        // a click on it does (list box Select + its command)
        if let Some(v) = step.get("select").and_then(|v| v.as_array()) {
            let path = v.first().and_then(|x| x.as_str()).unwrap_or_default();
            let full = if path.starts_with("Root/") { path.to_string() } else { format!("Root/{path}") };
            let text = v.get(1).and_then(|x| x.as_str()).unwrap_or_default();
            let entries = ui.listbox_entries(&full);
            match entries.iter().position(|e| e.text == text).or_else(|| entries.iter().position(|e| e.text.starts_with(text))) {
                Some(i) => ui.listbox_select_notify(&full, i),
                None => warn!("script: no entry {text} in {full}: {:?}", entries.iter().map(|e| e.text.clone()).collect::<Vec<_>>()),
            }
            self.next();
            return;
        }
        let widget_centre = |path: &str| -> Option<Vec2> {
            let full = if path.starts_with("Root/") { path.to_string() } else { format!("Root/{path}") };
            let w = ui.widget(&full)?;
            let r = w.root.outer.rect;
            Some(Vec2::new((r.l + r.r) * 0.5, (r.t + r.b) * 0.5))
        };
        let target = if let Some(p) = step.get("click").or(step.get("rclick")).or(step.get("move")).and_then(|v| v.as_str()) {
            match widget_centre(p) {
                Some(c) => Some(c),
                None => {
                    if self.frames > 120 {
                        warn!("script: widget {p} not found");
                        self.next();
                    }
                    self.frames += 1;
                    return;
                }
            }
        } else if let Some(v) = step.get("click_at").or(step.get("rclick_at")).or(step.get("dclick_at")).or(step.get("move_at")) {
            Some(Vec2::new(self.frac(v, 0) * self.size.x, self.frac(v, 1) * self.size.y))
        } else {
            None
        };
        let right = step.get("rclick").is_some() || step.get("rclick_at").is_some();
        if let Some(t) = target {
            match self.phase {
                0 => {
                    self.pointer = Some(t);
                    input.pos = Some(t);
                    self.phase = 1;
                }
                1 if step.get("move").is_some() || step.get("move_at").is_some() => self.next(),
                1 => {
                    input.pos = Some(t);
                    if right { input.right_pressed = true } else { input.left_pressed = true }
                    self.phase = 2;
                }
                2 if step.get("dclick_at").is_some() => {
                    input.pos = Some(t);
                    input.left_released = true;
                    self.phase = 3;
                }
                3 => {
                    input.pos = Some(t);
                    input.left_pressed = true;
                    self.phase = 4;
                }
                _ => {
                    input.pos = Some(t);
                    if right { input.right_released = true } else { input.left_released = true }
                    self.next();
                }
            }
            return;
        }
        // {"press_at": [fx, fy]} / {"release_at": [fx, fy]}: the pointer
        // there, then only a left press / only a left release (a held drag
        // the script can photograph halfway; move_at moves it meanwhile)
        // ({"rpress_at": ...} / {"rrelease_at": ...}: the same for the right button)
        let right_held = step.get("rpress_at").is_some() || step.get("rrelease_at").is_some();
        if let Some((v, press)) = step.get("press_at").or(step.get("rpress_at")).map(|v| (v, true)).or(step.get("release_at").or(step.get("rrelease_at")).map(|v| (v, false))) {
            let t = Vec2::new(self.frac(v, 0) * self.size.x, self.frac(v, 1) * self.size.y);
            if self.phase == 0 {
                self.pointer = Some(t);
                input.pos = Some(t);
                self.phase = 1;
            } else {
                input.pos = Some(t);
                match (right_held, press) {
                    (false, true) => input.left_pressed = true,
                    (false, false) => input.left_released = true,
                    (true, true) => input.right_pressed = true,
                    (true, false) => input.right_released = true,
                }
                self.next();
            }
            return;
        }
        if let Some(v) = step.get("drag") {
            let a = Vec2::new(self.frac(v, 0) * self.size.x, self.frac(v, 1) * self.size.y);
            let b = Vec2::new(self.frac(v, 2) * self.size.x, self.frac(v, 3) * self.size.y);
            let n = 10;
            match self.phase {
                0 => {
                    self.pointer = Some(a);
                    input.pos = Some(a);
                    self.phase = 1;
                }
                1 => {
                    input.pos = Some(a);
                    input.left_pressed = true;
                    self.phase = 2;
                }
                p if p < 2 + n => {
                    let t = (p - 1) as f32 / n as f32;
                    let q = a.lerp(b, t);
                    self.pointer = Some(q);
                    input.pos = Some(q);
                    self.phase += 1;
                }
                _ => {
                    input.pos = Some(b);
                    input.left_released = true;
                    self.next();
                }
            }
            return;
        }
        if let Some(k) = step.get("key").and_then(|v| v.as_str()) {
            if let Some(code) = key_code(k) {
                typed.push((code, None));
            } else {
                error!("script: unknown key {k:?}");
            }
            self.next();
            return;
        }
        if let Some(t) = step.get("text").and_then(|v| v.as_str()) {
            for c in t.chars() {
                typed.push((KeyCode::Unidentified(bevy::input::keyboard::NativeKeyCode::Unidentified), Some(c.to_string())));
            }
            self.next();
        }
    }
}

/// The window's own cursor and buttons follow the script's hand, one frame
/// later: the Modern screens read them there.
pub fn mouse(script: Option<ResMut<Script>>, mut windows: Query<&mut Window, With<bevy::window::PrimaryWindow>>, mut buttons: ResMut<ButtonInput<MouseButton>>, mut keys: ResMut<ButtonInput<KeyCode>>, mut held: Local<Option<KeyCode>>) {
    let want = script.as_ref().and_then(|s| s.held_key);
    if want != *held {
        if let Some(k) = held.take() {
            keys.release(k);
        }
        if let Some(k) = want {
            keys.press(k);
        }
        *held = want;
    }
    let Some(hand) = script.and_then(|mut s| s.hand.take()) else { return };
    if let Ok(mut w) = windows.single_mut() {
        w.bypass_change_detection().set_physical_cursor_position(hand.pos.map(|p| p.as_dvec2()));
    }
    for (button, down, up) in [(MouseButton::Left, hand.left_pressed, hand.left_released), (MouseButton::Right, hand.right_pressed, hand.right_released)] {
        if down {
            buttons.press(button);
        }
        if up {
            buttons.release(button);
        }
    }
}

fn key_code(name: &str) -> Option<KeyCode> {
    // Number-row observer and control-group hotkeys, as a key name
    // ("Digit1") or as a single digit ("1"). Do not synthesize text.
    if let Some(key) = super::front::digit_key(name.strip_prefix("Digit").unwrap_or(name)) {
        return Some(key);
    }
    Some(match name {
        "Escape" => KeyCode::Escape,
        "Enter" => KeyCode::Enter,
        "Tab" => KeyCode::Tab,
        "Space" => KeyCode::Space,
        "Home" => KeyCode::Home,
        "Delete" => KeyCode::Delete,
        "Backspace" => KeyCode::Backspace,
        "F1" => KeyCode::F1,
        "F2" => KeyCode::F2,
        "F3" => KeyCode::F3,
        "F4" => KeyCode::F4,
        "F5" => KeyCode::F5,
        "F6" => KeyCode::F6,
        "F10" => KeyCode::F10,
        "Equal" => KeyCode::Equal,
        "Minus" => KeyCode::Minus,
        "Backslash" => KeyCode::Backslash,
        "NumpadAdd" => KeyCode::NumpadAdd,
        "NumpadSubtract" => KeyCode::NumpadSubtract,
        "Pause" => KeyCode::Pause,
        // a letter, also as its KeyCode name ("KeyQ")
        s if (s.len() == 1 || (s.len() == 4 && s.starts_with("Key"))) && s.chars().last().is_some_and(|c| c.is_ascii_alphabetic()) => {
            const LETTERS: [KeyCode; 26] = [
                KeyCode::KeyA, KeyCode::KeyB, KeyCode::KeyC, KeyCode::KeyD, KeyCode::KeyE, KeyCode::KeyF, KeyCode::KeyG, KeyCode::KeyH, KeyCode::KeyI,
                KeyCode::KeyJ, KeyCode::KeyK, KeyCode::KeyL, KeyCode::KeyM, KeyCode::KeyN, KeyCode::KeyO, KeyCode::KeyP, KeyCode::KeyQ, KeyCode::KeyR,
                KeyCode::KeyS, KeyCode::KeyT, KeyCode::KeyU, KeyCode::KeyV, KeyCode::KeyW, KeyCode::KeyX, KeyCode::KeyY, KeyCode::KeyZ,
            ];
            let c = s.chars().last()?.to_ascii_uppercase();
            LETTERS[(c as u8 - b'A') as usize]
        }
        _ => return None,
    })
}

#[test]
fn number_row_keys_support_both_spellings_without_aliasing_the_keypad() {
    let row = [
        KeyCode::Digit0, KeyCode::Digit1, KeyCode::Digit2, KeyCode::Digit3, KeyCode::Digit4,
        KeyCode::Digit5, KeyCode::Digit6, KeyCode::Digit7, KeyCode::Digit8, KeyCode::Digit9,
    ];
    for (n, code) in row.into_iter().enumerate() {
        assert_eq!(key_code(&format!("Digit{n}")), Some(code));
        assert_eq!(key_code(&n.to_string()), Some(code));
    }
    for invalid in ["Digit", "DigitA", "Digit10", "10", "Numpad1"] {
        assert_eq!(key_code(invalid), None);
    }
    assert_eq!(key_code("KeyP"), Some(KeyCode::KeyP));
}

/// The events of this frame that tell how a side plays, as log lines of a scripted run.
fn log_play(s: &mut Script, b: &crate::session::Battle) {
    let w = &b.world;
    let name = |k: aa_play::KingdomId| w.kingdoms.iter().find(|x| x.id == k).map_or("?", |x| x.name.as_str());
    let time = w.tick as f32 * aa_play::DT;
    let def = |a: aa_play::ActorId| w.actor(a).map_or("?", |x| w.data.def(x.def).id.as_str());
    let org = |o: aa_play::OrgId| w.orgs.get(o as usize).map_or("?", |g| w.data.def(g.def).id.as_str());
    for e in b.pre_step_events() {
        match e {
            aa_play::Event::Recruited { kingdom, org: o, actor } => info!("play {time:.1} recruited {} {} {}", name(*kingdom), o.map_or("", |o| org(o)), actor.map_or("", |a| def(a))),
            aa_play::Event::Deployed { building } => info!("play {time:.1} deployed {} {} at {:?}", w.actor(*building).and_then(|a| a.kingdom).map_or("?", |k| name(k)), def(*building), w.actor(*building).map(|a| a.pos.truncate())),
            aa_play::Event::Captured { actor, kingdom } => info!("play {time:.1} captured {} by {}", def(*actor), name(*kingdom)),
            aa_play::Event::SpecialOperation { kingdom, ability, at, .. } => info!("play {time:.1} ability {ability} by {} at {at:?}", name(*kingdom)),
            aa_play::Event::Routed { org: o } => info!("play {time:.1} routed {} of {}", org(*o), w.orgs.get(*o as usize).map_or("?", |g| name(g.kingdom))),
            aa_play::Event::OrgDestroyed { org: o } => info!("play {time:.1} destroyed {} of {}", org(*o), w.orgs.get(*o as usize).map_or("?", |g| name(g.kingdom))),
            aa_play::Event::KingdomDefeated { kingdom } => info!("play {time:.1} defeated {}", name(*kingdom)),
            aa_play::Event::Victory { team } => info!("play {time:.1} victory team {team}"),
            aa_play::Event::BombardTargetLost { kingdom, unit, at } => {
                let source = match *unit {
                    aa_play::Unit::Actor(id) => def(id),
                    aa_play::Unit::Org(id) => org(id),
                };
                info!("play {time:.1} bombard_target_lost_in_fog {} {source} at {at:?}", name(*kingdom));
            }
            aa_play::Event::Refused { kingdom, reason } => info!("play {time:.1} refused {}: {reason}", name(*kingdom)),
            aa_play::Event::ConstructionStarted { actor, kingdom } => info!("play {time:.1} construction {} by {}", def(*actor), name(*kingdom)),
            aa_play::Event::Fired { shooter, .. } => {
                if let Some(k) = w.actor(*shooter).and_then(|a| a.kingdom).filter(|k| !s.fired.contains(k)) {
                    s.fired.push(k);
                    info!("play {time:.1} first shot of {} by {}", name(k), def(*shooter));
                }
            }
            _ => {}
        }
    }
}

/// Timed steps (wait, shot, until_state, exit).
pub fn run(
    mut commands: Commands,
    script: Option<ResMut<Script>>,
    time: Res<Time>,
    real: Res<Time<Real>>,
    mut replay_clock: ResMut<Time<Virtual>>,
    state: Res<State<AppState>>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    draw: Option<Res<super::render::UiDraw>>,
    mut quit: ResMut<super::Quit>,
    mut battle: Option<ResMut<crate::session::Battle>>,
    cameras: Query<(&Camera, &GlobalTransform, &crate::camera::NativeCamera)>,
    views: Query<(&crate::battle_view::ActorView, &GlobalTransform)>,
    loaded: Option<Res<crate::scene::Loaded>>,
    mut requests: ResMut<crate::camera::CameraRequests>,
    banners: Option<Res<super::banners::BannerArt>>,
    mut front: Option<ResMut<super::front::Front>>,
) {
    let Some(mut s) = script else { return };
    // A scripted replay can share the process with the next live battle.
    // Its clock multiplier belongs to that replay alone.
    if !battle.as_ref().is_some_and(|b| b.in_film()) && replay_clock.relative_speed() != 1.0 {
        replay_clock.set_relative_speed(1.0);
    }
    // A scripted run logs what tells how a side plays, whoever it is.
    if let Some(b) = battle.as_ref() {
        log_play(&mut s, b);
    }
    // Advance test time between captures. Leave the in-game speed setting
    // untouched so the UI and animation clocks run at the player's rate.
    if let Some(exponent) = s.step().and_then(|v| v.get("film_speed_exponent")).and_then(Value::as_f64) {
        if let Some(b) = battle.as_ref().filter(|b| b.in_film() && b.lan.is_none()) {
            let (lo, hi) = b.speed_limits();
            replay_clock.set_relative_speed(2f32.powf((exponent as f32).clamp(lo, hi)));
        } else {
            warn!("script: film clock requested outside a replay");
        }
        s.next();
        return;
    }
    s.count_presentation_frame(real.delta_secs());
    // {"tint_actions": [r, g, b]} / {"tint_actions": null}: a verification
    // aid that draws every action button tinted (texture effect mode 2, 3
    // when disabled), for the renderer's tint stages
    if let Some(v) = s.step().and_then(|v| v.get("tint_actions")).cloned() {
        let tint = v.as_array().map(|a| [0, 1, 2].map(|i| a.get(i).and_then(|x| x.as_f64()).unwrap_or(1.0) as f32));
        if let Some(h) = front.as_mut().and_then(|f| f.hud.as_mut()) {
            h.debug_tint = tint;
        }
        s.next();
        return;
    }
    // {"spawn_org": "<organization Thing IDS>", "offset": [dx, dy]}: a
    // verification aid that creates an own organization next to the own
    // HQ (metres), so the HUD's buttons for it can be checked
    // verification aid: the local kingdom's mission result (4E9720)
    if let (Some(r), Some(b)) = (s.step().and_then(|v| v.get("mission_result")).and_then(|v| v.as_u64()), battle.as_mut()) {
        let local = b.local;
        aa_play::triggers::set_mission_result(&mut b.world, local, r as u32);
        s.next();
        return;
    }
    if let (Some(id), Some(b)) = (s.step().and_then(|v| v.get("spawn_org")).and_then(|v| v.as_str()).map(str::to_string), battle.as_mut()) {
        let off = s.step().and_then(|v| v.get("offset")).and_then(|v| v.as_array()).map(|a| Vec2::new(a.first().and_then(|x| x.as_f64()).unwrap_or(0.0) as f32, a.get(1).and_then(|x| x.as_f64()).unwrap_or(0.0) as f32)).unwrap_or(Vec2::new(-10.0, -15.0));
        let local = b.local;
        let world = &mut b.world;
        // "$nation" in the IDS: the local kingdom's nation (a random one)
        let nation = world.kingdoms.iter().find(|k| k.id == local).map(|k| k.nation.clone()).unwrap_or_default();
        let id = id.replace("$nation", &nation);
        let hq = world.actors.iter().find(|a| a.alive && a.kingdom == Some(local) && world.data.def(a.def).class == Some(aa_play::DefClass::Building)).map(|a| a.pos.truncate()).unwrap_or_default();
        match world.data.find(&id) {
            Some(def) => {
                let org = aa_play::production::spawn_organization(world, def, local, hq + off, 0.0, None);
                info!("script: spawned {id} as organization {org}");
            }
            None => warn!("script: no {id} in the data"),
        }
        s.next();
        return;
    }
    // {"spawn_actor": "<Thing IDS>", "offset": [dx, dy]}: the same aid for a
    // single own actor (a truck)
    if let (Some(id), Some(b)) = (s.step().and_then(|v| v.get("spawn_actor")).and_then(|v| v.as_str()).map(str::to_string), battle.as_mut()) {
        let off = s.step().and_then(|v| v.get("offset")).and_then(|v| v.as_array()).map(|a| Vec2::new(a.first().and_then(|x| x.as_f64()).unwrap_or(0.0) as f32, a.get(1).and_then(|x| x.as_f64()).unwrap_or(0.0) as f32)).unwrap_or(Vec2::new(-10.0, -15.0));
        let local = b.local;
        let world = &mut b.world;
        let hq = world.actors.iter().find(|a| a.alive && a.kingdom == Some(local) && world.data.def(a.def).class == Some(aa_play::DefClass::Building)).map(|a| a.pos.truncate()).unwrap_or_default();
        match world.data.find(&id) {
            Some(def) => {
                let a = aa_play::production::spawn_single(world, def, Some(local), hq + off, -std::f32::consts::FRAC_PI_2);
                info!("script: spawned {id} as actor {a}");
            }
            None => warn!("script: no {id} in the data"),
        }
        s.next();
        return;
    }
    // {"destroy": "enemy"}: a verification aid, every hostile actor dies by the real
    // death path, so the battle's end comes as it comes after a fight
    if let (Some(_), Some(b)) = (s.step().and_then(|v| v.get("destroy")), battle.as_mut()) {
        let local_team = b.world.kingdoms.iter().find(|k| k.id == b.local).map(|k| k.team);
        let enemies: Vec<aa_play::KingdomId> = b.world.kingdoms.iter().filter(|k| !k.independent && Some(k.team) != local_team).map(|k| k.id).collect();
        let list: Vec<aa_play::ActorId> = b.world.actors.iter().filter(|a| a.alive && a.kingdom.is_some_and(|k| enemies.contains(&k))).map(|a| a.id).collect();
        info!("script: destroying {} actors of {enemies:?}", list.len());
        // as the trigger's 4D7960: the death follows in the next tick's combat pass
        for a in list {
            b.world.actors[a as usize].health = 0.0;
        }
        s.next();
        return;
    }
    // follow the mission's script: until the script listens to a command, until a
    // trigger is on or off
    if let (Some(step), Some(b)) = (s.step().cloned(), battle.as_ref()) {
        let limit = step.get("limit").and_then(|v| v.as_f64()).unwrap_or(300.0) as f32;
        let mut wanted = None;
        if let Some(c) = step.get("until_listen").and_then(|v| v.as_str()) {
            wanted = Some((format!("the script to listen to {c}"), aa_play::triggers::listening(&b.world, c)));
        }
        if let Some(name) = step.get("until_trigger").and_then(|v| v.as_str()) {
            let on = step.get("on").and_then(|v| v.as_bool()).unwrap_or(false);
            let state = aa_play::triggers::trigger_states(&b.world).iter().find(|t| t.1.starts_with(name)).map(|t| t.2);
            wanted = Some((format!("trigger {name} to be {on}"), state == Some(on)));
        }
        if let Some((what, done)) = wanted {
            s.timer += time.delta_secs();
            if done {
                info!("script: waited {:.1} s for {what} (game time {:.1})", s.timer, b.world.time);
                s.next();
            } else if s.timer > limit {
                warn!("script: gave up waiting for {what} after {limit} s (game time {:.1})", b.world.time);
                s.next();
            }
            return;
        }
    }
    // {"stats": "label"}: a verification aid, a log line per kingdom and the
    // selection's orders
    if let Some(label) = s.step().and_then(|v| v.get("stats")).and_then(|v| v.as_str()).map(str::to_string) {
        if let Some(b) = battle.as_ref() {
            let w = &b.world;
            info!("stats {label}: tick {} winner {:?} fps {:.1} longest frame {:.0} ms actors {}", w.tick, w.winner, s.since_stats.0 as f32 / s.since_stats.1.max(0.001), s.since_stats.2 * 1000.0, w.actors.iter().filter(|a| a.alive).count());
            // Match the recorded view in world coordinates. Diagnostics are
            // opt-in and never feed state or commands back into the film.
            if s.step().and_then(|v| v.get("scene")).and_then(Value::as_bool) == Some(true)
                && let Ok((cam, tf, lens)) = cameras.single()
            {
                let project = |p| cam.world_to_viewport(tf, p).ok().map(|v| v.to_array());
                let visible = views.iter().filter_map(|(view, pose)| {
                    let a = w.actor(view.id).filter(|a| a.alive && !a.removed)?;
                    let rendered = pose.translation();
                    let pixel = project(rendered)?;
                    if pixel[0] < -300. || pixel[1] < -300. || pixel[0] > s.size.x + 300. || pixel[1] > s.size.y + 300. {
                        return None;
                    }
                    Some(serde_json::json!({
                        "id": view.id, "def": w.data.def(a.def).id, "kingdom": a.kingdom, "org": a.org,
                        "position": a.pos.to_array(), "facing": a.facing, "health": a.health,
                        "activity": format!("{:?}", a.activity), "screen": pixel,
                    }))
                }).collect::<Vec<_>>();
                let mut report = serde_json::json!({
                    "tick": w.tick, "time": w.time, "map": w.map.id, "extent": lens.map.to_array(),
                    "view": b.view_kingdom(), "observer": b.observer, "viewport": s.size.to_array(),
                    "target": lens.target.to_array(), "zoom": lens.zoom, "pitch": lens.pitch, "yaw": lens.yaw,
                    "actors": visible,
                });
                if s.step().and_then(|v| v.get("scenery")).and_then(Value::as_bool) == Some(true)
                    && let Some(scene) = loaded.as_ref()
                {
                    let cleared: std::collections::HashSet<_> = w.books.cleared_doodads.iter().copied().collect();
                    let scenery = scene.scenery().filter_map(|(index, p)| {
                        let pixel = project(Vec3::from_array(p.position))?;
                        if cleared.contains(&index) || pixel[0] < 0. || pixel[1] < 0. || pixel[0] >= s.size.x || pixel[1] >= s.size.y {
                            return None;
                        }
                        let [x, z, neg_y] = p.position;
                        Some(serde_json::json!({
                            "index": index, "def": p.thing_id, "model": p.model_key,
                            "position": [x, -neg_y, z], "ground": w.map.height_at(Vec2::new(x, -neg_y)),
                            "yaw": p.yaw_radians, "scale": p.scale, "screen": pixel,
                            "shadow": scene.scenery_shadow(&p.thing_id).map(|kind| format!("{kind:?}")),
                        }))
                    }).collect::<Vec<_>>();
                    report["scenery"] = Value::Array(scenery);
                }
                info!("scene {label}: {report}");
            }
            s.since_stats = (0, 0.0, 0.0);
            for k in w.kingdoms.iter().filter(|k| !k.independent) {
                let alive = |a: &&aa_play::Actor| a.alive && a.kingdom == Some(k.id);
                let buildings = w.actors.iter().filter(alive).filter(|a| w.data.def(a.def).class == Some(aa_play::DefClass::Building)).count();
                let units = w.actors.iter().filter(alive).count() - buildings;
                let dead = w.actors.iter().filter(|a| !a.alive && a.kingdom == Some(k.id)).count();
                let orgs = w.orgs.iter().filter(|o| o.alive && o.kingdom == k.id).count();
                info!("stats {label}: {} {} team {} orgs {orgs} units {units} buildings {buildings} dead {dead} money {:.0} defeated {}", k.name, k.nation, k.team, k.stockpile[aa_play::data::MONEY], k.defeated);
                // where its men stand, what its regiments are told, what it holds
                let men: Vec<Vec2> = w.actors.iter().filter(alive).filter(|a| a.org.is_some() && w.data.def(a.def).class != Some(aa_play::DefClass::Building)).map(|a| a.pos.truncate()).collect();
                let mean = men.iter().copied().sum::<Vec2>() / men.len().max(1) as f32;
                let spread = men.iter().map(|p| p.distance(mean)).fold(0.0, f32::max);
                let (mut idle, mut moving, mut attacking, mut deploying) = (0, 0, 0, 0);
                for o in w.orgs.iter().filter(|o| o.alive && o.kingdom == k.id) {
                    match o.order {
                        aa_play::Order::Idle => idle += 1,
                        aa_play::Order::Move { .. } => moving += 1,
                        aa_play::Order::Attack { .. } => attacking += 1,
                        aa_play::Order::Deploy { .. } => deploying += 1,
                    }
                }
                let cities = w.actors.iter().filter(alive).filter(|a| w.data.def(a.def).city).count();
                let hqs = w.actors.iter().filter(alive).filter(|a| !w.data.def(a.def).recruits.is_empty()).count();
                info!("stats {label}: {} men at {mean:.0} spread {spread:.0}, orders idle {idle} move {moving} attack {attacking} deploy {deploying}, cities {cities} recruiters {hqs}", k.name);
            }
            for (&index, state) in &w.books.doodad_breakable {
                if let Some(p) = w.map.placed.get(index as usize)
                    && let Some(v) = aa_play::doodad::visual(w, index)
                {
                    info!("stats {label}: scenery {} {} at [{:.3}, {:.3}] state {} angle {:.3} sink {:.3} scale {:.3}",
                        p.serialized_id, p.thing_id, p.position[0], p.position[1], state.state, v.angle, v.sink, v.scale);
                }
            }
            for u in &b.selection {
                info!("stats {label}: command mask {:#x} guess at a point {:?}", aa_play::orders::guess::action_bits(w, *u), aa_play::orders::guess::guess(w, *u, aa_play::orders::guess::Fields { flags: 0x14, target: 0 }, b.selection.len() > 1));
                match u {
                    aa_play::Unit::Org(o) => {
                        if let Some(g) = w.orgs.get(*o as usize) {
                            let pos = g.members.iter().filter_map(|m| w.actor(*m)).find(|a| a.alive).map(|a| a.pos.truncate());
                            info!("stats {label}: selected org {o} {} {:?} at {pos:?} members {} anchor {:?}", w.data.def(g.def).id, g.order, g.members.len(), g.anchor);
                        }
                    }
                    aa_play::Unit::Actor(a) => {
                        if let Some(x) = w.actor(*a) {
                            info!("stats {label}: selected actor {a} {} {:?} at {:?} alive {}", w.data.def(x.def).id, x.order, x.pos.truncate(), x.alive);
                        }
                    }
                }
            }
        }
        s.next();
        return;
    }
    let mut logical = Vec2::ONE;
    if let Ok(w) = windows.single() {
        s.size = Vec2::new(w.physical_width() as f32, w.physical_height() as f32);
        logical = Vec2::new(w.width(), w.height());
    }
    // actor steps become pointer steps at the actor's screen position
    if let (Some(step), Some(b)) = (s.step().cloned(), &battle) {
        // ("$nation" in a name: the local kingdom's nation)
        let nation = b.world.kingdoms.iter().find(|k| k.id == b.local).map(|k| k.nation.clone()).unwrap_or_default();
        let kind = |k: &str| step.get(k).and_then(|v| v.as_str()).map(|s| s.replace("$nation", &nation));
        let w = &b.world;
        let team = |k: Option<aa_play::KingdomId>| k.and_then(|k| w.kingdoms.iter().find(|x| x.id == k)).map(|x| x.team);
        let local_team = team(Some(b.local));
        let matches = |id: aa_play::ActorId, what: &str| -> bool {
            let Some(a) = w.actor(id).filter(|a| a.alive) else { return false };
            let building = w.data.def(a.def).class == Some(aa_play::DefClass::Building);
            // an actor of that definition, or a member of an organization of that definition
            if let Some(ids) = what.strip_prefix("def:") {
                return w.data.def(a.def).id.eq_ignore_ascii_case(ids) || a.org.and_then(|o| w.orgs.get(o as usize)).is_some_and(|o| w.data.def(o.def).id.eq_ignore_ascii_case(ids));
            }
            // a name of the map's name table (a named organization of the script)
            if let Some(name) = what.strip_prefix("name:") {
                return match aa_play::triggers::script_thing(w, name) {
                    Some(aa_play::triggers::ScriptThing::Thing(aa_play::ids::Thing::Actor(x))) => x == id,
                    Some(aa_play::triggers::ScriptThing::Thing(aa_play::ids::Thing::Org(o))) => a.org == Some(o),
                    _ => false,
                };
            }
            // A different unit can reuse the recorded slot after a replay
            // diverges. Paired captures require the original organization,
            // its generation, its definition and the viewing player.
            if let Some(spec) = what.strip_prefix("own_org:") {
                let Some((raw, wanted)) = spec.split_once(':') else { return false };
                let Ok(gtid) = u32::from_str_radix(raw, 16) else { return false };
                let Some(aa_play::ids::Thing::Org(o)) = w.ids.thing(gtid) else { return false };
                return a.org == Some(o) && a.kingdom == Some(b.local) && w.orgs.get(o as usize).is_some_and(|org| {
                    org.alive && org.kingdom == b.local && w.data.def(org.def).id.eq_ignore_ascii_case(wanted)
                });
            }
            if let Some(slot) = what.strip_prefix("slot:") {
                let slot = u16::from_str_radix(slot.trim_start_matches("0x"), 16).unwrap_or(0);
                return match w.ids.thing_at_slot(slot) {
                    Some(aa_play::ids::Thing::Actor(x)) => x == id,
                    Some(aa_play::ids::Thing::Org(o)) => a.org == Some(o),
                    _ => false,
                };
            }
            match what {
                // a hostile object with a body (not a start-location marker),
                // units before buildings
                "enemy" => a.kingdom.is_some() && team(a.kingdom) != local_team && w.data.def(a.def).health > 0.0 && !building,
                "enemy_building" => a.kingdom.is_some() && team(a.kingdom) != local_team && building,
                "own_unit" => a.kingdom == Some(b.local) && a.org.is_some(),
                "own_building" => a.kingdom == Some(b.local) && building,
                // a mobile actor outside any organization (a truck)
                "own_truck" => a.kingdom == Some(b.local) && !building && a.org.is_none() && w.data.def(a.def).health > 0.0,
                // a member of a fighting regiment (not an HQ's organization)
                "own_regiment" => a.kingdom == Some(b.local) && a.org.is_some() && !building && !w.data.def(a.def).weapons.is_empty(),
                // a recruiting structure: a deployed division HQ (in its HQ
                // organization) or a lone one (the Corps HQ)
                "own_hq" => a.kingdom == Some(b.local) && building && a.org.is_some() && !w.data.def(a.def).recruits.is_empty(),
                "own_corps" => a.kingdom == Some(b.local) && building && a.org.is_none() && !w.data.def(a.def).recruits.is_empty(),
                // a city center (CityComponent)
                "city_center" => w.data.def(a.def).city,
                _ => false,
            }
        };
        if let Some(z) = step.get("zoom").and_then(|v| v.as_f64()) {
            requests.zoom = Some(z as f32);
            s.next();
            return;
        }
        // a click that follows its actor
        if let (Some(what), Some(_)) = (kind("track"), step.get("click_at"))
            && let Ok((cam, cam_tf, _)) = cameras.single()
            && let Some(p) = views.iter().filter(|(v, _)| matches(v.id, &what)).find_map(|(_, tf)| cam.world_to_viewport(cam_tf, tf.translation() + Vec3::Y * 0.3).ok())
        {
            let f = p / logical;
            let at = s.at;
            s.steps[at] = serde_json::json!({ "click_at": [f.x, f.y], "track": what });
        }
        // a native ground point
        let point = |key: &str| step.get(key).and_then(|v| v.as_array()).map(|a| Vec2::new(a.first().and_then(|x| x.as_f64()).unwrap_or(0.0) as f32, a.get(1).and_then(|x| x.as_f64()).unwrap_or(0.0) as f32));
        if let Some(p) = point("look_at_point") {
            requests.look_at = Some(p);
            s.next();
            return;
        }
        for (key, out) in [("rclick_world", "rclick_at"), ("click_world", "click_at"), ("move_world", "move_at")] {
            let Some(p) = point(key) else { continue };
            let Ok((cam, cam_tf, _)) = cameras.single() else { return };
            let at = crate::battle_view::to_render(p.extend(w.map.height_at(p)));
            match cam.world_to_viewport(cam_tf, at) {
                Ok(v) => {
                    let f = v / logical;
                    info!("script: {key} {p:?} at {:.3},{:.3}", f.x, f.y);
                    let at = s.at;
                    s.steps[at] = serde_json::json!({ out: [f.x, f.y] });
                }
                Err(e) => {
                    warn!("script: {key} {p:?}: {e:?}");
                    s.next();
                }
            }
            return;
        }
        // the action button that shows a command
        if let Some(command) = kind("click_command") {
            let slot = front.as_ref().and_then(|f| f.hud.as_ref()).and_then(|h| {
                h.slot_command_list().iter().position(|c| c.as_ref().and_then(|c| super::objectives::native_text(w, c)).is_some_and(|t| t.eq_ignore_ascii_case(&command)))
            });
            let rect = slot.and_then(|i| {
                let name = if i == 0 { "ActionButtonsButton".to_string() } else { format!("ActionButtonsButton#{i}") };
                front.as_ref().and_then(|f| f.ui.widget_by(&format!("Game/ControlPanel/ActionButtons/{name}")).map(|x| x.root.outer.rect))
            });
            match rect {
                Some(r) => {
                    let (x, y) = ((r.l + r.r) * 0.5 / s.size.x, (r.t + r.b) * 0.5 / s.size.y);
                    info!("script: click_command {command} at {x:.3},{y:.3}");
                    let at = s.at;
                    s.steps[at] = serde_json::json!({ "click_at": [x, y] });
                }
                None => {
                    warn!("script: no action button shows {command}: {:?}", front.as_ref().and_then(|f| f.hud.as_ref()).map(|h| h.slot_command_list().iter().flatten().filter_map(|c| super::objectives::native_text(w, c)).collect::<Vec<_>>()));
                    s.next();
                }
            }
            return;
        }
        if let Some(what) = kind("look_at") {
            let hq = w.actors.iter().find(|a| a.alive && a.kingdom == Some(b.local) && w.data.def(a.def).class == Some(aa_play::DefClass::Building)).map(|a| a.pos.truncate()).unwrap_or_default();
            let best = w.actors.iter().filter(|a| matches(a.id, &what)).min_by(|x, y| x.pos.truncate().distance(hq).total_cmp(&y.pos.truncate().distance(hq)));
            match best {
                Some(a) => {
                    info!("script: look at {what} actor {} ({}) at {:?}", a.id, w.data.def(a.def).name, a.pos);
                    requests.look_at = Some(a.pos.truncate());
                }
                None => warn!("script: no {what} actor"),
            }
            s.next();
            return;
        }
        for (key, out) in [("click_actor", "click_at"), ("rclick_actor", "rclick_at"), ("dclick_actor", "dclick_at"), ("move_actor", "move_at")] {
            let Some(what) = kind(key) else { continue };
            let Ok((cam, cam_tf, _)) = cameras.single() else { return };
            let centre = logical * 0.5;
            // "own_banner" / "enemy_banner": an organization's banner
            if let Some(side) = what.strip_suffix("_banner") {
                let own = side == "own";
                let best = banners
                    .iter()
                    .flat_map(|bn| bn.placed.iter())
                    .filter(|(o, _, _)| w.orgs.get(*o as usize).is_some_and(|g| (g.kingdom == b.local) == own))
                    .filter_map(|(o, c, _)| cam.world_to_viewport(cam_tf, *c).ok().map(|p| (*o, p)))
                    .filter(|(_, p)| p.x > 0.0 && p.y > 0.0 && p.x < logical.x && p.y < logical.y * 0.75)
                    .min_by(|x, y| x.1.distance(centre).total_cmp(&y.1.distance(centre)));
                match best {
                    Some((o, p)) => {
                        let f = p / logical;
                        info!("script: {key} {what} org {o} at {:.3},{:.3}", f.x, f.y);
                        let at = s.at;
                        s.steps[at] = serde_json::json!({ out: [f.x, f.y] });
                    }
                    None => {
                        warn!("script: no on-screen {what}");
                        s.next();
                    }
                }
                return;
            }
            let best = views
                .iter()
                .filter(|(v, _)| matches(v.id, &what))
                .filter_map(|(v, tf)| cam.world_to_viewport(cam_tf, tf.translation() + Vec3::Y * 0.3).ok().map(|p| (v.id, p)))
                .filter(|(_, p)| p.x > 0.0 && p.y > 0.0 && p.x < logical.x && p.y < logical.y * 0.75)
                .min_by(|x, y| x.1.distance(centre).total_cmp(&y.1.distance(centre)));
            match best {
                Some((id, p)) => {
                    // "offset": [dx, dy] (window fractions) from the actor
                    let off = step.get("offset").and_then(|v| v.as_array()).map(|a| Vec2::new(a.first().and_then(|x| x.as_f64()).unwrap_or(0.0) as f32, a.get(1).and_then(|x| x.as_f64()).unwrap_or(0.0) as f32)).unwrap_or(Vec2::ZERO);
                    let f = p / logical + off;
                    info!("script: {key} {what} actor {id} at {:.3},{:.3}", f.x, f.y);
                    let at = s.at;
                    s.steps[at] = if step.get("track").is_some() { serde_json::json!({ out: [f.x, f.y], "track": what }) } else { serde_json::json!({ out: [f.x, f.y] }) };
                }
                None => {
                    let seen: Vec<_> = views.iter().filter(|(v, _)| matches(v.id, &what)).map(|(v, tf)| (v.id, cam.world_to_viewport(cam_tf, tf.translation()).ok())).collect();
                    warn!("script: no on-screen {what} actor (views {seen:?})");
                    s.next();
                }
            }
            return;
        }
    }
    let dt = time.delta_secs();
    let Some(step) = s.step().cloned() else { return };
    if let Some(secs) = step.get("wait").and_then(|v| v.as_f64()) {
        s.timer += dt;
        if s.timer >= secs as f32 {
            s.next();
        }
    } else if let Some(key) = step.get("hold_key").and_then(|v| v.as_str()) {
        s.held_key = key_code(key);
        s.timer += dt;
        if s.held_key.is_none() || s.timer >= step.get("for").and_then(|v| v.as_f64()).unwrap_or(1.0) as f32 {
            s.held_key = None;
            s.next();
        }
    } else if let Some(path) = step.get("shot").and_then(|v| v.as_str()) {
        // let the frame settle, shoot, then give the capture a few frames
        s.frames += 1;
        if s.frames == 2 {
            info!("script: screenshot {path}");
            commands.spawn(Screenshot::primary_window()).observe(save_to_disk(path.to_string()));
        }
        if s.frames > 8 {
            s.next();
        }
    } else if let Some(want) = step.get("until_state").and_then(|v| v.as_str()) {
        s.timer += dt;
        let now = format!("{:?}", state.get());
        if now == want || s.timer > 120.0 {
            if s.timer > 120.0 {
                warn!("script: state {want} not reached (still {now})");
            }
            s.next();
        }
    } else if let Some(want) = step.get("until_lan_ready").and_then(|v| v.as_u64()) {
        // Let the host run at its own frame rate while the other client
        // loads the lobby, chooses a country and sends Ready over UDP.
        let ready = front.as_ref().and_then(|f| {
            let guard = f.lan.node.lock().ok()?;
            let node = guard.as_ref()?;
            let local = node.local_player();
            Some(node.session().players.iter().filter(|p| {
                !p.ai && !p.film && Some(p.id) != local && !p.kingdom.is_empty() && matches!(p.status, 1 | 2)
            }).count() as u64)
        }).unwrap_or_default();
        s.timer += dt;
        if ready >= want {
            s.next();
        } else if s.timer > 60.0 {
            error!("script: LAN ready timeout ({ready}/{want})");
            quit.requested = true;
        }
    } else if let Some(want) = step.get("until_tick").and_then(|v| v.as_u64()) {
        s.timer += dt;
        if battle.as_ref().is_some_and(|b| b.world.tick >= want) || s.timer > 600.0 {
            s.next();
        }
    } else if let Some(limit) = step.get("until_box").and_then(|v| v.as_f64()) {
        s.timer += dt;
        let up = front.as_ref().is_some_and(|f| f.ui.message_box.is_some());
        if up || s.timer > limit as f32 {
            if !up {
                warn!("script: no message box after {limit} s");
            }
            s.next();
        }
    } else if let Some(path) = step.get("dump").and_then(|v| v.as_str()) {
        // the current draw list as JSON (debugging)
        if let Some(d) = &draw {
            let _ = std::fs::write(path, serde_json::to_string_pretty(&d.list).unwrap_or_default());
        }
        s.next();
    } else if step.get("exit").is_some() {
        s.frames += 1;
        if s.frames > 2 {
            quit.requested = true;
        }
    }
}
