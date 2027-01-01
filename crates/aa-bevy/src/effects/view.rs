//! The original's view animation of the models battle_view draws:
//! - tank treads: KKC_TankTreadAnimShader. ProcessTankTreads `73CD60`
//!   (model load) takes the largest triangle of a "tred" geometry whose
//!   normal points up and stores which texture axis runs along the model's
//!   forward axis and how many texture units one metre is; `73D1E0` (every
//!   draw) adds the forward distance the geometry's world origin moved
//!   times that ratio to a texture-translation matrix;
//! - tires: KKC_VObjectDynamic. OnResourcesReady `453BF0` finds the Tire
//!   bones, SetPosition `453A50` -> `453600` adds distance /
//!   tire_circumference to each tire's turns (wrapped at 100) and replaces
//!   the bone's local rotation with RotX(2π turns); a FRONT tire is also
//!   turned RotZ(steer), steer = UnitWheelTurnScalar × the heading change of
//!   the last two moves, clamped to ±UnitWheelTurnMaxRadians (AVars);
//! - equipment: FXC_Equipment HIDE / UNHIDE of the geometry under a node
//!   tagged "Eq" (its name is the equipment type);
//! - trailers: KKC_VTrailer::MirrorPosition `45CC40` (the trailer hangs on
//!   the truck's Hitch node, pitched toward it from its rear axle, rolled
//!   with the ground under its rear corners, at most 90° from the truck).
use super::extract;
use aa_formats::nif::NifFile;
use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

/// Texture offsets a tread mesh is pre-built for (one texture repeat).
pub const TREAD_STEPS: usize = 64;
/// AVars UnitWheelTurnMaxRadians / UnitWheelTurnScalar.
pub const WHEEL_TURN_MAX: f32 = 1.57;
pub const WHEEL_TURN_SCALAR: f32 = 1.3;

/// What one drawn part (converted mesh) is in the original model.
#[derive(Clone, Debug, Default)]
pub struct PartInfo {
    /// Lower-case node names from the root to the geometry.
    pub path: Vec<String>,
    pub tread: Option<Tread>,
    /// The equipment type: the nearest node tagged "Eq", lower case.
    pub equipment: Option<String>,
    /// The geometry's bind origin in model space (NIF frame).
    pub origin: Vec3,
}

#[derive(Clone, Copy, Debug)]
pub struct Tread {
    /// The texture axis along the model's forward axis: V (else U).
    pub v_axis: bool,
    /// Texture units per metre along the model's Y axis.
    pub ratio: f32,
}

/// A node's bind placement: the parent's global times its translation
/// (the frame its rotation turns in), its own rotation, and its global.
#[derive(Clone, Copy, Debug)]
pub struct NodeBind {
    pub pivot: Mat4,
    pub r0: Mat3,
    pub global: Mat4,
}

#[derive(Clone, Debug, Default)]
pub struct ModelInfo {
    pub parts: Vec<PartInfo>,
    /// Lower-case node name -> bind (first of a name).
    pub nodes: HashMap<String, NodeBind>,
}

fn name_of(file: &NifFile, obj: usize) -> String {
    file.objects[obj].fields.string("name").flatten().map(|b| String::from_utf8_lossy(b).to_ascii_lowercase()).unwrap_or_default()
}

/// The extra-data names of an object, lower case.
fn tags(file: &NifFile, obj: usize) -> Vec<String> {
    let f = &file.objects[obj].fields;
    let mut out = Vec::new();
    let mut links: Vec<u32> = f.links("extra_data_list").map(|l| l.to_vec()).unwrap_or_default();
    if let Some(l) = f.link("extra_data") {
        links.push(l);
    }
    let mut seen = 0;
    while let Some(l) = links.pop() {
        seen += 1;
        if seen > 64 {
            break;
        }
        let Some(x) = file.target(l).filter(|&x| x < file.objects.len()) else { continue };
        let xf = &file.objects[x].fields;
        if let Some(Some(n)) = xf.string("extra_name").or_else(|| xf.string("name")) {
            out.push(String::from_utf8_lossy(n).to_ascii_lowercase());
        }
        // NIF 4.x chains extra data through "next_extra_data".
        if let Some(n) = xf.link("next_extra_data") {
            links.push(n);
        }
    }
    out
}

/// The model's parts (`meshes`: the converted meshes battle_view draws, in
/// order) matched to the NIF geometry by node path and vertex count.
pub fn model_info(file: &NifFile, meshes: &[&aa_assets::PreparedMesh]) -> ModelInfo {
    let scene = extract::scene(file);
    let mut obj_of = vec![usize::MAX; scene.nodes.len()];
    for (o, n) in &scene.node_of {
        if *n < obj_of.len() {
            obj_of[*n] = *o;
        }
    }
    let mut globals: Vec<Mat4> = Vec::with_capacity(scene.nodes.len());
    let mut info = ModelInfo::default();
    for (i, n) in scene.nodes.iter().enumerate() {
        let local = n.local(0.0);
        let parent = if n.p >= 0 && (n.p as usize) < i { globals[n.p as usize] } else { Mat4::IDENTITY };
        let g = parent * local;
        globals.push(g);
        let r0 = Mat3::from_quat(Quat::from_xyzw(n.q[0], n.q[1], n.q[2], n.q[3]).normalize());
        let pivot = parent * Mat4::from_translation(Vec3::from(n.t));
        info.nodes.entry(n.name.to_ascii_lowercase()).or_insert(NodeBind { pivot, r0, global: g });
    }
    let chain = |mut n: usize| {
        let mut out = Vec::new();
        loop {
            out.push(n);
            let p = scene.nodes[n].p;
            if p < 0 || p as usize >= n {
                break;
            }
            n = p as usize;
        }
        out.reverse();
        out
    };
    // Every drawn NIF geometry: its node chain and vertex count.
    let target = |f: &aa_formats::nif::Fields, name: &str| f.link(name).and_then(|l| file.target(l)).filter(|&i| i < file.objects.len());
    let geos: Vec<(Vec<usize>, usize)> = scene
        .geometry
        .iter()
        .map(|&(obj, node, _)| {
            let count = target(&file.objects[obj].fields, "data").and_then(|d| file.objects[d].fields.f32s("vertices").map(|v| v.len() / 3)).unwrap_or(0);
            (chain(node), count)
        })
        .collect();
    let names = |c: &[usize]| c.iter().map(|&n| scene.nodes[n].name.to_ascii_lowercase()).collect::<Vec<_>>();
    let mut used = vec![false; geos.len()];
    for m in meshes {
        let path: Vec<String> = m.hierarchy.iter().map(|s| s.to_ascii_lowercase()).collect();
        let count = m.vertices.len();
        let found = geos
            .iter()
            .enumerate()
            .position(|(gi, (c, n))| !used[gi] && *n == count && names(c) == path)
            .or_else(|| geos.iter().enumerate().position(|(gi, (c, n))| !used[gi] && *n == count && names(c).last() == path.last()));
        let mut part = PartInfo { path: path.clone(), ..Default::default() };
        if let Some(gi) = found {
            used[gi] = true;
            let c = &geos[gi].0;
            let node_tags: Vec<Vec<String>> = c.iter().map(|&n| if obj_of[n] != usize::MAX { tags(file, obj_of[n]) } else { Vec::new() }).collect();
            if node_tags.iter().any(|t| t.iter().any(|x| x == "tred")) {
                part.tread = tread(m);
            }
            // The equipment node is the nearest tagged node above the
            // geometry (the geometry repeats the tag).
            let above = c.len().saturating_sub(1);
            part.equipment = c[..above]
                .iter()
                .zip(&node_tags[..above])
                .rev()
                .find(|(_, t)| t.iter().any(|x| x == "eq"))
                .map(|(&n, _)| name_of(file, obj_of[n]))
                .or_else(|| node_tags.last().is_some_and(|t| t.iter().any(|x| x == "eq")).then(|| c.last().map(|&n| name_of(file, obj_of[n]))).flatten());
            if let Some(&last) = c.last() {
                part.origin = globals[last].w_axis.truncate();
            }
        }
        info.parts.push(part);
    }
    info
}

