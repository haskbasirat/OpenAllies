//! Gameplay camera behaviour in f32. For the AA.exe reference
//! calculations, see aa-runtime native_camera*.rs.
//! * yaw -45 deg (CameraYaw, forced while UVar CameraRotate is false,
//!   0x6FEA20) and pitch 40 deg (CameraPitch, pinned), FOV 15 deg on a
//!   frustum whose aspect stays 4:3 (Camera+0x230 = 0.75, 0x6FDF80), near
//!   1, far 512;
//! * eye = target - d * zoom * CameraHeight / sin(pitch) with the view
//!   direction d = (sin yaw cos pitch, cos yaw cos pitch, -sin pitch)
//!   (0x6FF220 / zoom 0x6FE470); the target follows the base height map
//!   (0x6FEDB0, no mountain overlay); zoom 0.7..2.1, default 1.0 (CameraZoomGameplay*);
//! * scrolling with the arrow keys and the outermost screen pixel
//!   (0x5CCC90), accelerating from CameraScrollSpeed by
//!   CameraScrollAcceleration per second up to CameraScrollSpeedMax, scaled
//!   by CameraScalePan (0x5CD320 / 0x5CCC20 / 0x700500), the target held
//!   CameraScrollEdgePadding / 2 inside the map (0x6FEDB0);
//! * mouse wheel: one notch = 0.1 zoom (0x5EFCCC / 0x43BC80); Page Up/Down
//!   zoom by CameraScaleZoom (the last requested zoom) * CameraScrollSpeed
//!   per second (0x5C29B0); Home / End = closest / farthest zoom.
//! * the rotation of hotkeys_core.txt: numpad-left / numpad-right turn the
//!   yaw by CameraScaleYaw * CameraScrollSpeed degrees per second (yawleft
//!   0x5C2930 -> 0x5C2090 -> 0x700440), numpad-up / numpad-down the pitch by
//!   CameraScalePitch * CameraScrollSpeed (0x5C2970 -> 0x5C20F0 -> 0x7004A0),
//!   both through the limits 0x6FEA20 of 0x6FF220, which keep CameraYaw while
//!   UVar CameraRotate is off and CameraPitch outside a cutscene; the middle
//!   button turns the yaw by CameraRotateSpeed degrees per pixel of
//!   horizontal cursor travel about the target, only with CameraRotate on
//!   (BeginCameraRotate 0x5C21C0 -> 0x5CCEB0, moves 0x5CCF00 -> 0x6FEBA0 +
//!   0x6FF200, EndCameraRotate 0x5C1370 -> 0x5CC870); numpad-5 DefaultAngles
//!   (VWorld command 0x43BB10, registered by 0x442C00) sets CameraYaw,
//!   CameraPitch and the default zoom (0x6FFE60 -> 0x700A90).
//! * the screen edge starts scrolling only while the world view is the
//!   widget under the cursor (0x5CD420 / 0x5EFA80); keys and a running
//!   scroll then also take the edge, and nothing pans while the cursor is
//!   outside the window (0x5CD320 KKC_Input+24);
//! * the battle opens on the local kingdom's start location (0x4F61A0 ->
//!   0x43F0A0);
//! * the scripted camera of the map's triggers (ui/objectives.rs): MoveTo
//!   0x701110 and its per-frame 0x7007B0 (time, zoom, pitch, yaw and point
//!   from where the camera is to the command's, the sine ease), the follow of
//!   +2D0 (0x701570 -> 0x6FF130 on the actor's point), the shake spring
//!   0x6FE6B0 / 0x701590, and the cutscene's store and restore 0x6FE710 /
//!   0x700B10 / 0x700A90. World+275 (cutscene mode) frees the yaw and widens
//!   the pitch and zoom ranges (0x6FE9C0 -> 0x6FEA20).
//!
//! Native coordinates (X/Y ground, Z up) map to render as (x, z, -y)
//! (`battle_view::to_render`).
use crate::session::Battle;
use crate::visual_settings::VisualSettings;
use bevy::camera::CameraProjection;
use bevy::input::mouse::{MouseScrollUnit, MouseWheel};
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use bevy::math::DVec2;

/// The scene's camera marker (spawned by the battle scene). Kept for the
/// scene's spawn code; the original camera state is [`NativeCamera`].
#[derive(Component)]
pub struct RtsCamera {
    pub focus: Vec3,
    pub home: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
    /// Map extent in render X/Z.
    pub min: Vec2,
    pub max: Vec2,
}

/// Ground height under a render-space X/Z point.
#[derive(Resource)]
pub struct Ground(pub Box<dyn Fn(f32, f32) -> f32 + Send + Sync>);

/// AVar values (fast table 0xB39990, hard-coded flag 2 entries).
pub const FOV_DEG: f32 = 15.0;
pub const NEAR: f32 = 1.0;
pub const FAR: f32 = 512.0;
pub const YAW_DEG: f32 = -45.0;
pub const PITCH_DEG: f32 = 40.0;
pub const HEIGHT: f32 = 100.0;
pub const ZOOM_MIN: f32 = 0.7;
/// The v12/v14 runtime's patched maximum (the retail image has 1.4).
pub const ZOOM_MAX: f32 = 2.1;
pub const ZOOM_DEFAULT: f32 = 1.0;
/// AVar index 0x15 CameraPitchMin (registered at 0x401BD0: 10 deg).
pub const PITCH_MIN_DEG: f32 = 10.0;
/// AVars.tgi CameraZoomMin / CameraZoomMax: the cutscene's range (0x6FEA20).
pub const ZOOM_SCRIPT_MIN: f32 = 0.1;
pub const ZOOM_SCRIPT_MAX: f32 = 1.5;

/// Modern 3D RTS perspective constants (`VisualSettings::camera_pov == StyleMode::Modern`).
pub const MODERN_NEAR: f32 = 0.8;
pub const MODERN_FAR: f32 = 1200.0;
pub const MODERN_ZOOM_MIN: f32 = 0.55;
pub const MODERN_ZOOM_MAX: f32 = 2.35;
pub const MODERN_BASE_DISTANCE: f32 = 50.0;
/// Fixed comfortable Modern RTS pitch angle: zooming in/out ONLY changes eye distance
/// (`modern_eye_distance`) and NEVER auto-tilts camera pitch.
pub const MODERN_DEFAULT_PITCH_DEG: f32 = 42.0;
pub const MODERN_PITCH_MIN_DEG: f32 = 18.0;
pub const MODERN_PITCH_MAX_DEG: f32 = 74.0;

/// Steady Modern RTS base pitch in radians (constant across all zoom levels so
/// scrolling in/out never auto-tilts the camera).
pub fn modern_curve_pitch_rad(_zoom: f32) -> f32 {
    MODERN_DEFAULT_PITCH_DEG.to_radians()
}

/// Calibrated Modern 3D camera eye distance from target so ground framing feels natural
/// across the `32..=55` deg vertical FOV range.
pub fn modern_eye_distance(zoom: f32, fov_v_deg: f32) -> f32 {
    let ref_tan = (40.0f32.to_radians() * 0.5).tan();
    let cur_tan = (fov_v_deg.clamp(32.0, 55.0).to_radians() * 0.5).tan().max(0.1);
    let fov_comp = (ref_tan / cur_tan).powf(0.65);
    zoom * MODERN_BASE_DISTANCE * fov_comp
}

/// The kingdom's start location (native ground point): Kingdom+1F8, the
/// start-location thing of its map slot, whose position 4F61A0
/// (VWorldState::StartMission) hands to the camera.
pub fn start_location(world: &aa_play::World, kingdom: aa_play::KingdomId) -> Option<Vec2> {
    let slot = world.ids.kingdom_slot(kingdom)?;
    let index = world.map.player_slots.iter().position(|&s| s == slot)?;
    world.map.start_locations.get(index).copied()
}

/// The original camera state, in native coordinates.
#[derive(Component, Clone, Debug)]
pub struct NativeCamera {
    pub target: Vec3,
    pub zoom: f32,
    /// UVar CameraScaleZoom: 0x7005F0 stores every requested zoom (before
    /// the clamp) through 0x40E0A0; the zoom keys' rate reads it back.
    pub scale_zoom: f32,
    /// Scroll accumulator (µs) of 0x5CD320; reset when scrolling starts.
    scroll_acc: f32,
    scrolling: bool,
    /// Map size in metres (camera clamp).
    pub map: Vec2,
    placed: bool,
    /// Camera+2BC yaw and +2B8 pitch, radians.
    pub yaw: f32,
    pub pitch: f32,
    /// Camera+2C0: the scripted move in progress (0x701110).
    moving: Option<ScriptedMove>,
    /// Camera+2D0: the thing the camera follows (0x701570).
    follow: Option<aa_play::Unit>,
    /// Camera+22C: the zoom stored at a cutscene's start (0x6FE710).
    stored_zoom: f32,
    /// Camera+378 and +384: the shake's displacement and velocity along
    /// their first axis (0x6FE6B0 only ever pushes that one).
    shake: f32,
    shake_velocity: f32,
    /// KKC_UI+48 while it is the UI's active camera state (+C0).
    rotate: Option<RotateDrag>,
    /// Arrow keys held when the rotation took the active state from the
    /// scroller (0x5E0570 -> 0x5CC7C0 clears its key bits; a held key does not
    /// repeat into BeginScroll): they scroll again only once pressed anew.
    dropped_keys: u32,
    /// Active camera mode mirrored from `VisualSettings` so `eye()` matches the active frustum.
    modern_active: bool,
    modern_fov_deg: f32,
    /// Integrate Modern pan in metres before rounding the displayed point.
    /// Near the far corner of a large map, a short frame can move less than
    /// one f32 increment on one of the axes.
    goal_target: DVec2,
    goal_zoom: f32,
    goal_yaw: f32,
    pitch_offset: f32,
    goal_pitch_offset: f32,
    /// Modern 2D free orbit + pitch tilt drag state (Middle-drag or Alt+Left-drag).
    modern_drag: Option<ModernOrbitDrag>,
    /// Edge axes accepted by the last world hit-test, while still held.
    modern_edge: Vec2,
}

#[derive(Clone, Debug)]
struct ModernOrbitDrag {
    last: Option<Vec2>,
    via_alt_left: bool,
}

/// Camera+2C4..+338 of 0x701110.
#[derive(Clone, Debug)]
struct ScriptedMove {
    realtime: bool,
    start: f32,
    duration: f32,
    /// +310 / +314 / +318 where the camera was, +304 / +308 / +30C its zoom,
    /// pitch and yaw.
    from: Vec3,
    from_zoom: f32,
    from_pitch: f32,
    from_yaw: f32,
    /// +32C / +330 / +334 the point (its height 0x550210), +320 / +324 / +328.
    to: Vec3,
    to_zoom: f32,
    to_pitch: f32,
    to_yaw: f32,
    /// +338.
    ease: bool,
}

/// `0x96DB7A` fmod into [0, 2pi) and the shorter way round (0x701110).
fn shorter_way(from: f32, to: f32) -> (f32, f32) {
    let tau = std::f32::consts::TAU;
    let wrap = |v: f32| {
        let m = v % tau;
        if m < 0.0 { m + tau } else { m }
    };
    let (mut a, mut b) = (wrap(from), wrap(to));
    let d = (b - a).abs();
    if tau - d <= d {
        if a < b {
            a += tau;
        } else {
            b += tau;
        }
    }
    (a, b)
}

/// The position of 0x7007B0 between its start and end: 0 at the start, 1 from
/// `duration` on; the ease is (sin((t * 180 - 90) deg) + 1) * 0.5.
fn move_fraction(now: f32, start: f32, duration: f32, ease: bool) -> f32 {
    if duration <= 0.0 {
        return 1.0;
    }
    let t = ((now - start) / duration).clamp(0.0, 1.0);
    if ease { (((t * 180.0 - 90.0) * 0.017_453_292).sin() + 1.0) * 0.5 } else { t }
}

/// The original's camera limits 0x6FEA20: (min zoom, max zoom, min pitch, max
/// pitch, forced yaw). In cutscene mode (0x6FE9C0: World+275) the AVars
/// CameraZoomMin / CameraZoomMax and CameraPitchMin to 1.5525 rad with a free
/// yaw; otherwise the gameplay zoom range, CameraPitch, and CameraYaw unless
/// `free_yaw` (UVar CameraRotate, UVar table +0xB4) is set.
fn limits(cutscene: bool, free_yaw: bool, zoom_min: f32, zoom_max: f32) -> (f32, f32, f32, f32, Option<f32>) {
    if cutscene {
        (zoom_min, zoom_max, PITCH_MIN_DEG.to_radians(), 1.5525, None)
    } else {
        let p = PITCH_DEG.to_radians();
        (ZOOM_MIN, ZOOM_MAX, p, p, (!free_yaw).then(|| YAW_DEG.to_radians()))
    }
}

/// The binary32 constants the rotation code multiplies by: 0x9FC064
/// (degrees to radians), 0x9FDA94 (radians to degrees), 0x9F4580 (0.001).
const DEG2RAD: f32 = f32::from_bits(0x3c8e_fa35);
const RAD2DEG: f32 = f32::from_bits(0x4265_2ee1);
const MILLI: f32 = f32::from_bits(0x3a83_126f);
/// AVar CameraPitch's registered range (+14 / +18: 10 to 80 degrees), which
/// 0x5C20F0 clamps a pitch impulse to before CameraPitchMin.
const PITCH_RANGE_DEG: (f32, f32) = (10.0, 80.0);

/// 0x5C2090 (yawleft `direction` 1, yawright -1): the yaw after one impulse
/// tick of `ms` milliseconds, in the original's order of operations.
fn yaw_5c2090(yaw: f32, direction: f32, ms: u32, scale_yaw: f32, speed: f32) -> f32 {
    let amount = scale_yaw * speed * ms as f32 * MILLI;
    amount * (direction * DEG2RAD) + yaw
}

/// 0x5C20F0 (PitchUp 1, PitchDown -1): the pitch in degrees clamped to
/// CameraPitch's range, then raised to CameraPitchMin, back in radians.
fn pitch_5c20f0(pitch: f32, direction: f32, ms: u32, scale_pitch: f32, speed: f32, range: (f32, f32), minimum: f32) -> f32 {
    let amount = scale_pitch * speed * ms as f32 * MILLI;
    let mut degrees = (amount * (direction * DEG2RAD) + pitch) * RAD2DEG;
    if degrees < range.0 {
        degrees = range.0;
    } else if degrees > range.1 {
        degrees = range.1;
    }
    if degrees < minimum {
        degrees = minimum;
    }
    degrees * DEG2RAD
}

/// KKC_UI+48, the rotate state of BeginCameraRotate (0x5CCEB0): +4 the rate
/// in radians per pixel, +8 the last cursor x (none until the first move,
/// +10).
#[derive(Clone, Debug)]
struct RotateDrag {
    rate: f32,
    last: Option<i32>,
}

impl RotateDrag {
    /// 0x5CCF00: the yaw to turn to for the cursor at `x`, or None when the
    /// horizontal travel times the rate is zero.
    fn mouse_move(&mut self, x: i32, yaw: f32) -> Option<f32> {
        let last = *self.last.get_or_insert(x);
        self.last = Some(x);
        let value = x.wrapping_sub(last) as f32 * self.rate;
        (value != 0.0).then(|| yaw - value)
    }
}

impl NativeCamera {
    /// Held Modern pan input (keyboard or screen edge), excluding scripted views.
    pub(crate) fn pan_active(&self) -> bool {
        self.modern_active && self.scrolling && self.moving.is_none() && self.follow.is_none()
    }

    /// The view direction at the camera's yaw and pitch now.
    pub fn view_dir_now(&self) -> Vec3 {
        let (y, p) = (self.yaw, self.pitch);
        Vec3::new(y.sin() * p.cos(), y.cos() * p.cos(), -p.sin())
    }
    /// 0x6FF220 keeps the distance of the reset (CameraHeight / sin of the
    /// CameraPitch, 0x700E30) whatever pitch comes later. In Modern POV, uses
    /// calibrated 3D perspective eye distance so buildings and terrain have rich depth.
    pub fn eye(&self) -> Vec3 {
        let dist = if self.modern_active {
            modern_eye_distance(self.zoom, self.modern_fov_deg)
        } else {
            let base = HEIGHT / PITCH_DEG.to_radians().sin();
            self.zoom * base
        };
        self.target - self.view_dir_now() * dist
    }
    /// LookAt (0x6FF130) through the map clamp (0x6FEDB0).
    pub fn look_at(&mut self, p: Vec2, pad: f32) {
        let half = pad * 0.5;
        let x = if self.map.x > pad { p.x.clamp(half, self.map.x - half) } else { p.x };
        let y = if self.map.y > pad { p.y.clamp(half, self.map.y - half) } else { p.y };
        self.target.x = x;
        self.target.y = y;
        self.goal_target = Vec2::new(x, y).as_dvec2();
    }

    fn pan_modern(&mut self, dir: Vec2, distance: f32, pad: f32) {
        let delta = modern_pan_ground_delta(dir, self.yaw, distance);
        let mut p = self.goal_target + delta.as_dvec2();
        let half = pad * 0.5;
        if self.map.x > pad {
            p.x = p.x.clamp(half.into(), (self.map.x - half).into());
        }
        if self.map.y > pad {
            p.y = p.y.clamp(half.into(), (self.map.y - half).into());
        }
        self.goal_target = p;
        self.target.x = p.x as f32;
        self.target.y = p.y as f32;
    }

    /// Direct input interrupts a reset only on the axis being turned.
    fn turn_modern(&mut self, yaw: f32, tilt: f32) {
        if yaw != 0.0 {
            self.yaw = (self.yaw + yaw) % std::f32::consts::TAU;
            self.goal_yaw = self.yaw;
        }
        if tilt != 0.0 {
            self.pitch_offset = (self.pitch_offset + tilt).clamp(-24.0f32.to_radians(), 28.0f32.to_radians());
            self.goal_pitch_offset = self.pitch_offset;
        }
    }

    /// Reset Modern orbit/pitch/zoom goals back to default angle smoothly.
    pub fn reset_modern_angles(&mut self) {
        self.goal_yaw = YAW_DEG.to_radians();
        self.goal_pitch_offset = 0.0;
        self.goal_zoom = ZOOM_DEFAULT;
        self.scale_zoom = ZOOM_DEFAULT;
    }
}

/// Battlefield & portrait projection:
/// - `NativeProjection::new()` / `fixed()` keep the original 15 deg horizontal FOV
///   and fixed 4:3 aspect ratio (matching Legacy AA.exe and authored NIF cameras).
/// - `NativeProjection::modern(fov_v_deg, aspect)` uses true vertical 3D perspective
///   FOV and dynamically adapts to the window's true aspect ratio with zero stretching.
#[derive(Clone, Debug)]
pub struct NativeProjection {
    proj: PerspectiveProjection,
    adapt_aspect: bool,
}

impl NativeProjection {
    /// The renderer may stretch a native camera's output to a UI rectangle.
    /// Keep its authored frustum independent of that rectangle's dimensions.
    pub fn fixed(projection: PerspectiveProjection) -> Self {
        Self { proj: projection, adapt_aspect: false }
    }

    pub fn new() -> Self {
        let h = (FOV_DEG.to_radians() * 0.5).tan();
        let fov_v = 2.0 * (h * 0.75).atan();
        Self {
            proj: PerspectiveProjection { fov: fov_v, aspect_ratio: 4.0 / 3.0, near: NEAR, far: FAR, ..default() },
            adapt_aspect: false,
        }
    }

    /// Unstretched Modern 3D RTS perspective frustum using true window aspect ratio.
    pub fn modern(fov_v_deg: f32, aspect_ratio: f32) -> Self {
        let aspect = if aspect_ratio.is_finite() && aspect_ratio > 0.25 {
            aspect_ratio
        } else {
            16.0 / 9.0
        };
        Self {
            proj: PerspectiveProjection {
                fov: fov_v_deg.clamp(32.0, 55.0).to_radians(),
                aspect_ratio: aspect,
                near: MODERN_NEAR,
                far: MODERN_FAR,
                ..default()
            },
            adapt_aspect: true,
        }
    }

    pub fn is_modern(&self) -> bool {
        self.adapt_aspect
    }

    pub fn aspect_ratio(&self) -> f32 {
        self.proj.aspect_ratio
    }

    pub fn fov_radians(&self) -> f32 {
        self.proj.fov
    }
}

impl CameraProjection for NativeProjection {
    fn get_clip_from_view(&self) -> Mat4 {
        self.proj.get_clip_from_view()
    }
    fn get_clip_from_view_for_sub(&self, sub_view: &bevy::camera::SubCameraView) -> Mat4 {
        self.proj.get_clip_from_view_for_sub(sub_view)
    }
    fn update(&mut self, width: f32, height: f32) {
        if self.adapt_aspect && width > 0.0 && height > 0.0 {
            self.proj.aspect_ratio = width / height;
        }
    }
    fn far(&self) -> f32 {
        self.proj.far
    }
    fn get_frustum_corners(&self, z_near: f32, z_far: f32) -> [bevy::math::Vec3A; 8] {
        self.proj.get_frustum_corners(z_near, z_far)
    }
}

fn to_render(p: Vec3) -> Vec3 {
    Vec3::new(p.x, p.z, -p.y)
}

fn from_render(p: Vec3) -> Vec3 {
    Vec3::new(p.x, -p.z, p.y)
}

/// Requests from the HUD / input for the camera this frame.
#[derive(Resource, Default)]
pub struct CameraRequests {
    /// Jump to a native ground point (minimap, group double tap).
    pub look_at: Option<Vec2>,
    /// Options dialog zoom (Effect::CameraZoom).
    pub zoom: Option<f32>,
    /// Pan/zoom blocked (drag box or facing drag active: camera byte +0x214).
    pub blocked: bool,
    /// What the map's triggers asked for this frame, in their order.
    pub script: Vec<ScriptRequest>,
    /// Shared by the gameplay and presentation schedules. Cleared by
    /// scene::leave_battle together with the other camera requests.
    view: CameraView,
}

#[derive(Default)]
struct CameraView {
    ready: bool,
    has_selection: bool,
    cutscene: bool,
    projection: Option<(bool, u32, u32)>,
    base: Option<Box<aa_play::map::NativeTerrain>>,
    revision: usize,
}

impl CameraView {
    /// The worker owns the live map and may flatten it via Arc::make_mut.
    /// Keep only the base layer used by the camera. Carrying a reference
    /// to the entire map here would force a deep copy on the next brush.
    fn sync_base(&mut self, source: Option<&aa_play::map::NativeTerrain>) {
        let Some(src) = source else {
            self.base = None;
            return;
        };
        if self.base.is_some() && self.revision == src.changes.len() {
            return;
        }
        let base = self.base.get_or_insert_with(Default::default);
        base.width = src.width;
        base.height = src.height;
        base.shift = src.shift;
        base.cell = src.cell;
        base.base.clone_from(&src.base);
        self.revision = src.changes.len();
    }
}

/// A camera request of a trigger (ui/objectives.rs).
#[derive(Clone, Debug)]
pub enum ScriptRequest {
    /// `MoveCamera` (0x43DD10 -> 0x701110): end time, realtime flag, point,
    /// zoom (1 / the command's), pitch and yaw in radians, ease.
    Move { until: f32, realtime: bool, at: Vec2, zoom: f32, pitch: f32, yaw: f32, ease: bool },
    /// `CameraFollow` (0x43E150 -> 0x701570).
    Follow(aa_play::Unit),
    /// `ShakeCamera` (0x43E020 -> 0x6FE6B0).
    Shake(f32),
    /// 0x6FE710 at the start of a cutscene.
    Store,
    /// 0x700B10 / 0x700A90 at its end.
    Restore,
}