/// ProcessTankTreads `73CD60` on a converted (render-space) mesh.
fn tread(m: &aa_assets::PreparedMesh) -> Option<Tread> {
    let native = |p: [f32; 3]| Vec3::new(p[0], -p[2], p[1]);
    let v = &m.vertices;
    let mut best: Option<([usize; 3], f32)> = None;
    for t in m.indices.chunks_exact(3) {
        let [a, b, c] = [t[0] as usize, t[1] as usize, t[2] as usize];
        if a >= v.len() || b >= v.len() || c >= v.len() {
            continue;
        }
        // the first vertex's normal not pointing down (native z = render y)
        if v[a].normal[1] < 0.0 {
            continue;
        }
        let (pa, pb, pc) = (native(v[a].position), native(v[b].position), native(v[c].position));
        let area = (pb - pa).cross(pc - pa).length();
        if best.is_none_or(|(_, s)| area > s) {
            best = Some(([a, b, c], area));
        }
    }
    let (tri, _) = best?;
    let y = |i: usize| native(v[i].position).y;
    let lo = *tri.iter().min_by(|&&i, &&j| y(i).total_cmp(&y(j)))?;
    let hi = *tri.iter().max_by(|&&i, &&j| y(i).total_cmp(&y(j)))?;
    let span = y(hi) - y(lo);
    if span.abs() < 1e-6 {
        return None;
    }
    let (du, dv) = (v[hi].uv[0] - v[lo].uv[0], v[hi].uv[1] - v[lo].uv[1]);
    Some(if dv.abs() >= du.abs() { Tread { v_axis: true, ratio: dv / span } } else { Tread { v_axis: false, ratio: du / span } })
}

/// The tread mesh at each of TREAD_STEPS texture offsets (one repeat).
pub fn tread_variants(m: &aa_assets::PreparedMesh, t: Tread, meshes: &mut Assets<Mesh>) -> Arc<Vec<Handle<Mesh>>> {
    let mut out = Vec::with_capacity(TREAD_STEPS);
    for k in 0..TREAD_STEPS {
        let shift = k as f32 / TREAD_STEPS as f32;
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, m.vertices.iter().map(|v| v.position).collect::<Vec<_>>());
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, m.vertices.iter().map(|v| v.normal).collect::<Vec<_>>());
        mesh.insert_attribute(
            Mesh::ATTRIBUTE_UV_0,
            m.vertices
                .iter()
                .map(|v| {
                    let uv = if t.v_axis { [v.uv[0], v.uv[1] + shift] } else { [v.uv[0] + shift, v.uv[1]] };
                    crate::scene::model_uv(uv)
                })
                .collect::<Vec<_>>(),
        );
        mesh.insert_indices(Indices::U32(m.indices.clone()));
        out.push(meshes.add(mesh));
    }
    Arc::new(out)
}

/// Native (x, y, z up) -> render (x, z, -y) as a basis change.
pub fn to_render_basis() -> Mat4 {
    Mat4::from_cols(Vec4::new(1.0, 0.0, 0.0, 0.0), Vec4::new(0.0, 0.0, -1.0, 0.0), Vec4::new(0.0, 1.0, 0.0, 0.0), Vec4::W)
}

/// The model matrix (native frame) of a model facing `forward` with `up`:
/// columns X = up × forward, Y = -forward, Z = X × Y (models face -Y;
/// `0x70D410(-forward, up)`).
pub fn model_matrix(pos: Vec3, forward: Vec3, up: Vec3) -> Mat4 {
    let y = -forward.normalize_or(Vec3::NEG_Y);
    let x = up.cross(forward).normalize_or(Vec3::X);
    let z = x.cross(y).normalize_or(Vec3::Z);
    Mat4::from_cols(x.extend(0.0), y.extend(0.0), z.extend(0.0), pos.extend(1.0))
}

/// A native model matrix as a render-space Transform.
pub fn render_transform(native: Mat4) -> Transform {
    let c = to_render_basis();
    Transform::from_matrix(c * native * c.inverse())
}

struct TireState {
    parts: Vec<usize>,
    a: Mat4,
    a_inv: Mat4,
    r0t: Mat4,
    front: bool,
    turns: f32,
}

struct TreadState {
    part: usize,
    variants: Arc<Vec<Handle<Mesh>>>,
    ratio: f32,
    origin: Vec3,
    offset: f32,
    shown: usize,
}

/// One drawn vehicle's tires and treads.
#[derive(Default)]
pub struct Running {
    tires: Vec<TireState>,
    circumference: f32,
    treads: Vec<TreadState>,
    last: Option<Vec3>,
    last_world: Option<Mat4>,
    /// The last three tick positions (oldest first).
    history: Vec<Vec3>,
}

/// What a frame changes on the parts: tire part transforms (actor-local
/// render space) and tread meshes.
#[derive(Default)]
pub struct Changes {
    pub transforms: Vec<(usize, Transform)>,
    pub meshes: Vec<(usize, Handle<Mesh>)>,
}

/// A turret drawn turned (VObjectDynamic 453130 / 4521D0): the Turret node's
/// local rotation becomes the yaw from the sim's turret state, so every part
/// below it (the barrel, the muzzle dummies) turns about the node.
pub struct TurretView {
    pub node: String,
    pub parts: Vec<usize>,
    a: Mat4,
    a_inv: Mat4,
    r0t: Mat4,
    turn: TurretTurn,
    /// The turn last applied (radians from the hull's forward).
    pub shown: f32,
    /// The view's own pitch (453130: toward the target inside the pitch
    /// range at pitch_rotation_per_sec, else back to pitch_start).
    pub pitch: f32,
    pub shown_pitch: f32,
}

/// Performer.prev is the start of its last *turn*, which can be several
/// ticks old during recharge or the wait before a reset. Interpolate the
/// yaw observed on consecutive simulation ticks, never the previous frame.
#[derive(Default)]
struct TurretTurn {
    tick: Option<u64>,
    end: f32,
    delta: f32,
}

impl TurretTurn {
    fn sample(&mut self, tick: u64, yaw: f32, alpha: f32) -> f32 {
        if self.tick != Some(tick) {
            // On first sight or after culling, do not sweep through missed turns.
            self.delta = if self.tick.is_some_and(|last| last.checked_add(1) == Some(tick)) && yaw != self.end {
                let turn = (yaw - self.end).rem_euclid(std::f32::consts::TAU);
                if turn > std::f32::consts::PI { turn - std::f32::consts::TAU } else { turn }
            } else {
                0.0
            };
            self.tick = Some(tick);
            self.end = yaw;
        }
        self.end - (1.0 - alpha) * self.delta
    }
}

impl TurretView {
    pub fn new(info: &ModelInfo, node: &str) -> Option<Self> {
        let b = info.nodes.get(node)?;
        let parts: Vec<usize> = info.parts.iter().enumerate().filter(|(_, p)| p.path.iter().any(|n| n == node)).map(|(i, _)| i).collect();
        (!parts.is_empty()).then(|| TurretView {
            node: node.to_owned(), parts, a: b.pivot, a_inv: b.pivot.inverse(), r0t: Mat4::from_mat3(b.r0.transpose()),
            turn: TurretTurn::default(), shown: f32::NAN, pitch: 0.0, shown_pitch: 0.0,
        })
    }

    pub fn sample_turn(&mut self, tick: u64, yaw: f32, alpha: f32) -> f32 {
        self.turn.sample(tick, yaw, alpha)
    }

    /// Aim in the turret parent's frame, so the hull's slope is not
    /// added a second time to the barrel's elevation.
    pub fn pitch_to(&self, model: Mat4, target: Vec3) -> f32 {
        let delta = target - model.transform_point3(self.a.w_axis.truncate());
        let local = self.a_inv.transform_vector3(Mat3::from_mat4(model).transpose() * delta);
        local.z.atan2(local.truncate().length().max(1e-4))
    }

    /// The parts' transform (actor-local render space) for a turn of `rel`
    /// radians counter-clockwise from the hull's forward and an elevation of
    /// `pitch` (4521D0: the forward direction raised, then turned).
    pub fn transform(&self, rel: f32, pitch: f32) -> Transform {
        let c = to_render_basis();
        Transform::from_matrix(c * self.a * Mat4::from_rotation_z(rel) * Mat4::from_rotation_x(-pitch) * self.r0t * self.a_inv * c.inverse())
    }

    /// 453130's pitch for one frame of `dt` seconds: toward `want` (None:
    /// pitch_start) at the pitch rate, inside the pitch range.
    pub fn step_pitch(&mut self, t: &aa_play::data::TurretDef, want: Option<f32>, dt: f32) {
        let ranged = (t.pitch_max - t.pitch_min).abs() > 1e-6;
        let goal = if ranged { want.unwrap_or(t.pitch_start) } else { t.pitch_start };
        let step = t.pitch_rate * dt;
        let d = goal - self.pitch;
        let p = if d.abs() > step { self.pitch + step.copysign(d) } else { goal };
        self.pitch = if ranged { p.clamp(t.pitch_min, t.pitch_max) } else { p };
    }
}

/// Current turret turn relative to hull forward (counter-clockwise radians).
pub fn turret_turn(world: &aa_play::World, actor: aa_play::ActorId, i: usize) -> Option<f32> {
    let s = world.combat.actor(actor)?.turrets.get(i)?;
    Some(s.yaw + std::f32::consts::FRAC_PI_2)
}

#[cfg(test)]
mod turret_tests {
    use super::*;

    #[test]
    fn turret_holds_after_a_turn_without_replaying_the_last_step() {
        let mut turn = TurretTurn::default();
        assert_eq!(turn.sample(7, 1.0, 0.0), 1.0);
        assert_eq!(turn.sample(8, 1.5, 0.25), 1.125);
        assert_eq!(turn.sample(8, 1.5, 0.75), 1.375);
        for tick in 9..16 {
            for alpha in [0.0, 0.25, 0.75, 1.0] {
                assert_eq!(turn.sample(tick, 1.5, alpha), 1.5);
            }
        }
        assert_eq!(turn.sample(40, 3.0, 0.2), 3.0, "re-entry after culling");
        assert_eq!(turn.sample(0, 0.0, 0.2), 0.0, "rewind");
    }

    #[test]
    fn turret_crosses_zero_by_the_short_arc_both_ways() {
        let mut turn = TurretTurn::default();
        let left = std::f32::consts::TAU - 0.1;
        turn.sample(0, left, 1.0);
        for (tick, yaw) in [(1, 0.1), (2, left)] {
            let middle = turn.sample(tick, yaw, 0.5);
            assert!(Vec2::from_angle(middle).distance(Vec2::X) < 1e-5);
        }
    }

    #[test]
    fn turret_elevation_is_relative_to_the_mount() {
        let mut info = ModelInfo::default();
        let pivot = Mat4::from_translation(Vec3::new(1.0, 2.0, 3.0));
        info.nodes.insert("gun".into(), NodeBind { pivot, r0: Mat3::IDENTITY, global: pivot });
        info.parts.push(PartInfo { path: vec!["gun".into()], ..Default::default() });
        let gun = TurretView::new(&info, "gun").unwrap();
        let hull = Mat4::from_rotation_translation(Quat::from_rotation_x(0.3), Vec3::splat(9.0));
        let aircraft = (hull * pivot).transform_point3(Vec3::new(0.0, -10.0, 10.0));
        assert!((gun.pitch_to(hull, aircraft) - std::f32::consts::FRAC_PI_4).abs() < 1e-5);
    }
}