/// Turn the scene's camera into the active battlefield camera on its first frame.
pub fn attach(
    mut commands: Commands,
    cams: Query<(Entity, &RtsCamera), Without<NativeCamera>>,
    battle: Option<Res<Battle>>,
    settings: Option<Res<VisualSettings>>,
    windows: Query<&Window, With<PrimaryWindow>>,
) {
    let modern = settings.as_deref().is_some_and(VisualSettings::modern_camera);
    let fov_deg = settings.as_deref().map_or(40.0, |s| s.modern_fov_deg);
    let aspect = windows
        .single()
        .ok()
        .filter(|w| w.height() > 0.0)
        .map_or(16.0 / 9.0, |w| w.width() / w.height());
    for (e, rts) in &cams {
        let map = battle
            .as_ref()
            .map(|b| Vec2::new(b.world.map.width as f32 * b.world.map.cell_size, b.world.map.height as f32 * b.world.map.cell_size))
            .unwrap_or_else(|| Vec2::new(rts.max.x - rts.min.x, rts.max.y - rts.min.y).abs());
        let target = from_render(rts.home);
        let mut cam = NativeCamera::new(target, map);
        cam.modern_active = modern;
        cam.modern_fov_deg = fov_deg;
        let projection = if modern {
            cam.pitch = MODERN_DEFAULT_PITCH_DEG.to_radians();
            Projection::custom(NativeProjection::modern(fov_deg, aspect))
        } else {
            Projection::custom(NativeProjection::new())
        };
        commands.entity(e).insert((cam, projection));
    }
}

impl NativeCamera {
    fn new(target: Vec3, map: Vec2) -> Self {
        Self {
            target,
            zoom: ZOOM_DEFAULT,
            scale_zoom: 0.5,
            scroll_acc: 0.0,
            scrolling: false,
            map,
            placed: false,
            yaw: YAW_DEG.to_radians(),
            pitch: PITCH_DEG.to_radians(),
            moving: None,
            follow: None,
            stored_zoom: ZOOM_DEFAULT,
            shake: 0.0,
            shake_velocity: 0.0,
            rotate: None,
            dropped_keys: 0,
            modern_active: false,
            modern_fov_deg: 40.0,
            goal_target: target.truncate().as_dvec2(),
            goal_zoom: ZOOM_DEFAULT,
            goal_yaw: YAW_DEG.to_radians(),
            pitch_offset: 0.0,
            goal_pitch_offset: 0.0,
            modern_drag: None,
            modern_edge: Vec2::ZERO,
        }
    }

    /// 0x6FF220 for a new yaw and pitch: both, and the zoom, through the limits
    /// of 0x6FEA20 (the target and its height are kept by the caller).
    fn pose_6ff220(&mut self, yaw: f32, pitch: f32, limit: (f32, f32, f32, f32, Option<f32>)) {
        let (zoom_min, zoom_max, pitch_min, pitch_max, forced_yaw) = limit;
        self.yaw = forced_yaw.unwrap_or(yaw);
        self.pitch = if pitch_min <= pitch {
            if pitch_max < pitch { pitch_max } else { pitch }
        } else {
            pitch_min
        };
        if self.zoom < zoom_min {
            self.zoom = zoom_min;
        } else if zoom_max < self.zoom {
            self.zoom = zoom_max;
        }
    }

    /// 0x700440: 0x6FF220 with a new yaw, unless it is the camera's already.
    fn yaw_700440(&mut self, yaw: f32, limit: (f32, f32, f32, f32, Option<f32>)) {
        if self.yaw != yaw {
            let pitch = self.pitch;
            self.pose_6ff220(yaw, pitch, limit);
        }
    }

    /// 0x7004A0: 0x6FF220 with a new pitch, unless it is the camera's already.
    fn pitch_7004a0(&mut self, pitch: f32, limit: (f32, f32, f32, f32, Option<f32>)) {
        if self.pitch != pitch {
            let yaw = self.yaw;
            self.pose_6ff220(yaw, pitch, limit);
        }
    }

    /// DefaultAngles 0x43BB10 -> 0x700A90 with 0x6FFE60's zoom (AVar
    /// CameraZoomGameplayDefault, CameraZoomDefault in cutscene mode: 1 both):
    /// CameraYaw through 0x700440, CameraPitch through 0x7004A0, the zoom
    /// through 0x7005F0.
    fn default_angles_43bb10(&mut self, limit: (f32, f32, f32, f32, Option<f32>)) {
        self.yaw_700440(YAW_DEG * DEG2RAD, limit);
        self.pitch_7004a0(PITCH_DEG * DEG2RAD, limit);
        self.set_zoom_7005f0(ZOOM_DEFAULT);
    }

    /// 0x701110 (the follow ends; a move never starts while the camera is
    /// locked, +214).
    fn move_to(&mut self, request: &ScriptRequest, now: f32, real_now: f32, ground: f32) {
        let ScriptRequest::Move { until, realtime, at, zoom, pitch, yaw, ease } = *request else { return };
        self.follow = None;
        let start = if realtime { real_now } else { now };
        // a realtime move's end was computed on the same clock as its start:
        // the trigger's clock is the world's here (triggers.rs real_time_ms)
        let duration = if realtime { until - now } else { until - start }.max(0.0);
        let (from_yaw, to_yaw) = shorter_way(self.yaw, yaw);
        self.moving = Some(ScriptedMove {
            realtime,
            start,
            duration,
            from: self.target,
            from_zoom: self.zoom,
            from_pitch: self.pitch,
            from_yaw,
            to: Vec3::new(at.x, at.y, ground),
            to_zoom: zoom,
            to_pitch: pitch,
            to_yaw,
            ease,
        });
    }

    /// 0x7007B0 for the move: 0x6FF220 with the values at this moment, through
    /// the limits of 0x6FEA20.
    fn step_move(&mut self, now: f32, real_now: f32, limit: (f32, f32, f32, f32, Option<f32>), track: bool, height: &dyn Fn(Vec2) -> f32) {
        let Some(m) = self.moving.clone() else { return };
        let clock = if m.realtime { real_now } else { now };
        let t = move_fraction(clock, m.start, m.duration, m.ease);
        if m.start + m.duration <= clock {
            self.moving = None;
        }
        let lerp = |a: f32, b: f32| (b - a) * t + a;
        let (x, y) = (lerp(m.from.x, m.to.x), lerp(m.from.y, m.to.y));
        // 6FE670: the ground, unless a move in cutscene mode goes its own way
        let z = if track { height(Vec2::new(x, y)) } else { lerp(m.from.z, m.to.z) };
        self.target = Vec3::new(x, y, z);
        let (zoom_min, zoom_max, pitch_min, pitch_max, forced_yaw) = limit;
        self.yaw = forced_yaw.unwrap_or(lerp(m.from_yaw, m.to_yaw));
        self.pitch = lerp(m.from_pitch, m.to_pitch).clamp(pitch_min, pitch_max);
        self.zoom = lerp(m.from_zoom, m.to_zoom).clamp(zoom_min, zoom_max);
    }

    /// The spring of 0x701590 (mass +390 = 1, spring -50, velocity damped by
    /// pow(0.1, dt), both zeroed under 0.01), dt being the view's last frame
    /// clamped to 0..0.1.
    fn step_shake(&mut self, dt: f32) {
        if self.shake == 0.0 && self.shake_velocity == 0.0 {
            return;
        }
        if self.shake_velocity.abs() <= 0.01 {
            self.shake_velocity = 0.0;
        }
        let dt = dt.clamp(0.0, 0.1);
        if self.shake_velocity != 0.0 {
            self.shake += dt * self.shake_velocity;
            self.shake_velocity *= 0.1f32.powf(dt);
        }
        if self.shake.abs() >= 0.01 {
            self.shake_velocity += self.shake * -50.0 * dt;
        } else {
            self.shake = 0.0;
        }
    }

    /// 0x701590 moves the camera by the displacement through the transposed
    /// rotation: its first axis comes out as (-sin pitch, cos pitch, 0).
    fn shake_offset(&self) -> Vec3 {
        let (s, c) = self.pitch.sin_cos();
        Vec3::new(-s, c, 0.0) * self.shake
    }

    /// 0x7005F0 (through 0x7010F0 for a relative zoom): the zoom clamped to
    /// the gameplay range (0x6FE470), the requested value stored to UVar
    /// CameraScaleZoom (0x40E0A0).
    fn set_zoom_7005f0(&mut self, value: f32) {
        if !value.is_finite() {
            return;
        }
        self.zoom = value.clamp(ZOOM_MIN, ZOOM_MAX);
        self.scale_zoom = value;
    }
}

fn any_editbox_focused(w: &aa_ui::widget::Widget) -> bool {
    (w.class == aa_ui::widget::WidgetClass::Editbox
        && w.flags & aa_ui::state::widget_flag::EDIT_FOCUS != 0)
        || w.children.iter().any(any_editbox_focused)
}

/// The scroll keys held (1 up, 2 down, 4 left, 8 right), for either camera, and
/// whether one of them went down just now: the arrows, and W A S D with `wasd`.
fn pan_keys(keys: &ButtonInput<KeyCode>, wasd: bool) -> (u32, bool) {
    const KEYS: [(KeyCode, u32); 8] = [
        (KeyCode::ArrowLeft, 4),
        (KeyCode::ArrowRight, 8),
        (KeyCode::ArrowUp, 1),
        (KeyCode::ArrowDown, 2),
        (KeyCode::KeyA, 4),
        (KeyCode::KeyD, 8),
        (KeyCode::KeyW, 1),
        (KeyCode::KeyS, 2),
    ];
    let keys_on = &KEYS[..if wasd { 8 } else { 4 }];
    let held = keys_on.iter().filter(|(k, _)| keys.pressed(*k)).fold(0, |a, (_, bit)| a | bit);
    (held, keys_on.iter().any(|(k, _)| keys.just_pressed(*k)))
}

fn cursor_edge(cursor: Option<(Vec2, Vec2)>) -> Vec2 {
    let Some((c, size)) = cursor else { return Vec2::ZERO };
    let axis = |p, extent| if p >= extent - 1.0 { 1.0 } else if p <= 0.0 { -1.0 } else { 0.0 };
    Vec2::new(axis(c.x, size.x), -axis(c.y, size.y))
}

/// Screen edges override only the corresponding keyboard axis.
fn modern_pan_input(key_bits: u32, edge: Vec2) -> Vec2 {
    let mut s = Vec2::ZERO;
    if key_bits & 4 != 0 {
        s.x -= 1.0;
    }
    if key_bits & 8 != 0 {
        s.x += 1.0;
    }
    if key_bits & 1 != 0 {
        s.y += 1.0;
    }
    if key_bits & 2 != 0 {
        s.y -= 1.0;
    }
    if edge.x != 0.0 {
        s.x = edge.x;
    }
    if edge.y != 0.0 {
        s.y = edge.y;
    }
    s.normalize_or_zero()
}

/// Project a normalized screen-plane pan direction onto native ground (X, Y) along `yaw`.
fn modern_pan_ground_delta(dir: Vec2, yaw: f32, dist: f32) -> Vec2 {
    let (sy, cy) = yaw.sin_cos();
    // Native ground forward = (sin yaw, cos yaw), right = (cos yaw, -sin yaw).
    Vec2::new(dir.x * cy + dir.y * sy, dir.y * cy - dir.x * sy) * dist
}

/// Integral of min(speed + acceleration * t, cap), including the frame
/// that crosses the speed cap. A long frame covers the same ground as
/// several short ones.
fn pan_distance(speed: f32, acceleration: f32, cap: f32, elapsed: f32, dt: f32) -> f32 {
    let start = speed + acceleration * elapsed;
    let end = start + acceleration * dt;
    let (lo, hi) = (start.min(end), start.max(end));
    let mean = if hi <= cap {
        (lo + hi) * 0.5
    } else if lo >= cap {
        cap
    } else {
        cap - 0.5 * (cap - lo) * (cap - lo) / (hi - lo)
    };
    mean * dt
}