impl Running {
    /// `tires`: (node name lower case, front) from the Tire bones.
    pub fn new(info: &ModelInfo, tires: &[(String, bool)], circumference: f32, treads: Vec<(usize, Arc<Vec<Handle<Mesh>>>, Tread)>) -> Option<Self> {
        let mut out = Running { circumference: if circumference > 0.0 { circumference } else { 1.0 }, ..Default::default() };
        for (node, front) in tires {
            let Some(b) = info.nodes.get(node) else { continue };
            let parts: Vec<usize> = info.parts.iter().enumerate().filter(|(_, p)| p.path.iter().any(|n| n == node)).map(|(i, _)| i).collect();
            if parts.is_empty() {
                continue;
            }
            out.tires.push(TireState { parts, a: b.pivot, a_inv: b.pivot.inverse(), r0t: Mat4::from_mat3(b.r0.transpose()), front: *front, turns: 0.0 });
        }
        for (part, variants, t) in treads {
            out.treads.push(TreadState { part, variants, ratio: t.ratio, origin: info.parts[part].origin, offset: 0.0, shown: usize::MAX });
        }
        (!out.tires.is_empty() || !out.treads.is_empty()).then_some(out)
    }

    /// For logs: each tire's turns and steering, each tread's offset.
    pub fn state(&self) -> String {
        format!(
            "tire turns {:?} steer {:.3}, tread offsets {:?}",
            self.tires.iter().map(|t| (t.turns * 100.0).round() / 100.0).collect::<Vec<_>>(),
            self.steer(),
            self.treads.iter().map(|t| (t.offset * 100.0).round() / 100.0).collect::<Vec<_>>()
        )
    }

    /// A new sim tick position (for the front tires' steering).
    pub fn tick(&mut self, pos: Vec3) {
        if self.history.last().is_some_and(|p| p.distance(pos) < 1e-4) {
            return;
        }
        self.history.push(pos);
        if self.history.len() > 3 {
            self.history.remove(0);
        }
    }

    /// The drawn model moved to `world` (native model matrix).
    pub fn update(&mut self, world: Mat4) -> Changes {
        let mut out = Changes::default();
        let pos = world.w_axis.truncate();
        let moved = self.last.map_or(0.0, |l| l.distance(pos));
        // 453600: tires turn by the distance the model moved.
        if moved > 1e-4 || self.last.is_none() {
            let steer = self.steer();
            let c = to_render_basis();
            let ci = c.inverse();
            for t in &mut self.tires {
                t.turns += moved / self.circumference;
                if t.turns > 100.0 {
                    t.turns -= 100.0;
                }
                let spin = Mat4::from_rotation_x(std::f32::consts::TAU * t.turns);
                let r = if t.front { Mat4::from_rotation_z(steer) * spin } else { spin };
                let m = c * (t.a * r * t.r0t * t.a_inv) * ci;
                let tf = Transform::from_matrix(m);
                for &p in &t.parts {
                    out.transforms.push((p, tf));
                }
            }
        }
        // 73D1E0: the tread's world origin, forward along the model.
        if let Some(prev) = self.last_world {
            let forward = (world.transform_vector3(Vec3::NEG_Y)).normalize_or_zero();
            for t in &mut self.treads {
                let now = world.transform_point3(t.origin);
                let before = prev.transform_point3(t.origin);
                t.offset = (t.offset + forward.dot(now - before) * t.ratio).rem_euclid(1.0);
                let k = ((t.offset * TREAD_STEPS as f32) as usize).min(TREAD_STEPS - 1);
                if k != t.shown {
                    t.shown = k;
                    out.meshes.push((t.part, t.variants[k].clone()));
                }
            }
        }
        self.last = Some(pos);
        self.last_world = Some(world);
        out
    }

    /// The front tires' steering: the heading change from the move before
    /// the last to the last one (453600 / 452B20), scaled and clamped.
    fn steer(&self) -> f32 {
        let [p0, p1, p2] = match self.history.as_slice() {
            [a, b, c] => [*a, *b, *c],
            _ => return 0.0,
        };
        let v1 = (p1 - p0).truncate();
        let v2 = (p2 - p1).truncate();
        if v1.length_squared() < 1e-12 || v2.length_squared() < 1e-12 {
            return 0.0;
        }
        let angle = v1.angle_to(v2);
        (angle * WHEEL_TURN_SCALAR).clamp(-WHEEL_TURN_MAX, WHEEL_TURN_MAX)
    }
}

/// rot2D of the original (data x right, y forward) by a facing vector.
pub fn rot2d(a: Vec2, f: Vec2) -> Vec2 {
    Vec2::new(a.x * f.y + a.y * f.x, a.y * f.y - a.x * f.x)
}

/// The 90° limit of `45CA00`: a facing pointing backward from the truck's
/// is turned to the nearer side.
fn clamp_facing(fc: Vec2, f: Vec2) -> Vec2 {
    let fc = fc.normalize_or(f);
    if fc.dot(f) >= 0.0 {
        return fc;
    }
    let side = Vec2::new(f.y, -f.x);
    if fc.dot(side) >= 0.0 { side } else { -side }
}

#[derive(Clone, Copy, PartialEq)]
struct TrailerPose {
    pos: Vec3,
    facing: Vec3,
    up: Vec3,
}

impl TrailerPose {
    fn at_hitch(h: Vec3, hitch: Vec3, facing: Vec3, up: Vec3) -> Self {
        let basis = model_matrix(Vec3::ZERO, facing, up);
        Self { pos: h - basis.transform_vector3(hitch), facing, up: basis.z_axis.truncate() }
    }
}

/// A towed trailer's view placement (KKC_VTrailer::MirrorPosition).
pub struct Trailer {
    /// The trailer model's Hitch node translation (model space, NIF frame).
    pub hitch: Vec3,
    /// Soft-shape rear corners in data space (x right, y forward).
    pub rear: [Vec2; 2],
    previous: TrailerPose,
    current: TrailerPose,
    shown: TrailerPose,
}

impl Trailer {
    /// Spawn placement (`4D6F10`): behind the truck by the two TrailerHitch
    /// offsets, with the truck's height and facing.
    pub fn spawn(truck_pos: Vec3, truck_facing: Vec2, truck_offset: [f32; 3], trailer_offset: [f32; 3], hitch: Vec3, rear: [Vec2; 2]) -> Self {
        let d = rot2d(Vec2::new(truck_offset[0] - trailer_offset[0], truck_offset[1] - trailer_offset[1]), truck_facing);
        let initial = TrailerPose { pos: truck_pos + d.extend(0.0), facing: truck_facing.extend(0.0), up: Vec3::Z };
        Trailer { hitch, rear, previous: initial, current: initial, shown: initial }
    }