/// A wheel notch or reset eases in over a short interval. Finish on the
/// exact target instead of continuing to round tiny increments indefinitely.
fn modern_ease(value: f32, target: f32, dt: f32) -> f32 {
    if value == target || dt == 0.0 {
        return value;
    }
    let next = value + (target - value) * -(-32.0 * dt).exp_m1();
    if (target - next).abs() < 1.0e-5 { target } else { next }
}

/// Reverse from the displayed distance so an unfinished ease never
/// pulls the camera against the next wheel input.
fn modern_wheel_zoom(current: f32, target: f32, lines: f32) -> f32 {
    let from = if (target - current) * lines > 0.0 { current } else { target };
    (from - lines * 0.14 * from.max(0.75)).clamp(MODERN_ZOOM_MIN, MODERN_ZOOM_MAX)
}

/// Integrate held zoom keys at 1.35 * max(zoom, 0.75) per second,
/// including frames that cross the constant-speed threshold.
fn modern_key_zoom(zoom: f32, seconds: f32) -> f32 {
    let scale = zoom / 0.75;
    let from = if scale > 1.0 { scale.ln() } else { scale - 1.0 };
    let to = from + 1.35 * seconds;
    let next = if to > 0.0 { to.exp() } else { to + 1.0 };
    (0.75 * next).clamp(MODERN_ZOOM_MIN, MODERN_ZOOM_MAX)
}