    /// Start a view (including a restored game) from the registered trailer.
    pub fn seed(&mut self, h: Vec3, f: Vec2, pose: Option<(Vec2, Vec2)>, ground: impl Fn(Vec2) -> f32) {
        let f = f.normalize_or(Vec2::Y);
        let (center, heading) = pose.unwrap_or((self.current.pos.truncate(), f));
        self.pivot(h, f, (center, heading), ground);
        self.previous = self.current;
        self.shown = self.current;
    }

    /// A pivot changes the end orientation while retaining the preceding
    /// drawbar pose for the same interpolation as the truck.
    pub(crate) fn pivot(&mut self, h: Vec3, f: Vec2, (center, heading): (Vec2, Vec2), ground: impl Fn(Vec2) -> f32) {
        self.previous = self.current;
        self.current = self.grounded(h, center, clamp_facing(heading, f), ground);
    }

    fn grounded(&self, h: Vec3, center: Vec2, dir: Vec2, ground: impl Fn(Vec2) -> f32) -> TrailerPose {
        let corner = |c: Vec2| {
            let p = center + rot2d(c, dir);
            p.extend(ground(p))
        };
        let [left, right] = self.rear.map(corner);
        let axle = (left + right) * 0.5;
        let span = -self.hitch.y - (self.rear[0].y + self.rear[1].y) * 0.5;
        let forward = (dir * span.max(1e-4)).extend(h.z - self.hitch.z - axle.z).normalize_or(dir.extend(0.0));
        // Use the same heading for the axle and pitch. Mixing the previous
        // axle with a new heading inverted the normal on sharp turns.
        let up = (right - left).cross(forward).normalize_or(Vec3::Z);
        TrailerPose::at_hitch(h, self.hitch, forward, up)
    }

    /// 45CC40 steers from the previous rear edge to the new truck hitch.
    /// The collision body instead turns about its centre (5771B0). Sample
    /// this once per world tick so pauses and extra draws cannot steer it.
    pub fn advance(&mut self, h: Vec3, f: Vec2, ground: impl Fn(Vec2) -> f32) {
        self.previous = self.current;
        let old = self.previous;
        let last_h = model_matrix(old.pos, old.facing, old.up).transform_point3(self.hitch);
        let f = f.normalize_or(Vec2::Y);
        if (last_h - h).abs().element_sum() < 0.01 && old.facing.truncate().dot(f) >= 0.0 {
            return;
        }
        let before = clamp_facing(old.facing.truncate(), f);
        let axle = old.pos.truncate() + rot2d((self.rear[0] + self.rear[1]) * 0.5, before);
        let pivot = (h - old.up * self.hitch.z).truncate();
        let dir = clamp_facing(pivot - axle, f);
        let center = pivot + rot2d(self.hitch.truncate(), dir);
        self.current = self.grounded(h, center, dir, ground);
    }

    /// Draw between the last two completed ticks on the visible truck hitch.
    pub fn mirror(&mut self, h: Vec3, f: Vec2, alpha: f32) -> bool {
        let f = f.normalize_or(Vec2::Y);
        let forward = self.previous.facing.lerp(self.current.facing, alpha);
        let dir = clamp_facing(forward.truncate(), f);
        let forward = (dir * forward.truncate().length().max(1e-6)).extend(forward.z).normalize_or(f.extend(0.0));
        let up = self.previous.up.lerp(self.current.up, alpha).normalize_or(Vec3::Z);
        let pose = TrailerPose::at_hitch(h, self.hitch, forward, up);
        let moved = self.shown != pose;
        self.shown = pose;
        moved
    }

    pub fn matrix(&self) -> Mat4 {
        model_matrix(self.shown.pos, self.shown.facing, self.shown.up)
    }

    /// Interpolated origin for the strip, completed tick for its history.
    pub(crate) fn track_positions(&self) -> (Vec3, Vec2) {
        (self.shown.pos, self.current.pos.truncate())
    }
}

#[cfg(test)]
mod trailer_tests {
    use super::*;

    fn trailer() -> Trailer {
        Trailer::spawn(
            Vec3::ZERO, Vec2::Y, [0.0, -1.8, 0.5], [0.0, 1.0, 0.5],
            Vec3::new(0.0, -1.03, 0.5), [Vec2::new(-0.75, -1.25), Vec2::new(0.75, -1.25)],
        )
    }

    #[test]
    fn parked_trailer_survives_a_skipped_turn_and_stays_on_the_hitch() {
        let mut t = trailer();
        let h = Vec3::new(15.0, 10.0, 2.5);
        t.seed(h, Vec2::NEG_Y, Some((Vec2::new(15.0, 11.0), Vec2::NEG_Y)), |_| 2.0);
        t.advance(h, Vec2::NEG_Y, |_| panic!("a stationary hitch resampled the ground"));
        t.mirror(h, Vec2::NEG_Y, 1.0);
        assert!(t.matrix().transform_point3(t.hitch).distance(h) < 1e-5);
        assert!(t.shown.up.dot(Vec3::Z) > 0.999);
        assert!(t.shown.pos.y > h.y && t.shown.facing.y < -0.999);
        assert!(!t.mirror(h, Vec2::NEG_Y, 1.0));
    }

    #[test]
    fn turning_trailer_pivots_about_its_rear_edge() {
        let mut t = trailer();
        t.seed(Vec3::Z * 0.5, Vec2::Y, None, |_| 0.0);
        let h = Vec3::new(1.0, 0.0, 0.5);
        t.advance(h, Vec2::X, |_| 0.0);
        t.mirror(h, Vec2::X, 1.0);
        // Hitch to centre 1.03 m, centre to rear 1.25 m.
        let expected = Vec3::new(1.0, 2.28, 0.0).normalize();
        assert!(t.shown.facing.distance(expected) < 1e-5);
        assert!(t.matrix().transform_point3(t.hitch).distance(h) < 1e-5);
    }

    #[test]
    fn trailer_tracks_follow_the_drawn_origin_and_keep_the_completed_tick() {
        let mut t = trailer();
        t.seed(Vec3::Z * 0.5, Vec2::Y, None, |_| 0.0);
        let end = Vec3::new(1.0, 0.0, 0.5);
        t.advance(end, Vec2::X, |_| 0.0);
        t.mirror(Vec3::new(0.5, 0.0, 0.5), Vec2::X, 0.5);
        let (mid, completed) = t.track_positions();
        assert_eq!(mid, t.matrix().w_axis.truncate());
        assert_ne!(mid.truncate(), completed);
        t.mirror(end, Vec2::X, 1.0);
        let (final_pos, history) = t.track_positions();
        assert_eq!(completed, history);
        assert!(final_pos.truncate().distance(history) < 1e-5);
    }

    #[test]
    fn trailer_tracks_turns_and_slopes_without_frame_history() {
        let mut t = trailer();
        let h = Vec3::new(4.0, 7.5, 1.5);
        let ground = |p: Vec2| 0.15 * p.x + 0.04 * p.y;
        t.seed(Vec3::new(4.0, 5.0, 1.3), Vec2::X, Some((Vec2::new(3.0, 5.0), Vec2::X)), ground);
        t.advance(h, Vec2::Y, ground);
        t.mirror(h, Vec2::Y, 0.5);
        let middle = t.matrix();
        assert!(t.shown.facing.x > 0.0 && t.shown.facing.y > 0.0);
        assert!(t.shown.up.z > 0.9 && t.shown.up.z < 1.0);
        assert!(middle.transform_point3(t.hitch).distance(h) < 1e-5);
        t.mirror(h, Vec2::Y, 1.0);
        t.mirror(h, Vec2::Y, 0.5);
        assert_eq!(middle, t.matrix());
    }

    #[test]
    fn fast_playback_and_extra_draws_produce_the_same_parked_trailer() {
        let ground = |p: Vec2| 0.1 * p.x - 0.06 * p.y;
        let run = |draws: usize| {
            let mut t = trailer();
            t.seed(Vec3::Z * 0.5, Vec2::Y, None, ground);
            for (x, y, f) in [(0.0, 1.0, Vec2::Y), (1.0, 1.0, Vec2::X), (0.0, 0.0, Vec2::NEG_X)] {
                let h = Vec3::new(x, y, 0.5);
                t.advance(h, f, ground);
                for i in 0..draws {
                    t.mirror(h, f, i as f32 / draws as f32);
                    assert!(t.shown.up.z > 0.0);
                    assert!(t.matrix().transform_point3(t.hitch).distance(h) < 1e-5);
                }
            }
            t.mirror(Vec3::Z * 0.5, Vec2::NEG_X, 1.0);
            t.matrix()
        };
        assert_eq!(run(0), run(8));
    }

    #[test]
    fn missing_or_zero_trailer_direction_falls_back_to_the_truck() {
        let mut t = trailer();
        let h = Vec3::new(5.0, 3.0, 0.5);
        for sample in [None, Some((h.truncate(), Vec2::ZERO))] {
            t.seed(h, Vec2::X, sample, |_| 0.0);
            t.mirror(h, Vec2::X, 1.0);
            assert!(t.shown.pos.x < h.x && t.shown.up.z > 0.999);
            assert!(t.matrix().transform_point3(t.hitch).distance(h) < 1e-5);
        }
    }
}

struct AnimFrameSlot {
    mesh: Option<Mesh>,
    handle: Option<Handle<Mesh>>,
}

// Each team uses the same geometry, including the first upload's handle.
type SharedFrames = Arc<Mutex<Vec<AnimFrameSlot>>>;

fn shared_frames(frames: Vec<Mesh>) -> SharedFrames {
    Arc::new(Mutex::new(frames.into_iter().map(|mesh| AnimFrameSlot { mesh: Some(mesh), handle: None }).collect()))
}

/// One merged material group of an animated aspect model whose per-frame meshes
/// are uploaded to `Assets<Mesh>` lazily on first display instead of upfront.
pub struct AnimPart {
    frames: SharedFrames,
    pub material: Handle<crate::look::OriginalMaterial>,
}

impl AnimPart {
    pub fn frame(&self, index: usize, meshes: &mut Assets<Mesh>) -> Option<Handle<Mesh>> {
        let mut frames = self.frames.lock().unwrap_or_else(|e| e.into_inner());
        let len = frames.len();
        if len == 0 {
            return None;
        }
        let slot = &mut frames[index.min(len - 1)];
        if let Some(h) = &slot.handle {
            return Some(h.clone());
        }
        let mesh = slot.mesh.take()?;
        let handle = meshes.add(mesh);
        slot.handle = Some(handle.clone());
        Some(handle)
    }
}

/// An original model with its own (embedded) animation baked at 20 Hz:
/// per merged material group, lazily uploaded frame meshes and the material.
pub struct AnimModel {
    pub parts: Vec<AnimPart>,
    pub frames: usize,
    pub looping: bool,
    /// The timeline's length (s); playback steps frames at 20 Hz.
    #[allow(dead_code)]
    pub duration: f32,
    /// Per part its texture path and material (aspect skins).
    pub src: Vec<(Option<String>, aa_assets::Material)>,
}

type Geometry = (Vec<(SharedFrames, aa_assets::Material)>, usize, bool, f32);
type Decoded = (Vec<(SharedFrames, aa_assets::Material, Option<SharedTexture>)>, usize, bool, f32);

type ImageHandles = (Option<Handle<Image>>, Option<Handle<Image>>);
enum AspectTexture {
    Pixels(Option<Box<(Image, Option<Image>)>>),
    Uploaded(ImageHandles),
}

impl AspectTexture {
    // Only the main world touches this state after the loader publishes it.
    fn upload(&mut self, images: &mut Assets<Image>) -> ImageHandles {
        let handles = match self {
            Self::Uploaded(handles) => return handles.clone(),
            Self::Pixels(pixels) => pixels.take().map_or((None, None), |pair| {
                let (image, detail) = *pair;
                (Some(images.add(image)), detail.map(|m| images.add(m)))
            }),
        };
        *self = Self::Uploaded(handles.clone());
        handles
    }
}

type SharedTexture = Arc<OnceLock<Mutex<AspectTexture>>>;

#[derive(Default)]
struct AspectTextures(Mutex<HashMap<(String, crate::textures::Kind), SharedTexture>>);

impl AspectTextures {
    fn load(&self, url: &str, kind: crate::textures::Kind, decode: impl FnOnce() -> Option<(Image, Option<Image>)>) -> SharedTexture {
        // Drop the map lock before I/O. The complete Kind includes any team tint.
        let cell = self.0.lock().unwrap().entry((url.to_owned(), kind)).or_default().clone();
        cell.get_or_init(|| Mutex::new(AspectTexture::Pixels(decode().map(Box::new))));
        cell
    }
}

enum Slot {
    Loading(Arc<Mutex<Option<Option<Decoded>>>>),
    Ready(Option<Arc<AnimModel>>),
}