#[allow(clippy::too_many_arguments)]
pub fn update(
    time: Res<Time<Virtual>>,
    clock: Option<Res<crate::session::PresentationClock>>,
    scripted: Option<Res<crate::ui::script::Script>>,
    keys: Res<ButtonInput<KeyCode>>,
    logical: Res<ButtonInput<bevy::input::keyboard::Key>>,
    mouse: Res<ButtonInput<MouseButton>>,
    mut wheel: MessageReader<MouseWheel>,
    windows: Query<&Window, With<PrimaryWindow>>,
    ground: Option<Res<Ground>>,
    battle: Option<Res<Battle>>,
    settings: Option<Res<VisualSettings>>,
    modern_state: Option<Res<crate::ui::modern::ModernUiState>>,
    mut front: Option<ResMut<crate::ui::front::Front>>,
    mut requests: ResMut<CameraRequests>,
    mut cameras: Query<(&mut NativeCamera, &mut Transform, &mut Projection)>,
) {
    let _profile = crate::frame_profile::span(crate::frame_profile::CAMERA);
    let presentation = battle.is_none();
    // Each schedule has its own MessageReader. Wheel events and one-shot
    // requests are handled only by the full gameplay frame.
    if presentation {
        wheel.clear();
        if !requests.view.ready || requests.view.cutscene || !requests.script.is_empty()
            || requests.look_at.is_some() || requests.zoom.is_some()
        {
            return;
        }
    }
    let CameraRequests { look_at, zoom, blocked, script, view } = &mut *requests;
    let blocked = *blocked;
    if let Some(b) = &battle {
        view.ready = true;
        view.has_selection = !b.selection.is_empty();
        view.cutscene = aa_play::triggers::cutscene(&b.world);
        view.sync_base(b.world.map.native_terrain.as_deref());
    }
    let modern_pov = settings.as_deref().is_some_and(VisualSettings::modern_camera);
    let wasd_pan = settings.as_deref().is_some_and(VisualSettings::wasd_pan_active);
    let modern_fov_deg = settings
        .as_deref()
        .map_or(40.0, |s| s.modern_fov_deg.clamp(32.0, 55.0));
    // UVars (Data/UVars.tgi, options-dialog overrides)
    let uv = |name: &str, default: f32| front.as_ref().map(|f| f.ui.uvars.get_f32(name)).filter(|v| v.is_finite() && *v != 0.0).unwrap_or(default);
    let speed = uv("CameraScrollSpeed", 2.0);
    let accel = front.as_ref().map(|f| f.ui.uvars.get_f32("CameraScrollAcceleration")).unwrap_or(4.0);
    let speed_max = uv("CameraScrollSpeedMax", 10.0);
    let pad = front.as_ref().map(|f| f.ui.uvars.get_f32("CameraScrollEdgePadding")).unwrap_or(10.0);
    let scale_pan = uv("CameraScalePan", 10.0);
    // UVar 34 CameraScaleZoom (UVars.tgi 0.5, or the profile's last zoom)
    let scale_zoom_uvar = front.as_ref().map(|f| f.ui.uvars.get_f32("CameraScaleZoom")).filter(|v| v.is_finite());
    // the rotation's UVars (UVar table +0xB4, +0x30, +0x2C, +0x38)
    let uv_any = |name: &str, default: f32| front.as_ref().map(|f| f.ui.uvars.get_f32(name)).filter(|v| v.is_finite()).unwrap_or(default);
    let free_yaw = front.as_ref().is_some_and(|f| f.ui.uvars.get_bool("CameraRotate"));
    let scale_yaw = uv_any("CameraScaleYaw", 10.0);
    let scale_pitch = uv_any("CameraScalePitch", 10.0);
    let rotate_speed = uv_any("CameraRotateSpeed", 0.5);
    // the UI takes the keyboard while an edit box has focus or a dialog/settings menu is up
    let ui_busy = front.as_ref().is_some_and(|f| {
        f.ui.message_box.is_some()
            || f.options_open()
            || f.hud.as_ref().is_some_and(|h| h.menu_open())
            || any_editbox_focused(&f.ui.root)
    }) || modern_state.as_deref().is_some_and(|m| m.settings_open);
    // Both halves of a split schedule consume only this display frame's
    // virtual delta. Rounding each full update up to 10 ms made the pan
    // accelerate faster whenever the simulation worker returned sooner.
    let split = presentation || (clock.is_some() && battle.as_ref().is_some_and(|b| b.parallel_local));
    let real_dt = time.delta_secs().clamp(0.0, 0.1);
    let dt_us = (time.delta_secs() * 1.0e6).clamp(if split { 0.0 } else { 10_000.0 }, 100_000.0);
    let ms = if split { dt_us / 1000.0 } else { (dt_us / 1000.0).trunc() };
    // one 0x5EFCCC "deltazoom" command per wheel message (delta / 1200)
    let notches: Vec<f32> = wheel
        .read()
        .map(|e| match e.unit {
            MouseScrollUnit::Line => e.y,
            MouseScrollUnit::Pixel => e.y / 120.0,
        })
        .filter(|n| *n != 0.0)
        .collect();
    let window = windows.single().ok();
    let aspect = window
        .filter(|w| w.height() > 0.0)
        .map_or(16.0 / 9.0, |w| w.width() / w.height());
    let cursor = window.and_then(|w| {
        // A late gameplay update must use the same cursor as the intervening
        // presentations, or a stale UI sample can rewind a drag by one frame.
        let pos = if presentation || (modern_pov && split && scripted.is_none()) {
            w.physical_cursor_position()
        } else {
            front.as_ref().and_then(|f| f.pointer.pos).or(w.physical_cursor_position())
        };
        pos.map(|c| (c, Vec2::new(w.physical_width() as f32, w.physical_height() as f32)))
    });
    // UI hit-testing runs only on gameplay frames. Continue active scrolls
    // and drags, but never start a new one from a stale UI hit-test.
    let over_world = !presentation && front.as_ref().is_none_or(|f| !f.pointer_over_ui);
    let has_selection = view.has_selection;
    let proj_key = (modern_pov, modern_fov_deg.to_bits(), aspect.to_bits());
    let proj_changed = view.projection != Some(proj_key);
    view.projection = Some(proj_key);
    // 0x6FEDB0 -> 0x6FF288: the target stands on the world's HEIGHT_MAP (0x550210),
    // without the mountain overlay.
    let height = |p: Vec2| -> f32 {
        if let Some(b) = &battle {
            return match &b.world.map.native_terrain {
                Some(terrain) => terrain.base_height(p.x, p.y),
                None => b.world.map.height_at(p),
            };
        }
        if let Some(base) = &view.base {
            return base.base_height(p.x, p.y);
        }
        ground.as_ref().map(|g| (g.0)(p.x, -p.y)).unwrap_or(0.0)
    };
    for (mut cam, mut transform, mut projection) in &mut cameras {
        if presentation && (!cam.placed || cam.moving.is_some() || cam.follow.is_some()) {
            continue;
        }
        let start_xy = cam.target.truncate();
        // Keep projection & mode state synchronized live when toggling Modern <-> Legacy.
        let mode_switched = cam.modern_active != modern_pov;
        cam.modern_active = modern_pov;
        cam.modern_fov_deg = modern_fov_deg;
        if proj_changed || mode_switched {
            *projection = if modern_pov {
                Projection::custom(NativeProjection::modern(modern_fov_deg, aspect))
            } else {
                Projection::custom(NativeProjection::new())
            };
        }
        if mode_switched {
            cam.rotate = None;
            cam.modern_drag = None;
            if modern_pov {
                cam.goal_target = cam.target.truncate().as_dvec2();
                cam.goal_zoom = cam.zoom.clamp(MODERN_ZOOM_MIN, MODERN_ZOOM_MAX);
                cam.goal_yaw = cam.yaw;
                cam.pitch_offset = 0.0;
                cam.goal_pitch_offset = 0.0;
                cam.pitch = MODERN_DEFAULT_PITCH_DEG.to_radians();
            } else {
                cam.zoom = cam.zoom.clamp(ZOOM_MIN, ZOOM_MAX);
                cam.pitch = PITCH_DEG.to_radians();
                if !free_yaw {
                    cam.yaw = YAW_DEG.to_radians();
                }
            }
        }
        if !cam.placed {
            // the game starts on the local kingdom's start location
            // (4F61A0 -> 43F0A0 LookAt), else on its first building
            if let Some(b) = &battle {
                cam.map = Vec2::new(b.world.map.width as f32 * b.world.map.cell_size, b.world.map.height as f32 * b.world.map.cell_size);
                let hq = b.world.actors.iter().find(|a| a.kingdom == Some(b.local) && !a.removed && b.world.data.def(a.def).class == Some(aa_play::DefClass::Building)).map(|a| a.pos.truncate());
                if let Some(p) = start_location(&b.world, b.local).or(hq) {
                    cam.look_at(p, pad);
                }
            }
            // 0x43FB44 -> 0x7010D0: the reset 0x700E30, then 0x7005F0 with UVar
            // CameraScaleZoom: every battle opens at the profile's last zoom,
            // clamped to the gameplay range (Data/UVars.tgi holds 0.5, so a
            // fresh profile opens at 0.7; the QA profile holds 2.1)
            if let Some(s) = scale_zoom_uvar {
                if modern_pov {
                    // Open Modern battles at an inviting tactical zoom (default ~1.0)
                    // rather than pinning a fresh profile's 0.5 UVar right onto the ground.
                    let start_zoom = if s <= 0.55 { ZOOM_DEFAULT } else { s.clamp(MODERN_ZOOM_MIN, MODERN_ZOOM_MAX) };
                    cam.zoom = start_zoom;
                    cam.goal_zoom = start_zoom;
                    cam.scale_zoom = s;
                    cam.pitch = MODERN_DEFAULT_PITCH_DEG.to_radians();
                } else {
                    cam.set_zoom_7005f0(s);
                }
            } else if modern_pov {
                cam.zoom = ZOOM_DEFAULT;
                cam.goal_zoom = ZOOM_DEFAULT;
                cam.pitch = MODERN_DEFAULT_PITCH_DEG.to_radians();
            }
            cam.goal_target = cam.target.truncate().as_dvec2();
            cam.goal_yaw = cam.yaw;
            cam.pitch_offset = 0.0;
            cam.goal_pitch_offset = 0.0;
            cam.placed = true;
        }
        // the scripted camera (ui/objectives.rs)
        let cutscene = view.cutscene;
        let view_now = battle.as_ref().map_or(0.0, |b| b.world.time + crate::session::tick_fraction(b) * aa_play::DT);
        let real_now = time.elapsed_secs();
        let limit = limits(cutscene, free_yaw || modern_pov, ZOOM_SCRIPT_MIN, ZOOM_SCRIPT_MAX);
        for request in std::mem::take(script) {
            match &request {
                ScriptRequest::Move { at, .. } => {
                    let ground = height(*at);
                    cam.move_to(&request, view_now, real_now, ground);
                }
                ScriptRequest::Follow(u) => cam.follow = Some(*u),
                ScriptRequest::Shake(v) => {
                    if *v > 0.0 {
                        cam.shake_velocity += *v;
                    }
                }
                ScriptRequest::Store => cam.stored_zoom = cam.zoom,
                ScriptRequest::Restore => {
                    cam.yaw = YAW_DEG.to_radians();
                    cam.goal_yaw = cam.yaw;
                    cam.pitch_offset = 0.0;
                    cam.goal_pitch_offset = 0.0;
                    let z = cam.stored_zoom;
                    if modern_pov {
                        cam.zoom = z.clamp(MODERN_ZOOM_MIN, MODERN_ZOOM_MAX);
                        cam.goal_zoom = cam.zoom;
                        cam.pitch = MODERN_DEFAULT_PITCH_DEG.to_radians();
                    } else {
                        cam.pitch = PITCH_DEG.to_radians();
                        cam.set_zoom_7005f0(z);
                    }
                    cam.stored_zoom = ZOOM_DEFAULT;
                }
            }
        }
        let track = !(cutscene && cam.moving.is_some());
        let was_moving = cam.moving.is_some();
        cam.step_move(view_now, real_now, limit, track, &height);
        if was_moving {
            cam.goal_target = cam.target.truncate().as_dvec2();
            cam.goal_zoom = cam.zoom;
            cam.goal_yaw = cam.yaw;
        }
        if cam.moving.is_none() {
            // +2D0: the actor's point (0x6FF130), until it is gone
            if let (Some(u), Some(b)) = (cam.follow, battle.as_ref()) {
                let at = match u {
                    aa_play::Unit::Actor(a) => b.world.actor(a).filter(|x| x.alive && !x.removed).map(|x| x.pos.truncate()),
                    aa_play::Unit::Org(o) => b.world.orgs.get(o as usize).filter(|x| x.alive).map(|_| aa_play::supply::org_position(&b.world, o)),
                };
                match at {
                    Some(p) => cam.look_at(p, pad),
                    None => cam.follow = None,
                }
            }
        }
        cam.step_shake(time.delta_secs());
        let zoom_before = cam.zoom;
        let mut stored = None;
        if let Some(p) = look_at.take() {
            cam.look_at(p, pad);
        }
        if let Some(z) = zoom.take() {
            if modern_pov {
                if z.is_finite() {
                    cam.goal_zoom = z.clamp(MODERN_ZOOM_MIN, MODERN_ZOOM_MAX);
                    cam.scale_zoom = z;
                    stored = Some(cam.scale_zoom);
                }
            } else {
                cam.set_zoom_7005f0(z);
                stored = Some(cam.scale_zoom);
            }
        }
        // 5C92F0 / 5CD320 run the scroller and the impulses only while the
        // application is active (App+34 bit 1, window activation)
        let active = window.is_none_or(|w| w.focused);
        use bevy::input::keyboard::Key;
        let alt = keys.pressed(KeyCode::AltLeft) || keys.pressed(KeyCode::AltRight);
        let ctrl = keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight);
        let (held, pressed_anew) = pan_keys(&keys, wasd_pan && !ctrl && !alt);
        cam.dropped_keys &= held;

        if cutscene {
            cam.modern_drag = None;
            cam.rotate = None;
            cam.scrolling = false;
            cam.goal_target = cam.target.truncate().as_dvec2();
            cam.goal_zoom = cam.zoom;
            cam.goal_yaw = cam.yaw;
            cam.pitch_offset = 0.0;
            cam.goal_pitch_offset = 0.0;
        }
        if modern_pov {
            // Modern direct controls. Only discrete commands need smoothing.
            let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
            if !cutscene && active && !ui_busy && over_world {
                if mouse.just_pressed(MouseButton::Middle) {
                    cam.modern_drag = Some(ModernOrbitDrag { last: cursor.map(|(c, _)| c), via_alt_left: false });
                    cam.scrolling = false;
                } else if alt && mouse.just_pressed(MouseButton::Left) {
                    cam.modern_drag = Some(ModernOrbitDrag { last: cursor.map(|(c, _)| c), via_alt_left: true });
                    cam.scrolling = false;
                }
            }
            if let Some(drag) = &cam.modern_drag {
                let released = if drag.via_alt_left {
                    !mouse.pressed(MouseButton::Left) || !alt
                } else {
                    !mouse.pressed(MouseButton::Middle)
                };
                if released || !active || blocked || ui_busy {
                    cam.modern_drag = None;
                }
            }
            if !cutscene && active && !blocked {
                let drag_delta = match (cam.modern_drag.as_mut(), cursor) {
                    (Some(drag), Some((c, _))) => {
                        let delta = drag.last.map(|prev| c - prev);
                        drag.last = Some(c);
                        delta
                    }
                    (Some(drag), None) => {
                        drag.last = None;
                        None
                    }
                    _ => None,
                };
                if let Some(delta) = drag_delta && cam.moving.is_none() {
                    let sens_x = (rotate_speed.max(0.25) * 0.011).clamp(0.003, 0.012);
                    cam.turn_modern(-delta.x * sens_x, delta.y * 0.0042);
                }
            }
            if !cutscene && !blocked && !ui_busy && active && cam.moving.is_none() {
                // Arrow keys, W A S D when they are on, and the screen's edges.
                let edge = cursor_edge(cursor);
                cam.modern_edge = if cam.modern_drag.is_some() {
                    Vec2::ZERO
                } else if presentation && cam.scrolling {
                    // Keep a held edge even alongside a key. Leaving it
                    // stops that axis immediately. A fresh edge waits for UI.
                    let old = cam.modern_edge;
                    Vec2::new(if edge.x == old.x { old.x } else { 0.0 }, if edge.y == old.y { old.y } else { 0.0 })
                } else if over_world || (cam.scrolling && held == 0) {
                    edge
                } else {
                    Vec2::ZERO
                };
                let dir = modern_pan_input(held, cam.modern_edge);
                if dir != Vec2::ZERO {
                    if !cam.scrolling {
                        cam.scroll_acc = 0.0;
                        cam.scrolling = true;
                    }
                    let travel = pan_distance(speed, accel, speed_max, cam.scroll_acc * 1.0e-6, real_dt);
                    cam.scroll_acc += real_dt * 1.0e6;
                    let zoom_scale = (0.65 + 0.55 * cam.zoom).clamp(0.7, 2.0);
                    cam.pan_modern(dir, travel * scale_pan * zoom_scale, pad);
                } else if cam.scrolling {
                    cam.scrolling = false;
                }

                // Smooth scroll-wheel zoom.
                if over_world {
                    for &n in &notches {
                        if !n.is_finite() || n == 0.0 { continue; }
                        let next = modern_wheel_zoom(cam.zoom, cam.goal_zoom, n);
                        cam.goal_zoom = next;
                        cam.scale_zoom = next;
                        stored = Some(next);
                    }
                }
                let closer = keys.pressed(KeyCode::PageUp) || keys.pressed(KeyCode::Numpad9);
                let farther = keys.pressed(KeyCode::PageDown) || keys.pressed(KeyCode::Numpad3);
                if closer != farther && real_dt > 0.0 {
                    let next = modern_key_zoom(cam.zoom, if closer { -real_dt } else { real_dt });
                    cam.zoom = next;
                    cam.goal_zoom = next;
                    cam.scale_zoom = cam.goal_zoom;
                    stored = Some(cam.goal_zoom);
                }

                // 360-degree smooth keyboard orbit: Q/E (with Alt or when no unit is selected) and Numpad 4/6.
                let qe_orbit_ok = !ctrl && !shift && (alt || !has_selection);
                let orbit_rate = (scale_yaw * speed * DEG2RAD).clamp(0.8, 2.4) * real_dt;
                let numpad = |code: KeyCode, digit: &'static str| keys.pressed(code) && logical.pressed(Key::Character(digit.into()));
                let left = (qe_orbit_ok && keys.pressed(KeyCode::KeyQ)) || numpad(KeyCode::Numpad4, "4");
                let right = (qe_orbit_ok && keys.pressed(KeyCode::KeyE)) || numpad(KeyCode::Numpad6, "6");

                // Keyboard pitch tilt (Numpad 8/2).
                let tilt_rate = (scale_pitch * speed * DEG2RAD * 0.75).clamp(0.5, 1.8) * real_dt;
                let up = numpad(KeyCode::Numpad8, "8");
                let down = numpad(KeyCode::Numpad2, "2");
                cam.turn_modern((left as i8 - right as i8) as f32 * orbit_rate, (up as i8 - down as i8) as f32 * tilt_rate);

                // Reset Angle hotkey: Numpad 5 OR Backspace.
                if (keys.just_pressed(KeyCode::Numpad5) && logical.pressed(Key::Character("5".into())))
                    || keys.just_pressed(KeyCode::Backspace)
                {
                    cam.reset_modern_angles();
                    stored = Some(cam.scale_zoom);
                }

                // Home / End closest / farthest zoom.
                if keys.just_pressed(KeyCode::Home) || logical.just_pressed(Key::Home) {
                    cam.goal_zoom = MODERN_ZOOM_MIN;
                    cam.scale_zoom = MODERN_ZOOM_MIN;
                    stored = Some(MODERN_ZOOM_MIN);
                }
                if keys.just_pressed(KeyCode::End) || logical.just_pressed(Key::End) {
                    cam.goal_zoom = MODERN_ZOOM_MAX;
                    cam.scale_zoom = MODERN_ZOOM_MAX;
                    stored = Some(MODERN_ZOOM_MAX);
                }
            } else if cam.scrolling {
                cam.scrolling = false;
            }

            // Pan and drag already applied this frame, with no coast on release.
            if !cutscene && cam.moving.is_none() {
                cam.zoom = modern_ease(cam.zoom, cam.goal_zoom, real_dt);
                cam.yaw = modern_ease(cam.yaw, cam.goal_yaw, real_dt);
                cam.pitch_offset = modern_ease(cam.pitch_offset, cam.goal_pitch_offset, real_dt);
                let base_pitch = MODERN_DEFAULT_PITCH_DEG.to_radians();
                cam.pitch = (base_pitch + cam.pitch_offset)
                    .clamp(MODERN_PITCH_MIN_DEG.to_radians(), MODERN_PITCH_MAX_DEG.to_radians());
            }
        } else {
            // --- LEGACY EXACT AA.EXE CAMERA CONTROLS ---
            // +button3 / -button3 (vworld): BeginCameraRotate 5C21C0 only with UVar
            // CameraRotate on or the cutscene camera (6FE9C0); 5CCEB0 needs a
            // non-zero rate and takes the UI's active state from the scroller
            // (5E0570), EndCameraRotate 5CC870 gives it back
            if !cutscene && active && !ui_busy && over_world && mouse.just_pressed(MouseButton::Middle) && free_yaw {
                let rate = rotate_speed * DEG2RAD;
                if rate != 0.0 {
                    cam.rotate = Some(RotateDrag { rate, last: None });
                    cam.scrolling = false;
                    cam.dropped_keys = held;
                }
            }
            if mouse.just_released(MouseButton::Middle) {
                cam.rotate = None;
            }
            // an arrow pressed anew starts the scroller (5CD560), ending the rotation
            if !cutscene && active && !ui_busy && pressed_anew {
                cam.rotate = None;
            }
            // 5C1AF0 -> 5CCF00 on each cursor move while the rotation is active:
            // 6FEBA0 turns the camera, 6FF200 puts the target back (a locked
            // camera, +214, does not turn)
            if !cutscene && active {
                let yaw = cam.yaw;
                let turned = match (cam.rotate.as_mut(), cursor) {
                    (Some(r), Some((c, _))) => r.mouse_move(c.x.floor() as i32, yaw),
                    _ => None,
                };
                if let Some(yaw) = turned.filter(|_| !blocked) {
                    cam.yaw = yaw;
                }
            }
            if !cutscene && !blocked && !ui_busy && active {
                // scroll bits: arrows (+left/+right/+up/+down) ...
                let bits = held & !cam.dropped_keys;
                let mut s = Vec2::ZERO;
                if bits & 4 != 0 {
                    s.x -= 1.0;
                }
                if bits & 8 != 0 {
                    s.x += 1.0;
                }
                if bits & 1 != 0 {
                    s.y += 1.0;
                }
                if bits & 2 != 0 {
                    s.y -= 1.0;
                }
                // ... and the outermost pixels (5CCC90); an edge only starts a
                // scroll with the world view under the cursor and no rotation
                // active (5CD420/5EFA80), an active scroller keeps taking it
                // (5CD410)
                let edge_counts = (over_world && cam.rotate.is_none()) || cam.scrolling || s != Vec2::ZERO;
                if let Some((c, size)) = cursor.filter(|_| edge_counts) {
                    if c.x <= 0.0 {
                        s.x = -1.0;
                    }
                    if c.x >= size.x - 1.0 {
                        s.x = 1.0;
                    }
                    if c.y <= 0.0 {
                        s.y = 1.0;
                    }
                    if c.y >= size.y - 1.0 {
                        s.y = -1.0;
                    }
                }
                if s != Vec2::ZERO {
                    if !cam.scrolling {
                        cam.scroll_acc = 0.0;
                        cam.scrolling = true;
                    }
                    // 5CD320 pans only with the cursor inside the client area
                    if cursor.is_some() {
                        cam.scroll_acc += dt_us;
                        let v = (speed + accel * cam.scroll_acc * 1.0e-6).min(speed_max);
                        let factor = v / speed;
                        let k = scale_pan * speed * ms / 1000.0;
                        let (sx, sy) = (factor * s.x * k, factor * s.y * k);
                        // 700500: along the camera's direction now (+114 / +118)
                        let d = cam.view_dir_now();
                        let next = Vec2::new(cam.target.x + sx * d.y + sy * d.x, cam.target.y + sy * d.y - sx * d.x);
                        cam.look_at(next, pad);
                    }
                } else if cam.scrolling {
                    cam.scrolling = false;
                }
                // zoom: each wheel message over the world (43BC80 -> 7010F0)
                if over_world {
                    for n in &notches {
                        let value = cam.zoom - n * 0.1;
                        cam.set_zoom_7005f0(value);
                        stored = Some(cam.scale_zoom);
                    }
                }
                // +zoomin / +zoomout impulses: pageup / pagedown, numpad-9 /
                // numpad-3 and their NumLock-off pageup / pagedown (5C29B0:
                // ms * CameraScaleZoom * CameraScrollSpeed * -/+0.001)
                let rate = ms * cam.scale_zoom * speed / 1000.0;
                if keys.pressed(KeyCode::PageUp) || keys.pressed(KeyCode::Numpad9) {
                    let value = cam.zoom - rate;
                    cam.set_zoom_7005f0(value);
                    stored = Some(cam.scale_zoom);
                }
                if keys.pressed(KeyCode::PageDown) || keys.pressed(KeyCode::Numpad3) {
                    let value = cam.zoom + rate;
                    cam.set_zoom_7005f0(value);
                    stored = Some(cam.scale_zoom);
                }
                // +yawleft / +yawright / +pitchup / +pitchdown on numpad-left,
                // -right, -up and -down, and DefaultAngles on numpad-5: the
                // numpad's own key codes, sent only with NumLock on (the logical
                // key is then the digit); each impulse tick runs 5C2090 / 5C20F0
                let numpad = |code: KeyCode, digit: &'static str| keys.pressed(code) && logical.pressed(Key::Character(digit.into()));
                // Integer rotation impulses must retain sub-millisecond
                // fractions across display frames at high refresh rates.
                let ticks = if split {
                    let start = time.elapsed().saturating_sub(time.delta());
                    (time.elapsed().as_millis() - start.as_millis()).min(100) as u32
                } else {
                    ms as u32
                };
                for (code, digit, direction) in [(KeyCode::Numpad4, "4", 1.0f32), (KeyCode::Numpad6, "6", -1.0)] {
                    if numpad(code, digit) {
                        let yaw = yaw_5c2090(cam.yaw, direction, ticks, scale_yaw, speed);
                        cam.yaw_700440(yaw, limit);
                    }
                }
                for (code, digit, direction) in [(KeyCode::Numpad8, "8", 1.0f32), (KeyCode::Numpad2, "2", -1.0)] {
                    if numpad(code, digit) {
                        let pitch = pitch_5c20f0(cam.pitch, direction, ticks, scale_pitch, speed, PITCH_RANGE_DEG, PITCH_MIN_DEG);
                        cam.pitch_7004a0(pitch, limit);
                    }
                }
                if keys.just_pressed(KeyCode::Numpad5) && logical.pressed(Key::Character("5".into())) {
                    cam.default_angles_43bb10(limit);
                    stored = Some(cam.scale_zoom);
                }
                // ZoomMin / ZoomMax (43BC20 / 43BC50): home / end and the
                // NumLock-off numpad-home / numpad-end (the logical keys)
                if keys.just_pressed(KeyCode::Home) || logical.just_pressed(Key::Home) {
                    cam.set_zoom_7005f0(ZOOM_MIN);
                    stored = Some(cam.scale_zoom);
                }
                if keys.just_pressed(KeyCode::End) || logical.just_pressed(Key::End) {
                    cam.set_zoom_7005f0(ZOOM_MAX);
                    stored = Some(cam.scale_zoom);
                }
            } else if cam.scrolling {
                cam.scrolling = false;
            }
        }
        static CAMLOG: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let camlog = *CAMLOG.get_or_init(|| std::env::var_os("AA_UI_CAMLOG").is_some());
        if cam.zoom != zoom_before && camlog {
            info!("camera zoom {zoom_before} -> {} (wheel {notches:?}, pgup {}, pgdn {}, scale {})", cam.zoom, keys.pressed(KeyCode::PageUp), keys.pressed(KeyCode::PageDown), cam.scale_zoom);
        }
        // 7005F0 -> 40E0A0: the requested zoom becomes UVar CameraScaleZoom
        if let (Some(value), Some(front)) = (stored, front.as_mut()) {
            let uvars = &mut front.ui.uvars;
            if uvars.store_camera_scale_zoom_34(value.to_bits()).is_err() {
                uvars.set_f32("CameraScaleZoom", value);
            }
        }
        // the target follows the ground (ground-tracking byte +0x33C), but for
        // a scripted move in cutscene mode (0x6FE670)
        // Presentation frames have the same terrain revision as the last
        // gameplay frame. Keep a stationary camera's last ground sample,
        // including maps whose renderer exposes a different surface.
        if track && !(modern_pov && presentation && cam.target.truncate() == start_xy) {
            let z = height(cam.target.truncate());
            if cam.target.z != z {
                cam.target.z = z;
            }
        }
        let offset = cam.shake_offset();
        let eye = cam.eye() + offset;
        static CAMLOG_EYE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if *CAMLOG_EYE.get_or_init(|| std::env::var_os("AA_UI_CAMLOG").is_some())
            && (time.elapsed_secs() * 2.0).fract() < time.delta_secs() * 2.0
        {
            info!("camera target {:?} zoom {} eye {:?}", cam.target, cam.zoom, eye);
        }
        let next_tf = Transform::from_translation(to_render(eye)).looking_at(to_render(cam.target + offset), Vec3::Y);
        if *transform != next_tf {
            *transform = next_tf;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reversing_wheel_tracks_the_new_input_immediately() {
        assert!(modern_wheel_zoom(1., 1.8, 1.) < 1.);
        assert!(modern_wheel_zoom(1., 0.6, -1.) > 1.);
        assert!(modern_wheel_zoom(1., 1.8, -1.) > 1.8);
        assert_eq!(modern_wheel_zoom(1., 1., 12.), MODERN_ZOOM_MIN);
    }

    #[test]
    fn presentation_frames_share_damping_without_replaying_wheel_or_unlocking_orbit() {
        let mut app = App::new();
        app.init_resource::<Time<Virtual>>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<bevy::input::keyboard::Key>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<CameraRequests>()
            .init_resource::<VisualSettings>()
            .add_message::<MouseWheel>()
            .add_systems(Update, update)
            .add_systems(PostUpdate, update);
        let world = app.world_mut();
        world.resource_mut::<Time<Virtual>>().advance_by(std::time::Duration::from_millis(5));
        let mut battle = Battle::new(aa_play::World::empty(Default::default(), Default::default(), 1), 0);
        battle.selection.push(aa_play::Unit::Org(1));
        world.insert_resource(battle);
        let mut cam = NativeCamera::new(Vec3::new(100., 100., 0.), Vec2::splat(512.));
        cam.placed = true;
        let id = world.spawn((cam, Transform::default(), Projection::custom(NativeProjection::new()))).id();
        world.write_message(MouseWheel {
            window: Entity::PLACEHOLDER, x: 0., y: 1., unit: MouseScrollUnit::Line,
            phase: bevy::input::touch::TouchPhase::Moved,
        });
        world.resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyQ);
        world.resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyW);
        world.run_schedule(Update);
        let first = world.get::<NativeCamera>(id).unwrap().clone();
        assert!(first.goal_zoom < 1.);
        world.remove_resource::<Battle>();
        world.run_schedule(PostUpdate);
        let next = world.get::<NativeCamera>(id).unwrap();
        assert_eq!(next.goal_zoom, first.goal_zoom);
        assert!(next.zoom < first.zoom);
        assert_ne!(next.target, first.target);
        assert_eq!(next.goal_yaw, first.goal_yaw);
        assert!((next.scroll_acc - first.scroll_acc - 5000.).abs() < 0.1);
        let held = next.target;
        world.resource_mut::<CameraRequests>().look_at = Some(Vec2::splat(300.));
        world.run_schedule(PostUpdate);
        assert_eq!(world.get::<NativeCamera>(id).unwrap().target, held);
        assert!(world.resource::<CameraRequests>().look_at.is_some());
    }

    #[test]
    fn split_pan_keeps_held_key_and_edge_and_counts_each_frame_once() {
        use std::time::Duration;
        let mut app = App::new();
        app.init_resource::<Time<Virtual>>()
            .init_resource::<Time>()
            .init_resource::<crate::session::PresentationClock>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<bevy::input::keyboard::Key>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<CameraRequests>()
            .init_resource::<VisualSettings>()
            .add_message::<MouseWheel>()
            .add_systems(Update, update)
            .add_systems(PostUpdate, update);
        let world = app.world_mut();
        let mut battle = Battle::new(aa_play::World::empty(Default::default(), Default::default(), 1), 0);
        battle.parallel_local = true;
        battle.speed = 4.;
        world.insert_resource(battle);
        let mut window = Window { focused: true, ..default() };
        let right = window.physical_width() as f32 - 1.;
        window.set_physical_cursor_position(Some(Vec2::new(right, 120.).as_dvec2()));
        let window = world.spawn((window, PrimaryWindow)).id();
        let mut cam = NativeCamera::new(Vec3::new(100., 100., 0.), Vec2::splat(512.));
        cam.placed = true;
        cam.yaw = 0.;
        let id = world.spawn((cam, Transform::default(), Projection::custom(NativeProjection::new()))).id();
        world.resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::ArrowUp);
        let dt = Duration::from_millis(2);
        world.resource_mut::<Time<Virtual>>().advance_by(dt);
        world.run_schedule(Update);
        let mut prev = world.get::<NativeCamera>(id).unwrap().goal_target;
        assert!(prev.x > 100. && prev.y > 100.);
        world.resource_mut::<ButtonInput<KeyCode>>().clear();
        let battle = world.remove_resource::<Battle>().unwrap();
        for _ in 0..4 {
            world.resource_mut::<Time<Virtual>>().advance_by(dt);
            world.run_schedule(PostUpdate);
            let next = world.get::<NativeCamera>(id).unwrap().goal_target;
            assert!(next.x > prev.x && next.y > prev.y);
            prev = next;
        }
        // Only the generic clock aggregates the four intervening frames.
        world.insert_resource(battle);
        world.resource_mut::<Time>().advance_by(dt * 5);
        world.resource_mut::<Time<Virtual>>().advance_by(dt);
        world.run_schedule(Update);
        let cam = world.get::<NativeCamera>(id).unwrap();
        assert!((cam.scroll_acc - 12_000.).abs() < 0.1);
        assert!(cam.pan_active());
        assert_eq!(cam.target.truncate(), cam.goal_target.as_vec2());
        let last = cam.goal_target;
        assert!(last.x > prev.x && last.y > prev.y);
        let battle = world.remove_resource::<Battle>().unwrap();
        // Moving to a different edge must not start a new axis before a
        // world hit-test. The arrow keeps working.
        world.get_mut::<Window>(window).unwrap().set_physical_cursor_position(Some(Vec2::new(0., 120.).as_dvec2()));
        world.resource_mut::<Time<Virtual>>().advance_by(dt);
        world.run_schedule(PostUpdate);
        let next = world.get::<NativeCamera>(id).unwrap().goal_target;
        assert_eq!(next.x, last.x);
        assert!(next.y > last.y);

        // Releasing the arrow must stop on the last displayed point. A
        // stationary presentation keeps the gameplay terrain's Z sample.
        world.insert_resource(battle);
        world.resource_mut::<ButtonInput<KeyCode>>().release(KeyCode::ArrowUp);
        world.get_mut::<Window>(window).unwrap().set_physical_cursor_position(Some(Vec2::new(130., 120.).as_dvec2()));
        world.resource_mut::<ButtonInput<MouseButton>>().press(MouseButton::Middle);
        world.run_schedule(Update);
        let cam = world.get::<NativeCamera>(id).unwrap();
        assert!(!cam.pan_active());
        let stopped = cam.target;
        assert_eq!(stopped.truncate(), next.as_vec2());

        // The same cursor position on the returning gameplay frame must
        // not apply the presentation frame's orbit delta again.
        let battle = world.remove_resource::<Battle>().unwrap();
        world.insert_resource(Ground(Box::new(|_, _| 777.)));
        world.resource_mut::<ButtonInput<MouseButton>>().clear();
        world.get_mut::<Window>(window).unwrap().set_physical_cursor_position(Some(Vec2::new(150., 130.).as_dvec2()));
        world.resource_mut::<Time<Virtual>>().advance_by(dt);
        world.run_schedule(PostUpdate);
        let cam = world.get::<NativeCamera>(id).unwrap();
        assert_eq!(cam.target, stopped);
        let (yaw, pitch) = (cam.yaw, cam.pitch);
        assert!((yaw + 0.11).abs() < 1.0e-5);
        assert!((pitch - MODERN_DEFAULT_PITCH_DEG.to_radians() - 0.042).abs() < 1.0e-5);
        world.insert_resource(battle);
        world.resource_mut::<Time<Virtual>>().advance_by(dt);
        world.run_schedule(Update);
        let cam = world.get::<NativeCamera>(id).unwrap();
        assert_eq!((cam.yaw, cam.pitch), (yaw, pitch));
    }

    #[test]
    fn modern_pan_retains_subpixel_steps_near_the_far_corner() {
        let mut cam = NativeCamera::new(Vec3::new(4000., 4000., 3.), Vec2::splat(4096.));
        cam.yaw = 0.;
        for _ in 0..4096 {
            cam.pan_modern(Vec2::X, 1. / 32768., 10.);
        }
        assert_eq!(cam.target, Vec3::new(4000.125, 4000., 3.));
        cam.pan_modern(Vec2::X, 300., 10.);
        assert_eq!(cam.target.x, 4091.);
        cam.pan_modern(Vec2::NEG_X, 1., 10.);
        assert_eq!(cam.target.x, 4090.);
    }

    #[test]
    fn modern_pan_and_zoom_are_consistent_across_uneven_display_frames() {
        let (mut elapsed, mut travel, mut zoom, mut wheel) = (1.98, 0., 0.82, 1.);
        for dt in [0.002, 0.023, 0.001, 0.054] {
            travel += pan_distance(2., 4., 10., elapsed, dt);
            elapsed += dt;
            zoom = modern_key_zoom(zoom, -dt);
            wheel = modern_ease(wheel, 1.5, dt);
        }
        assert!((travel - pan_distance(2., 4., 10., 1.98, 0.08)).abs() < 1.0e-6);
        assert!((zoom - modern_key_zoom(0.82, -0.08)).abs() < 1.0e-6);
        assert!((wheel - modern_ease(1., 1.5, 0.08)).abs() < 1.0e-6);
        assert!(wheel > 1.45);
    }

    #[test]
    fn camera_height_cache_tracks_deployment_brush_changes() {
        let mut view = CameraView::default();
        let mut terrain = aa_play::map::NativeTerrain {
            width: 2, height: 2, shift: 1, cell: 2., base: vec![1., 2., 3., 4.],
            overlay: vec![99.; 4], ..Default::default()
        };
        view.sync_base(Some(&terrain));
        let base = view.base.as_ref().unwrap();
        assert!(base.overlay.is_empty());
        assert_eq!(base.base_height(1., 1.), terrain.base_height(1., 1.));
        terrain.base[0] = 8.;
        terrain.changes.push([0, 0, 0, 0]);
        view.sync_base(Some(&terrain));
        assert_eq!(view.base.as_ref().unwrap().base_height(0., 0.), 8.);
        view.sync_base(None);
        assert!(view.base.is_none());
    }

    #[test]
    fn a_requested_zoom_is_clamped_and_stored_unclamped() {
        let mut cam = NativeCamera::new(Vec3::ZERO, Vec2::splat(1000.0));
        // above the gameplay range: the camera stops, the UVar keeps the request
        cam.set_zoom_7005f0(2.6);
        assert_eq!((cam.zoom, cam.scale_zoom), (ZOOM_MAX, 2.6));
        // 7010F0 is relative to the clamped zoom, not the stored request
        cam.set_zoom_7005f0(cam.zoom - 0.1);
        assert_eq!((cam.zoom, cam.scale_zoom), (ZOOM_MAX - 0.1, ZOOM_MAX - 0.1));
        cam.set_zoom_7005f0(0.1);
        assert_eq!((cam.zoom, cam.scale_zoom), (ZOOM_MIN, 0.1));
        // no native domain for a non-finite request: nothing changes
        cam.set_zoom_7005f0(f32::NAN);
        assert_eq!((cam.zoom, cam.scale_zoom), (ZOOM_MIN, 0.1));
    }

    #[test]
    fn a_scripted_move_goes_the_shorter_way_and_ends_at_its_values() {
        // 0x701110: -170 deg to +170 deg is 20 deg through the wrap
        let (a, b) = shorter_way((-170f32).to_radians(), 170f32.to_radians());
        assert!(((a - b).abs() - 20f32.to_radians()).abs() < 1e-3, "{a} {b}");
        // 0x7007B0: the sine ease
        assert_eq!(move_fraction(5.0, 0.0, 10.0, false), 0.5);
        assert!((move_fraction(5.0, 0.0, 10.0, true) - 0.5).abs() < 1e-5);
        assert!(move_fraction(2.5, 0.0, 10.0, true) < 0.25);
        assert_eq!(move_fraction(11.0, 0.0, 10.0, true), 1.0);
        assert_eq!(move_fraction(0.0, 0.0, 0.0, true), 1.0);
        let mut cam = NativeCamera::new(Vec3::new(10.0, 10.0, 0.0), Vec2::splat(1000.0));
        let request = ScriptRequest::Move { until: 2.0, realtime: false, at: Vec2::new(30.0, 50.0), zoom: 1.2, pitch: 0.5, yaw: 1.0, ease: false };
        cam.move_to(&request, 0.0, 0.0, 3.0);
        let flat = |_: Vec2| 3.0;
        // in cutscene mode the pose is free
        let limit = limits(true, false, 0.1, 1.5);
        cam.step_move(1.0, 0.0, limit, false, &flat);
        assert_eq!((cam.target.x, cam.target.y), (20.0, 30.0));
        assert!(cam.moving.is_some());
        cam.step_move(2.0, 0.0, limit, false, &flat);
        assert!(cam.moving.is_none());
        assert_eq!((cam.target.x, cam.target.y, cam.target.z), (30.0, 50.0, 3.0));
        assert!((cam.zoom - 1.2).abs() < 1e-5 && (cam.pitch - 0.5).abs() < 1e-5 && (cam.yaw % std::f32::consts::TAU - 1.0).abs() < 1e-5);
        // out of it the yaw, the pitch and the zoom range are the gameplay's
        let request = ScriptRequest::Move { until: 1.0, realtime: false, at: Vec2::ZERO, zoom: 5.0, pitch: 0.5, yaw: 1.0, ease: false };
        cam.move_to(&request, 0.0, 0.0, 0.0);
        cam.step_move(1.0, 0.0, limits(false, false, 0.1, 1.5), true, &flat);
        assert!((cam.yaw - YAW_DEG.to_radians()).abs() < 1e-5 && (cam.pitch - PITCH_DEG.to_radians()).abs() < 1e-5);
        assert_eq!(cam.zoom, ZOOM_MAX);
    }

    /// Rows the original's own camera code produced (research/phase8-camera-
    /// input, binary32 words, single precision): the camera's yaw +2BC -45 deg
    /// and pitch +2B8 40 deg, UVars CameraScrollSpeed 2, CameraScaleYaw and
    /// CameraScalePitch 10, the impulse's microseconds, and the yaw or pitch
    /// it handed to 0x6FF220.
    #[test]
    fn rotation_impulses_give_the_originals_words() {
        let w = f32::from_bits;
        let (yaw, pitch, speed, scale) = (w(3209236443), w(1060288706), w(1073741824), w(1092616192));
        for (direction, dt, expected) in [(1.0, 1176256512u32, 3209177879u32), (-1.0, 1182938453, 3209330145)] {
            let ms = (w(dt) * MILLI) as u32;
            assert_eq!(yaw_5c2090(yaw, direction, ms, scale, speed).to_bits(), expected);
        }
        // CameraPitch's range 10..80 and a CameraPitchMin of 15 in these rows
        for (direction, dt, expected) in [(1.0, 1176256512u32, 1060347270u32), (-1.0, 1182938453, 1060195004)] {
            let ms = (w(dt) * MILLI) as u32;
            let got = pitch_5c20f0(pitch, direction, ms, scale, speed, (w(1092616192), w(1117782016)), w(1097859072));
            assert_eq!(got.to_bits(), expected);
        }
        // the whole set of single-precision rows, where the fixture is at hand
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../research/phase8-camera-input/native-camera-input.json");
        let Ok(text) = std::fs::read_to_string(path) else { return };
        let fixture: serde_json::Value = serde_json::from_str(&text).unwrap();
        let word = |v: &serde_json::Value| v.as_u64().unwrap() as u32;
        let mut checked = 0;
        for row in fixture["sections"]["impulses"].as_array().unwrap() {
            let function = row["function"].as_str().unwrap();
            if row["precision"] != "Single24" || !["yawleft", "yawright", "PitchUp", "PitchDown"].contains(&function) {
                continue;
            }
            let camera = &row["camera"];
            let calls = row["calls"].as_array().unwrap();
            if camera["0x214"].as_u64().is_some_and(|v| v != 0) {
                // a locked camera never moves
                assert!(calls.is_empty());
                checked += 1;
                continue;
            }
            let (yaw, pitch) = (w(word(&camera["0x2bc"])), w(word(&camera["0x2b8"])));
            let ms = (w(word(&row["dt"])) * MILLI) as u32;
            let uvar = |o: &str| w(word(&row["uvars"][o]));
            let range = &row["pitch_avar"];
            let (got, index, current) = match function {
                "yawleft" => (yaw_5c2090(yaw, 1.0, ms, uvar("0x30"), uvar("0x18")), 3, yaw),
                "yawright" => (yaw_5c2090(yaw, -1.0, ms, uvar("0x30"), uvar("0x18")), 3, yaw),
                _ => {
                    let direction = if function == "PitchUp" { 1.0 } else { -1.0 };
                    let p = pitch_5c20f0(pitch, direction, ms, uvar("0x2c"), uvar("0x18"), (w(word(&range[1])), w(word(&range[2]))), w(word(&range[3])));
                    (p, 4, pitch)
                }
            };
            match calls.first() {
                Some(call) => assert_eq!(got.to_bits(), word(&call[1][index]), "{row}"),
                // 0x700440 / 0x7004A0 skip an unchanged value
                None => assert_eq!(got, current, "{row}"),
            }
            checked += 1;
        }
        // 12 rows each of yawleft and yawright, 36 each of PitchUp and PitchDown
        assert_eq!(checked, 96);
    }

    /// The middle-button rows of the same fixture: CameraRotateSpeed 0.5 and
    /// 1.5 degrees per pixel, the cursor steps and the yaw 0x6FEBA0 was given
    /// (from the camera's -45 deg each time).
    #[test]
    fn the_middle_button_turn_gives_the_originals_words() {
        let w = f32::from_bits;
        let yaw = w(3209236443);
        let mut r = RotateDrag { rate: w(1056964608) * DEG2RAD, last: None };
        assert_eq!(r.rate.to_bits(), 1007614517);
        assert_eq!(r.mouse_move(400, yaw), None);
        assert_eq!(r.mouse_move(410, yaw).map(f32::to_bits), Some(3210700531));
        assert_eq!(r.mouse_move(405, yaw).map(f32::to_bits), Some(3208504399));
        assert_eq!(r.mouse_move(405, yaw), None);
        assert_eq!(r.mouse_move(-20, yaw).map(f32::to_bits), Some(1077614955));
        let mut r = RotateDrag { rate: w(1071644672) * DEG2RAD, last: None };
        assert_eq!(r.mouse_move(100, yaw), None);
        assert_eq!(r.mouse_move(99, yaw).map(f32::to_bits), Some(3208724012));
        assert_eq!(r.mouse_move(300, yaw).map(f32::to_bits), Some(3235747398));
    }

    #[test]
    fn camera_rotate_frees_only_the_yaw_and_default_angles_reset_the_view() {
        let (yaw0, pitch0) = (YAW_DEG.to_radians(), PITCH_DEG.to_radians());
        assert_eq!((yaw0, pitch0), (YAW_DEG * DEG2RAD, PITCH_DEG * DEG2RAD));
        let mut cam = NativeCamera::new(Vec3::ZERO, Vec2::splat(1000.0));
        // CameraRotate off: 0x6FEA20 puts CameraYaw back
        let yaw = yaw_5c2090(cam.yaw, 1.0, 100, 10.0, 2.0);
        cam.yaw_700440(yaw, limits(false, false, 0.1, 1.5));
        assert_eq!(cam.yaw, yaw0);
        // on: the yaw turns, the pitch stays CameraPitch outside a cutscene
        let free = limits(false, true, 0.1, 1.5);
        cam.yaw_700440(yaw, free);
        assert_eq!(cam.yaw, yaw);
        let pitch = pitch_5c20f0(cam.pitch, 1.0, 100, 10.0, 2.0, PITCH_RANGE_DEG, PITCH_MIN_DEG);
        assert!(pitch > cam.pitch);
        cam.pitch_7004a0(pitch, free);
        assert_eq!((cam.yaw, cam.pitch), (yaw, pitch0));
        // a cutscene's camera takes any pitch from CameraPitchMin
        cam.pitch_7004a0(pitch, limits(true, true, 0.1, 1.5));
        assert_eq!(cam.pitch, pitch);
        // the option off again: the turned yaw stays until the next 0x6FF220
        cam.pitch_7004a0(pitch0, limits(false, false, 0.1, 1.5));
        assert_eq!((cam.yaw, cam.pitch), (yaw0, pitch0));
        // DefaultAngles: CameraYaw, CameraPitch and the default zoom, stored
        cam.yaw_700440(yaw, free);
        cam.set_zoom_7005f0(2.0);
        cam.default_angles_43bb10(free);
        assert_eq!((cam.yaw, cam.pitch, cam.zoom, cam.scale_zoom), (yaw0, pitch0, ZOOM_DEFAULT, ZOOM_DEFAULT));
    }

    #[test]
    fn the_shake_spring_rings_down() {
        let mut cam = NativeCamera::new(Vec3::ZERO, Vec2::splat(1000.0));
        cam.shake_velocity = 3.0;
        let mut peak = 0f32;
        for _ in 0..400 {
            cam.step_shake(1.0 / 60.0);
            peak = peak.max(cam.shake.abs());
        }
        assert!(peak > 0.1, "{peak}");
        assert_eq!(cam.shake, 0.0);
    }

    #[test]
    fn modern_projection_adapts_aspect_and_legacy_stays_fixed_4_3() {
        let mut legacy = NativeProjection::new();
        assert!(!legacy.is_modern());
        assert!((legacy.aspect_ratio() - 4.0 / 3.0).abs() < 1e-5);
        legacy.update(2560.0, 1440.0);
        // Legacy ignores window aspect to preserve original frustum.
        assert!((legacy.aspect_ratio() - 4.0 / 3.0).abs() < 1e-5);

        let mut modern = NativeProjection::modern(40.0, 16.0 / 9.0);
        assert!(modern.is_modern());
        assert!((modern.aspect_ratio() - 16.0 / 9.0).abs() < 1e-5);
        assert!((modern.fov_radians() - 40.0f32.to_radians()).abs() < 1e-5);
        assert_eq!(modern.far(), MODERN_FAR);
        // Updating to 21:9 ultrawide adapts cleanly with zero horizontal stretch.
        modern.update(3440.0, 1440.0);
        assert!((modern.aspect_ratio() - 3440.0 / 1440.0).abs() < 1e-5);
    }

    #[test]
    fn modern_zoom_keeps_steady_pitch_without_auto_tilt() {
        let near = modern_curve_pitch_rad(MODERN_ZOOM_MIN).to_degrees();
        let mid = modern_curve_pitch_rad(ZOOM_DEFAULT).to_degrees();
        let far = modern_curve_pitch_rad(MODERN_ZOOM_MAX).to_degrees();
        assert!((near - MODERN_DEFAULT_PITCH_DEG).abs() < 1e-4);
        assert!((mid - MODERN_DEFAULT_PITCH_DEG).abs() < 1e-4);
        assert!((far - MODERN_DEFAULT_PITCH_DEG).abs() < 1e-4);
        assert!((near - far).abs() < 1e-6, "zooming must never auto-tilt pitch");

        // Zooming ONLY changes camera eye distance while pitch stays rock-steady.
        let mut cam = NativeCamera::new(Vec3::ZERO, Vec2::splat(512.0));
        let legacy_dist = (cam.eye() - cam.target).length();
        cam.modern_active = true;
        cam.modern_fov_deg = 40.0;
        cam.pitch = MODERN_DEFAULT_PITCH_DEG.to_radians();
        let dist_default = (cam.eye() - cam.target).length();
        assert!(dist_default < legacy_dist * 0.5 && dist_default > 30.0);

        cam.zoom = MODERN_ZOOM_MIN;
        let dist_near = (cam.eye() - cam.target).length();
        cam.zoom = MODERN_ZOOM_MAX;
        let dist_far = (cam.eye() - cam.target).length();
        assert!(dist_near < dist_default && dist_default < dist_far);
        assert!((cam.pitch - MODERN_DEFAULT_PITCH_DEG.to_radians()).abs() < 1e-6);

        // Reset restores yaw, default zoom, and zero manual pitch offset.
        cam.goal_yaw = 1.25;
        cam.goal_pitch_offset = 0.2;
        cam.goal_zoom = 1.8;
        cam.reset_modern_angles();
        assert!((cam.goal_yaw - YAW_DEG.to_radians()).abs() < 1e-6);
        assert_eq!(cam.goal_pitch_offset, 0.0);
        assert_eq!(cam.goal_zoom, ZOOM_DEFAULT);
    }

    #[test]
    fn wasd_scrolls_as_the_arrows_do_only_when_it_is_on() {
        for (letter, arrow, bit) in [(KeyCode::KeyW, KeyCode::ArrowUp, 1), (KeyCode::KeyS, KeyCode::ArrowDown, 2), (KeyCode::KeyA, KeyCode::ArrowLeft, 4), (KeyCode::KeyD, KeyCode::ArrowRight, 8)] {
            let (mut by_letter, mut by_arrow) = (ButtonInput::default(), ButtonInput::default());
            by_letter.press(letter);
            by_arrow.press(arrow);
            assert_eq!(pan_keys(&by_letter, true), (bit, true));
            assert_eq!(pan_keys(&by_letter, false), (0, false));
            assert_eq!(pan_keys(&by_arrow, false), (bit, true));
            by_letter.clear();
            assert_eq!(pan_keys(&by_letter, true), (bit, false));
        }
    }

    #[test]
    fn modern_wasd_and_arrow_panning_work_without_cursor_and_edge_requires_cursor() {
        // Keyboard WASD + Arrow panning works even when cursor is None (outside window).
        let none = cursor_edge(None);
        assert_eq!(modern_pan_input(1, none), Vec2::new(0.0, 1.0)); // W = up
        assert_eq!(modern_pan_input(2, none), Vec2::new(0.0, -1.0)); // S = down
        assert_eq!(modern_pan_input(4, none), Vec2::new(-1.0, 0.0)); // A = left
        assert_eq!(modern_pan_input(8, none), Vec2::new(1.0, 0.0)); // D = right
        // Diagonal W+D normalizes smoothly.
        let diag = modern_pan_input(1 | 8, none);
        assert!((diag.length() - 1.0).abs() < 1e-5 && diag.x > 0.0 && diag.y > 0.0);
        // Opposing keys cancel cleanly.
        assert_eq!(modern_pan_input(4 | 8, none), Vec2::ZERO);
        assert_eq!(modern_pan_input(0, none), Vec2::ZERO);
        let left = cursor_edge(Some((Vec2::new(0.0, 500.0), Vec2::new(1920.0, 1080.0))));
        assert_eq!(modern_pan_input(0, left), Vec2::new(-1.0, 0.0));
        assert_eq!(modern_pan_input(8, left), Vec2::new(-1.0, 0.0));
        // Ground projection aligns W (+Y) along camera yaw and D (+X) perpendicular right.
        let fwd_north = modern_pan_ground_delta(Vec2::new(0.0, 1.0), 0.0, 10.0);
        let right_east = modern_pan_ground_delta(Vec2::new(1.0, 0.0), 0.0, 10.0);
        assert!((fwd_north - Vec2::new(0.0, 10.0)).length() < 1e-4);
        assert!((right_east - Vec2::new(10.0, 0.0)).length() < 1e-4);
    }
}