/// Aspect models (building pack / unpack / death, animated normal models)
/// decoded and baked on loader threads, so a deployment never stalls a frame.
pub struct AnimatedModels {
    store: Arc<aa_assets::AssetStore>,
    fixes: Arc<crate::model_fixes::ModelFixes>,
    data_root: std::path::PathBuf,
    geometry: HashMap<String, Arc<OnceLock<Option<Geometry>>>>,
    textures: Arc<AspectTextures>,
    slots: HashMap<(String, [u8; 3]), Slot>,
    pub failures: Vec<String>,
}

impl AnimatedModels {
    pub fn new(store: Arc<aa_assets::AssetStore>, fixes: Arc<crate::model_fixes::ModelFixes>) -> Self {
        let data_root = super::reconstruction_root().map(|r| r.join("assets/original/Data")).unwrap_or_default();
        Self { store, fixes, data_root, geometry: HashMap::new(), textures: Arc::default(), slots: HashMap::new(), failures: Vec::new() }
    }

    /// Start decoding `path` (Data-relative) for `team`.
    pub fn request(&mut self, path: &str, team: [u8; 3]) {
        let key = (path.to_ascii_lowercase(), team);
        if self.slots.contains_key(&key) {
            return;
        }
        let slot = Arc::new(Mutex::new(None));
        let out = slot.clone();
        let geometry = self.geometry.entry(key.0.clone()).or_default().clone();
        let textures = self.textures.clone();
        let (store, fixes, root, path) = (self.store.clone(), self.fixes.clone(), self.data_root.clone(), path.to_owned());
        rayon::spawn(move || {
            // Only workers wait for this path. Keep the initializer serial:
            // nested Rayon work could steal a second request for its own cell.
            let geometry = geometry.get_or_init(|| {
                let mut model = store.load_model(&path).ok()?.prepare_serial().ok()?;
                let _ = fixes.apply(&store, &mut model);
                let meshes: Vec<&aa_assets::PreparedMesh> = model.meshes.iter().filter(|m| !m.indices.is_empty()).collect();
                let converted: Vec<(String, usize)> = meshes.iter().map(|m| (m.name.clone(), m.vertices.len())).collect();
                let baked = super::bones::find_file(&root, &path).and_then(|p| std::fs::read(p).ok()).and_then(|b| aa_formats::nif::load(&b).ok()).and_then(|f| super::anim::bake(&f, &converted, false));
                if std::env::var_os("AA_BEVY_FX_STATS").is_some() {
                    let animated: Vec<String> = baked
                        .as_ref()
                        .map(|b| {
                            b.parts
                                .iter()
                                .filter_map(|p| {
                                    let fr = p.frames.as_ref()?;
                                    let y = |vs: &[[f32; 3]]| vs.iter().fold((f32::MAX, f32::MIN), |(l, h), v| (l.min(v[1]), h.max(v[1])));
                                    let (a, z) = (y(&fr[0].0), y(&fr[fr.len() - 1].0));
                                    Some(format!("{} y {:.2}..{:.2} -> {:.2}..{:.2}", converted[p.mesh].0, a.0, a.1, z.0, z.1))
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    bevy::log::info!("aspect model {path}: {} meshes, animated {:?}", converted.len(), animated);
                }
                // Group submeshes sharing identical texture and render state into one
                // merged mesh per animation frame, loading each texture only once.
                let mut groups: Vec<(usize, Vec<usize>)> = Vec::new();
                let mut group_idx: HashMap<_, usize> = HashMap::new();
                for (i, mesh) in meshes.iter().enumerate() {
                    let mat_key = (
                        mesh.material.texture.as_deref(),
                        mesh.material.team_color_mask,
                        crate::look::scenery_material_key(&mesh.material, None),
                    );
                    if let Some(&g) = group_idx.get(&mat_key) {
                        groups[g].1.push(i);
                    } else {
                        let g = groups.len();
                        group_idx.insert(mat_key, g);
                        groups.push((i, vec![i]));
                    }
                }
                let frame_total = baked.as_ref().map_or(1, |b| b.frames.max(1));
                let mut parts = Vec::with_capacity(groups.len());
                let mut geometry_bytes = 0usize;
                for (rep, members) in groups {
                    let rep_mat = &meshes[rep].material;
                    let any_anim = members.iter().any(|&i| baked.as_ref().and_then(|b| b.parts.get(i)).and_then(|p| p.frames.as_ref()).is_some());
                    let out_frames = if any_anim { frame_total } else { 1 };
                    let mut total_verts = 0usize;
                    let mut total_indices = 0usize;
                    for &i in &members {
                        total_verts += meshes[i].vertices.len();
                        total_indices += meshes[i].indices.len();
                    }
                    geometry_bytes += out_frames * (32 * total_verts + 4 * total_indices);
                    let mut uvs = Vec::with_capacity(total_verts);
                    let mut indices = Vec::with_capacity(total_indices);
                    for &i in &members {
                        let vbase = uvs.len() as u32;
                        uvs.extend(meshes[i].vertices.iter().map(|v| crate::scene::model_uv(v.uv)));
                        indices.extend(meshes[i].indices.iter().map(|&idx| vbase + idx));
                    }
                    let mut merged_frames = Vec::with_capacity(out_frames);
                    for f in 0..out_frames {
                        let mut positions = Vec::with_capacity(total_verts);
                        let mut normals = Vec::with_capacity(total_verts);
                        for &i in &members {
                            let anim_frames = baked.as_ref().and_then(|b| b.parts.get(i)).and_then(|p| p.frames.as_ref());
                            if let Some(af) = anim_frames
                                && !af.is_empty()
                            {
                                let (pos, nrm) = &af[f.min(af.len() - 1)];
                                positions.extend_from_slice(pos);
                                normals.extend_from_slice(nrm);
                            } else {
                                positions.extend(meshes[i].vertices.iter().map(|v| v.position));
                                normals.extend(meshes[i].vertices.iter().map(|v| v.normal));
                            }
                        }
                        let mut m = Mesh::new(bevy::mesh::PrimitiveTopology::TriangleList, bevy::asset::RenderAssetUsages::RENDER_WORLD);
                        m.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
                        m.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
                        m.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs.clone());
                        m.insert_indices(bevy::mesh::Indices::U32(indices.clone()));
                        merged_frames.push(m);
                    }
                    parts.push((shared_frames(merged_frames), rep_mat.clone()));
                }
                if std::env::var_os("AA_BEVY_FX_STATS").is_some() {
                    bevy::log::info!("aspect geometry {path}: {frame_total} frames, {geometry_bytes} vertex and index bytes");
                }
                Some((parts, baked.as_ref().map_or(1, |b| b.frames), baked.as_ref().is_some_and(|b| b.looping), baked.as_ref().map_or(0.0, |b| b.duration)))
            });
            let decoded = geometry.as_ref().map(|(groups, frames, looping, duration)| {
                let parts = groups.iter().map(|(geometry, material)| {
                    let texture = material.texture.as_ref().map(|url| {
                        let kind = crate::scene::kind(material, team);
                        textures.load(url, kind, || {
                            let image = crate::textures::load(&store, url, kind).ok()?;
                            let detail = crate::look::surface::bake(url, &image);
                            Some((image, detail))
                        })
                    });
                    (geometry.clone(), material.clone(), texture)
                }).collect();
                (parts, *frames, *looping, *duration)
            });
            *out.lock().unwrap() = Some(decoded);
        });
        self.slots.insert(key, Slot::Loading(slot));
    }

    /// The model: None while decoding, Some(None) if it failed.
    pub fn get(&mut self, path: &str, team: [u8; 3], _meshes: &mut Assets<Mesh>, materials: &mut Assets<crate::look::OriginalMaterial>, images: &mut Assets<Image>) -> Option<Option<Arc<AnimModel>>> {
        self.request(path, team);
        let key = (path.to_ascii_lowercase(), team);
        let decoded = match self.slots.get(&key)? {
            Slot::Ready(m) => return Some(m.clone()),
            Slot::Loading(slot) => slot.try_lock().ok()?.take()?,
        };
        let model = decoded.map(|(list, frames, looping, duration)| {
            let src = list.iter().map(|(_, m, _)| (m.texture.clone(), m.clone())).collect();
            Arc::new(AnimModel {
                src,
                parts: list
                    .into_iter()
                    .map(|(frames, material, image)| {
                        let (texture, detail) = image.map_or((None, None), |cell| {
                            let texture = cell.get().expect("loader published the texture before the model");
                            texture.lock().unwrap().upload(images)
                        });
                        AnimPart { frames, material: materials.add(crate::look::surface::material(&material, texture, detail)) }
                    })
                    .collect(),
                frames,
                looping,
                duration,
            })
        });
        if model.is_none() {
            self.failures.push(format!("aspect model {path} did not load"));
        }
        self.slots.insert(key, Slot::Ready(model.clone()));
        Some(model)
    }
}

#[cfg(test)]
mod anim_part_tests {
    use super::*;

    fn tri_mesh(x: f32) -> Mesh {
        let mut m = Mesh::new(bevy::mesh::PrimitiveTopology::TriangleList, bevy::asset::RenderAssetUsages::RENDER_WORLD);
        m.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[x, 0.0, 0.0], [x + 1.0, 0.0, 0.0], [x, 1.0, 0.0]]);
        m.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 0.0, 1.0]; 3]);
        m.insert_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0, 0.0]; 3]);
        m.insert_indices(bevy::mesh::Indices::U32(vec![0, 1, 2]));
        m
    }

    #[test]
    fn anim_part_uploads_frames_lazily_and_clamps_index() {
        let mut meshes = Assets::<Mesh>::default();
        let frames = shared_frames(vec![tri_mesh(0.0), tri_mesh(1.0), tri_mesh(2.0)]);
        let part = AnimPart { frames: frames.clone(), material: Handle::default() };
        let teammate = AnimPart { frames, material: Handle::default() };
        assert_eq!(meshes.len(), 0);
        let h1 = part.frame(1, &mut meshes).unwrap();
        assert_eq!(meshes.len(), 1);
        let h1_again = teammate.frame(1, &mut meshes).unwrap();
        assert_eq!(h1.id(), h1_again.id());
        assert_eq!(meshes.len(), 1);
        let h_last = part.frame(99, &mut meshes).unwrap();
        assert_ne!(h_last.id(), h1.id());
        assert_eq!(meshes.len(), 2);
        let h2 = part.frame(2, &mut meshes).unwrap();
        assert_eq!(h2.id(), h_last.id());
        assert_eq!(meshes.len(), 2);
    }

    #[test]
    fn aspect_textures_share_both_uploads_only_for_the_same_path_and_tint() {
        use crate::textures::Kind;
        let cache = AspectTextures::default();
        let decode = || Some((Image::default(), Some(Image::default())));
        let red = Kind::Team([255, 0, 0]);
        let first = cache.load("paint", red, decode);
        let repeat = cache.load("paint", red, || panic!("decoded twice"));
        let mut images = Assets::<Image>::default();
        let mut upload = |cell: &SharedTexture| cell.get().unwrap().lock().unwrap().upload(&mut images);
        let pair = upload(&first);
        assert_eq!(pair, upload(&repeat));
        for cell in [
            cache.load("paint", Kind::Color, decode),
            cache.load("paint", Kind::Team([0, 0, 255]), decode),
            cache.load("other", red, decode),
        ] {
            let other = upload(&cell);
            assert_ne!(pair.0, other.0);
            assert_ne!(pair.1, other.1);
        }
        assert_eq!(images.len(), 8);
    }

    #[test]
    fn concurrent_team_preloads_share_geometry_and_leave_materials_separate() {
        let Some(root) = crate::effects::reconstruction_root() else { return };
        let mut models = AnimatedModels::new(crate::preload::store(&root).unwrap(), crate::preload::fixes(&root).unwrap());
        let path = "Buildings/GER/GERCorps/GERCorpsUnpack.nif";
        let teams = [[255, 0, 0], [0, 0, 255], [0, 255, 0]];
        let pool = rayon::ThreadPoolBuilder::new().num_threads(2).build().unwrap();
        pool.install(|| {
            for team in teams {
                models.request(path, team);
            }
        });
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<crate::look::OriginalMaterial>::default();
        let mut images = Assets::<Image>::default();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let loaded = teams.map(|team| loop {
            if let Some(model) = models.get(path, team, &mut meshes, &mut materials, &mut images) {
                break model.expect("the multi-part original model must load");
            }
            assert!(std::time::Instant::now() < deadline, "aspect preload stalled");
            std::thread::sleep(std::time::Duration::from_millis(1));
        });
        assert_eq!(models.geometry.len(), 1);
        assert!(!loaded[0].parts.is_empty());
        for model in &loaded[1..] {
            assert_eq!(model.parts.len(), loaded[0].parts.len());
            for (first, other) in loaded[0].parts.iter().zip(&model.parts) {
                assert!(Arc::ptr_eq(&first.frames, &other.frames));
                assert_eq!(first.frame(0, &mut meshes), other.frame(0, &mut meshes));
                assert_ne!(first.material.id(), other.material.id());
            }
        }
        assert_eq!(meshes.len(), loaded[0].parts.len());
    }
}
