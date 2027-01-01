//! Plays one original effect NIF: node keyframes, billboard nodes, sprite
//! quads with alpha/colour/flip controllers and NiPSys particle emitters,
//! evaluated in NIF space and emitted as world-space quads. Ported from the
//! wgpu client's vfx/player.rs (same simulation); the camera-facing corner
//! maths of its particles.wgsl is done here on the CPU.
use super::nif::{Emitter, NifEffect, Sprite, color_at, step};
use super::render::{self, Quad, View};
use bevy::math::{Mat3, Mat4, Quat, Vec3, Vec4};

/// Native NIF (x, y, z) -> render (x, z, -y).
pub const NIF_TO_RENDER: Mat4 = Mat4::from_cols(
    Vec4::new(1.0, 0.0, 0.0, 0.0),
    Vec4::new(0.0, 0.0, -1.0, 0.0),
    Vec4::new(0.0, 1.0, 0.0, 0.0),
    Vec4::new(0.0, 0.0, 0.0, 1.0),
);

/// Emission and simulation sub-step (seconds): short emitter windows such as
/// the 1/30 s spark bursts are never skipped at low frame rates.
const SUBSTEP: f32 = 1.0 / 60.0;
/// Keep work bounded even after a long replay catch-up. Beyond one
/// second, spread the same steps across the full elapsed interval.
const MAX_STEPS: usize = 60;
/// Particles alive per emitter when the NIF does not say.
const DEFAULT_MAX: usize = 48;

#[derive(Clone, Copy)]
pub struct Rng(u32);

impl Rng {
    pub fn new(seed: u32) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9) | 1)
    }
    /// Uniform [0, 1).
    pub fn next(&mut self) -> f32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        (x >> 8) as f32 / (1u32 << 24) as f32
    }
    /// Uniform [-1, 1).
    pub fn sym(&mut self) -> f32 {
        self.next() * 2.0 - 1.0
    }

    /// NiPSysEmitter and its volume emitters use the 15-bit draw at 0x971AED.
    /// Keep its state local to the effect, separate from the simulation.
    fn particle_draw(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(0x343fd).wrapping_add(0x269ec3);
        ((self.0 >> 16) & 0x7fff) as f32 * (1.0 / 32767.0)
    }
}

#[derive(Clone, Copy)]
struct Particle {
    pos: Vec3,
    vel: Vec3,
    age: f32,
    life: f32,
    radius: f32,
    angle: f32,
    spin: f32,
}

#[derive(Default)]
struct EmitterState {
    // A slow emitter can span hundreds of frames between births. Keep
    // the fractional count accurate across repeated interval crossings.
    acc: f64,
    particles: Vec<Particle>,
}

/// A NiPSysColorModifier on a source-2 material supplies the diffuse RGBA.
/// Pack and crushed scenery use this path. Their per-particle opacity
/// replaces the static opacity of the material.
fn particle_tint(mut tint: Vec4, m: &super::nif::Material, vertex_colours: bool) -> Vec4 {
    let vertex_alpha = m.vc_ambient_diffuse && vertex_colours;
    if m.blended && m.blend == 0 && !m.vc_emissive && !vertex_alpha
        && m.akeys.is_none() && m.alpha > 0.0 && m.alpha < 1.0
    {
        tint.w *= m.alpha;
    }
    tint
}

/// Pack and smoke use vertex RGBA as both ambient and diffuse. Keep
/// additive, self-lit and material-controller effects on their own paths.
fn vertex_lit_system(e: &Emitter) -> bool {
    let m = &e.material;
    m.vc_ambient_diffuse && e.colors.as_ref().is_some_and(|k| !k.is_empty())
        && m.blended && m.blend == 0 && m.emissive == [0.0; 3] && m.ckeys.is_none()
}

#[test]
fn dust_material_opacity_preserves_smoke_curves_and_additive_effects() {
    let mut m: super::nif::Material = serde_json::from_str(r#"{"blended":true,"alpha":0.6}"#).unwrap();
    let tint = Vec4::new(0.7, 0.8, 0.9, 0.5);
    let apply = |m: &super::nif::Material| particle_tint(tint, m, true);
    assert_eq!(apply(&m), Vec4::new(0.7, 0.8, 0.9, 0.3));
    m.vc_ambient_diffuse = true;
    assert_eq!(apply(&m), tint);
    assert_eq!(particle_tint(tint, &m, false).w, 0.3);
    m.alpha = 0.4;
    assert_eq!(apply(&m), tint);
    assert_eq!(particle_tint(tint, &m, false).w, 0.2);
    m.alpha = 1.0;
    assert_eq!(apply(&m), tint);
    m.alpha = 0.0;
    assert_eq!(apply(&m), tint);
    m.alpha = 0.3;
    m.vc_ambient_diffuse = false;
    m.vc_emissive = true;
    assert_eq!(apply(&m), tint);
    m.vc_emissive = false;
    m.akeys = Some(Default::default());
    assert_eq!(apply(&m), tint);
    m.akeys = None;
    m.blend = 1;
    assert_eq!(apply(&m), tint);
}

fn sprite_colour(diffuse: Vec3, emissive: Vec3, self_lit: bool) -> Vec3 {
    if self_lit && emissive.max_element() > 0.0 {
        emissive.min(Vec3::ONE)
    } else {
        (emissive + diffuse * 0.8).min(Vec3::ONE)
    }
}

/// A radial light volume contains two half-quads per crossing sheet.
/// Store the overlap estimate with its additive blend mode for the shader.
/// Single decals and particle emitters retain their normal blend modes.
fn sprite_blend(blend: u8, self_lit: bool, quads: usize) -> u8 {
    if self_lit && blend == 1 && quads >= 4 && quads.is_multiple_of(2) {
        2 + (quads / 2).min(253) as u8
    } else {
        blend
    }
}

#[test]
fn night_fixture_keeps_distinct_material_intensities() {
    for lamp in [60., 66., 86., 124.] {
        let colour = Vec3::splat(lamp / 255.0);
        assert_eq!(sprite_colour(Vec3::ONE, colour, true), colour);
    }
    assert_eq!(sprite_colour(Vec3::ONE, Vec3::ZERO, true), Vec3::splat(0.8));
    assert_eq!(sprite_colour(Vec3::ONE, Vec3::splat(0.5), false), Vec3::ONE);
    assert_eq!(sprite_blend(1, true, 8), 6);
    assert_eq!(sprite_blend(1, true, 1), 1);
    assert_eq!(sprite_blend(0, true, 8), 0);
    assert_eq!(sprite_blend(1, false, 8), 1);
}

pub struct Player {
    fx: &'static NifEffect,
    /// NIF root -> render space (effect placement * axis conversion).
    transform: Mat4,
    scale: f32,
    pub age: f32,
    /// No emission after this age; sprites hidden after it too.
    pub emit_until: f32,
    /// Multiplies every colour (alpha in w).
    pub tint: Vec4,
    /// Night fixtures supply their own brightness in NiMaterialProperty.
    pub self_lit: bool,
    world: Vec<Mat4>,
    /// Per node: 1 = needed for emission, 2 = needed for sprites (the
    /// emitter / sprite nodes and their ancestors); others are skipped.
    needed: Vec<u8>,
    visible: Vec<bool>,
    emitters: Vec<EmitterState>,
    rng: Rng,
    /// Texture layer for NIF texture -1 (untextured).
    white: u16,
}

impl Player {
    pub fn new(fx: &'static NifEffect, placement: Mat4, scale: f32, emit_until: f32, seed: u32, white: u16) -> Self {
        let transform = placement * Mat4::from_scale(Vec3::splat(scale)) * NIF_TO_RENDER;
        let mut player = Self {
            fx,
            transform,
            scale,
            age: 0.0,
            emit_until,
            tint: Vec4::ONE,
            self_lit: false,
            world: vec![Mat4::IDENTITY; fx.nodes.len()],
            needed: needed_nodes(fx),
            visible: vec![true; fx.nodes.len()],
            emitters: fx.emitters.iter().map(|_| EmitterState::default()).collect(),
            rng: Rng::new(seed),
            white,
        };
        // Negative controller start times are pre-roll: simulate them now.
        let preroll = fx.emitters.iter().map(Emitter::preroll).fold(0.0, f32::max).min(2.0);
        if preroll > 0.0 {
            player.age = -preroll;
            let mut left = preroll;
            while left > 1e-4 {
                let dt = left.min(SUBSTEP);
                player.step(dt, usize::MAX);
                left -= dt;
            }
            player.age = 0.0;
        }
        player.eval_nodes();
        // Local matrices and inherited visibility in a controller-free
        // branch never change. The attachment transform is applied later,
        // so keep these exact initial results across moves and substeps.
        for (i, node) in fx.nodes.iter().enumerate() {
            let dynamic_parent = node.p >= 0 && (node.p as usize) < i && player.needed[node.p as usize] != 0;
            if !dynamic_parent && node.kf.is_none() && node.vis.is_none() {
                player.needed[i] = 0;
            }
        }
        while player.needed.last() == Some(&0) {
            player.needed.pop();
        }
        player
    }

    /// Move an attached effect with its owner (new placement, same scale).
    pub fn set_placement(&mut self, placement: Mat4) {
        self.transform = placement * Mat4::from_scale(Vec3::splat(self.scale)) * NIF_TO_RENDER;
    }

    pub fn origin(&self) -> Vec3 {
        self.transform.w_axis.truncate()
    }

    pub fn finished(&self) -> bool {
        self.age >= self.emit_until && self.emitters.iter().all(|e| e.particles.is_empty())
    }

    /// Stop emitting now; live particles finish their lives.
    pub fn stop(&mut self) {
        self.emit_until = self.emit_until.min(self.age);
    }

    fn eval_nodes(&mut self) {
        self.eval_nodes_masked(3);
    }

    fn eval_nodes_masked(&mut self, mask: u8) {
        let t = self.age.max(0.0);
        for (i, (&needed, node)) in self.needed.iter().zip(&self.fx.nodes).enumerate() {
            if needed & mask == 0 {
                continue;
            }
            let local = node.local(t);
            let mut vis = !node.hidden && node.vis.as_ref().is_none_or(|v| v.visible(t));
            let world = if node.p >= 0 && (node.p as usize) < i {
                vis &= self.visible[node.p as usize];
                self.world[node.p as usize] * local
            } else {
                local
            };
            self.world[i] = world;
            self.visible[i] = vis;
        }
    }

    /// Advance by `dt` seconds. `budget` caps newly emitted particles.
    pub fn update(&mut self, dt: f32, budget: usize) -> usize {
        self.update_from(dt, budget, self.origin())
    }

    /// World-space particles stay where they were emitted. When a frame
    /// contains several substeps, distribute new births along the motion
    /// of the attachment instead of emitting the whole frame at its end.
    pub(super) fn update_from(&mut self, dt: f32, budget: usize, from: Vec3) -> usize {
        let mut emitted = 0;
        if dt > 0.0 && dt.is_finite() {
            let end = self.transform.w_axis;
            let steps = ((dt / SUBSTEP).ceil() as usize).clamp(1, MAX_STEPS);
            let h = dt / steps as f32;
            let moving = steps > 1 && from != end.truncate();
            for i in 0..steps {
                if moving {
                    let at = (i as f32 + 0.5) / steps as f32;
                    self.transform.w_axis = from.lerp(end.truncate(), at).extend(1.0);
                }
                emitted += self.step(h, budget.saturating_sub(emitted));
            }
            self.transform.w_axis = end;
        }
        // Sprite nodes only matter while sprites draw.
        if self.age < self.emit_until && !self.fx.sprites.is_empty() {
            self.eval_nodes_masked(2);
        }
        emitted
    }

    fn step(&mut self, h: f32, budget: usize) -> usize {
        let t0 = self.age;
        self.age += h;
        let emitting = t0 < self.emit_until;
        if emitting && !self.fx.emitters.is_empty() {
            self.eval_at(t0);
        }
        let mut emitted = 0;
        for ei in 0..self.fx.emitters.len() {
            self.simulate(ei, h);
            if emitting && emitted < budget {
                emitted += self.emit(ei, t0, h, budget - emitted);
            }
        }
        emitted
    }

    fn eval_at(&mut self, t: f32) {
        let saved = self.age;
        self.age = t;
        self.eval_nodes_masked(1);
        self.age = saved;
    }

    fn simulate(&mut self, ei: usize, h: f32) {
        let fx: &'static NifEffect = self.fx;
        let e = &fx.emitters[ei];
        let t = self.age.max(0.0);
        let mut accel = Vec3::ZERO;
        for g in &e.gravity {
            if g.active.as_ref().is_some_and(|a| !a.visible(t)) {
                continue;
            }
            let axis = self.transform.transform_vector3(Vec3::from(g.axis));
            accel += axis.normalize_or_zero() * g.strength * self.scale;
        }
        let mut drags: [(Vec3, f32); 4] = [(Vec3::ZERO, 0.0); 4];
        let mut n_drags = 0;
        for d in e.drag.iter().filter(|d| d.active.as_ref().is_none_or(|a| a.visible(t))).take(4) {
            let axis = self.transform.transform_vector3(Vec3::from(d.axis)).normalize_or_zero();
            // NiPSysDragModifier 0x8E5423: the velocity component on
            // the drag axis loses pct * elapsed * [0xAC0D3C]. Bound
            // long replay catch-up steps so the drag cannot reverse it.
            drags[n_drags] = (axis, (d.pct * h * 30.000029).clamp(0.0, 1.0));
            n_drags += 1;
        }
        let floor = e.collider.as_ref().map(|c| (self.transform.transform_point3(Vec3::new(0.0, 0.0, c.z)).y, c.bounce, c.die));
        let state = &mut self.emitters[ei];
        let advance = |p: &mut Particle| {
            p.age += h;
            if p.age >= p.life {
                return false;
            }
            p.vel += accel * h;
            for (axis, f) in &drags[..n_drags] {
                let along = p.vel.dot(*axis);
                p.vel -= *axis * along * *f;
            }
            p.pos += p.vel * h;
            p.angle += p.spin * h;
            if let Some((y, bounce, die)) = floor
                && p.pos.y < y
                && p.vel.y < 0.0
            {
                if die {
                    return false;
                }
                p.pos.y = y;
                p.vel.y = -p.vel.y * bounce;
                p.vel.x *= 0.7;
                p.vel.z *= 0.7;
            }
            true
        };
        if vertex_lit_system(e) {
            // 0x8E73E4 -> 0x8E5EE0 / 0x8C2F10: retire a particle by
            // copying the last live slot over it. The renderer consumes
            // these slots in order, so stable compaction changes overlaps.
            let mut i = 0;
            while i < state.particles.len() {
                if advance(&mut state.particles[i]) {
                    i += 1;
                } else {
                    state.particles.swap_remove(i);
                }
            }
        } else {
            state.particles.retain_mut(advance);
        }
    }

    fn emit(&mut self, ei: usize, t: f32, h: f32, budget: usize) -> usize {
        let fx: &'static NifEffect = self.fx;
        let e = &fx.emitters[ei];
        let shape = &e.emitter;
        let Some(ctl) = &e.ctl.emit else { return 0 };
        let lt = ctl.timing.local(t);
        if !ctl.vis.is_empty() && !step(&ctl.vis, lt) {
            self.emitters[ei].acc = 0.0;
            return 0;
        }
        if shape.active.as_ref().is_some_and(|a| !a.visible(t.max(0.0))) {
            return 0;
        }
        let rate = ctl.rate.as_ref().map_or(0.0, |r| r.eval1(lt)).max(0.0);
        let max = e.max.map_or(DEFAULT_MAX, |m| m as usize).clamp(1, 512);
        let state = &mut self.emitters[ei];
        state.acc += f64::from(rate) * f64::from(h);
        let room = max.saturating_sub(state.particles.len());
        let births = state.acc.floor() as usize;
        state.acc -= births as f64;
        let fraction = state.acc as f32;
        let mut n = births;
        if n > room {
            n = room;
            state.acc = 0.0;
        }
        n = n.min(budget);
        if n == 0 {
            return 0;
        }
        let obj = if shape.obj >= 0 && (shape.obj as usize) < self.world.len() {
            self.world[shape.obj as usize]
        } else if e.node < self.world.len() {
            self.world[e.node]
        } else {
            Mat4::IDENTITY
        };
        let obj_rot = Mat3::from_mat4(obj);
        let size = shape.size.unwrap_or([0.0; 3]);
        let radius = e.ctl.radius.as_ref().map_or(shape.radius, |r| r.eval1(t.max(0.0)));
        let base_speed = e.ctl.speed.as_ref().map_or(shape.speed, |r| r.eval1(t.max(0.0)));
        // The legacy NiParticleSystemController is also represented as
        // a box, but has no NiPSysData vertex count or volume dimensions.
        let volume = e.max.is_some() && matches!(shape.shape.as_str(), "box" | "sphere" | "cylinder");
        for index in 0..n {
            let rng = &mut self.rng;
            // 0x8E9A5C..0x8E9B49 draws speed, declination, planar angle
            // and lifetime before the volume samples even for zero variance.
            let draws = volume.then(|| std::array::from_fn::<_, 4, _>(|_| rng.particle_draw() - 0.5));
            let decl = shape.decl + shape.decl_var * draws.map_or_else(|| rng.sym(), |d| d[1] * 2.0);
            let planar = shape.planar + shape.planar_var * draws.map_or_else(|| rng.sym(), |d| d[2] * 2.0);
            let local_dir = Vec3::new(decl.sin() * planar.cos(), decl.sin() * planar.sin(), decl.cos());
            let (pos_root, dir_root) = match shape.shape.as_str() {
                "mesh" => {
                    let points = shape.points.as_deref().unwrap_or(&[]);
                    if points.is_empty() {
                        (obj.transform_point3(Vec3::ZERO), obj_rot * local_dir)
                    } else {
                        let p = points[((rng.next() * points.len() as f32) as usize).min(points.len() - 1)];
                        let base = match shape.vel_type.unwrap_or(0) {
                            0 => Vec3::new(p[3], p[4], p[5]),
                            1 => Vec3::new(rng.sym(), rng.sym(), rng.sym()),
                            _ => Vec3::from(shape.axis.unwrap_or([0.0, 0.0, 1.0])),
                        }
                        .normalize_or(Vec3::Z);
                        // tilt the base direction by the declination cone
                        let tilt = Quat::from_rotation_arc(Vec3::Z, base);
                        (Vec3::new(p[0], p[1], p[2]), tilt * local_dir)
                    }
                }
                "sphere" | "cylinder" => {
                    // 0x8E2370 / 0x8E6580 sample a linear radius first.
                    // Uniform volume sampling pushes too much smoke to the rim.
                    let r = rng.particle_draw() * size[0];
                    let (sin, cos) = (rng.particle_draw() * std::f32::consts::TAU).sin_cos();
                    let third = rng.particle_draw();
                    let (xy, z) = if shape.shape == "sphere" {
                        let (s, c) = (third * std::f32::consts::TAU).sin_cos();
                        (r * s, r * c)
                    } else {
                        (r, (third - 0.5) * size[1])
                    };
                    (obj.transform_point3(Vec3::new(cos * xy, sin * xy, z)), obj_rot * local_dir)
                }
                _ if volume => {
                    // 0x8E6C77: the first two random coordinates are Y, X.
                    let y = (rng.particle_draw() - 0.5) * size[1];
                    let x = (rng.particle_draw() - 0.5) * size[0];
                    let z = (rng.particle_draw() - 0.5) * size[2];
                    (obj.transform_point3(Vec3::new(x, y, z)), obj_rot * local_dir)
                }
                _ => {
                    let o = Vec3::new((rng.next() - 0.5) * size[0], (rng.next() - 0.5) * size[1], (rng.next() - 0.5) * size[2]);
                    (obj.transform_point3(o), obj_rot * local_dir)
                }
            };
            let speed = (base_speed + shape.speed_var * draws.map_or_else(|| rng.sym() * 0.5, |d| d[0])).max(0.0);
            let life = (shape.life + shape.life_var * draws.map_or_else(|| rng.sym() * 0.5, |d| d[3])).max(shape.life * 0.3).max(0.05);
            let (lag, spin, angle) = if volume {
                // 0x89CF60 computes age since each emission interval
                // crossed. The rotation modifier starts at zero (0x8E350D)
                // and advances by elapsed * initial_speed (0x8E33BC).
                let lag = (((births - index - 1) as f32 + fraction) / rate).min(h);
                let spin = e.rot_speed.unwrap_or(0.0);
                (lag, spin, lag * spin)
            } else {
                let spin = e.rot_speed.unwrap_or(0.0) * if rng.next() < 0.5 { -1.0 } else { 1.0 } * (0.6 + 0.4 * rng.next());
                let angle = if e.rot_speed.is_some() { rng.next() * std::f32::consts::TAU } else { 0.0 };
                (rng.next() * h, spin, angle)
            };
            let vel = self.transform.transform_vector3(dir_root.normalize_or_zero() * speed);
            let pos = self.transform.transform_point3(pos_root) + vel * lag;
            self.emitters[ei].particles.push(Particle { pos, vel, age: lag, life, radius: radius.max(0.005) * self.scale, angle, spin });
        }
        n
    }

    /// Append this frame's quads.
    pub fn render(&self, view: &View, out: &mut Vec<Quad>, limit: usize) {
        if self.age < self.emit_until {
            for sprite in &self.fx.sprites {
                if out.len() >= limit {
                    return;
                }
                self.render_sprite(sprite, view, out, limit);
            }
        }
        for (ei, e) in self.fx.emitters.iter().enumerate() {
            let m = &e.material;
            let colours = e.colors.as_ref().filter(|keys| !keys.is_empty());
            let tint = particle_tint(self.tint, m, colours.is_some());
            let layer = if m.tex >= 0 { m.tex as u16 } else { self.white };
            let blend = if m.blended { m.blend } else { 0 };
            let vertex_lit = vertex_lit_system(e);
            let first = out.len();
            let grow = e.grow.unwrap_or(0.0);
            let fade = e.fade.unwrap_or(0.0);
            for p in &self.emitters[ei].particles {
                if out.len() >= limit {
                    return;
                }
                let mut s: f32 = 1.0;
                if grow > 1e-4 && p.age < grow {
                    s = p.age / grow;
                }
                if fade > 1e-4 && p.age > p.life - fade {
                    s = s.min((p.life - p.age) / fade);
                }
                if s <= 0.0 {
                    continue;
                }
                let color = match colours {
                    Some(keys) => color_at(keys, (p.age / p.life).clamp(0.0, 1.0)),
                    _ => Vec4::from(e.emitter.color),
                } * tint;
                if color.w <= 0.002 && blend < 2 {
                    continue;
                }
                // 0x88EB84..0x88EEF6 reads position, colour, growth and
                // radius. The NiPSysRotationModifier quaternion is not a
                // screen-space rotation of the camera-facing rectangle.
                let angle = if vertex_lit { 0.0 } else { p.angle };
                let mut quad = Quad::billboard(view, p.pos, p.radius * s, angle, color, layer, blend);
                quad.vertex_lit = vertex_lit;
                quad.continues_system = vertex_lit && out.len() != first;
                out.push(quad);
            }
        }
    }

    /// The axes of a billboard at `anchor`: to the camera, or for bb mode 1 with
    /// the node's Y vertical turned about the upright.
    fn facing(&self, wb: &Mat4, mode: u8, anchor: Vec3, view: &View) -> (Vec3, Vec3, Vec3) {
        if mode == 1 {
            let y = self.transform.transform_vector3(wb.y_axis.truncate()).normalize_or_zero();
            if y.y.abs() > 0.5 {
                let mut h = view.eye - anchor;
                h.y = 0.0;
                let back = if h.length_squared() > 1e-6 { h.normalize() } else { view.back };
                let right = Vec3::Y.cross(back);
                return if y.y < 0.0 { (-right, -Vec3::Y, back) } else { (right, Vec3::Y, back) };
            }
        }
        (view.right, view.up, view.back)
    }

    fn render_sprite(&self, sprite: &Sprite, view: &View, out: &mut Vec<Quad>, limit: usize) {
        let fx = self.fx;
        let t = self.age.max(0.0);
        let node = sprite.node;
        if node >= self.world.len() || !self.visible[node] {
            return;
        }
        let m = &sprite.material;
        let mut alpha = m.akeys.as_ref().map_or(m.alpha, |k| k.eval1(t));
        let mut diffuse = Vec3::from(m.color);
        let mut emissive = Vec3::from(m.emissive);
        if let Some(c) = &m.ckeys {
            let v = Vec3::from(c.track.eval3(t));
            match c.target {
                1 => diffuse = v,
                3 => emissive = v,
                _ => {}
            }
        }
        // White diffuse is the texture's modulator for a self-lit lamp.
        // Adding a daylight term saturates the beam, bloom and window layers
        // before the renderer combines them.
        let mut rgb = sprite_colour(diffuse, emissive, self.self_lit);
        if let Some(vc) = sprite.vcolor {
            rgb *= Vec3::new(vc[0], vc[1], vc[2]);
            alpha *= vc[3];
        }
        let color = Vec4::new(rgb.x, rgb.y, rgb.z, alpha.clamp(0.0, 1.0)) * self.tint;
        let blend = if m.blended { sprite_blend(m.blend, self.self_lit, sprite.quads.len()) } else { 0 };
        if color.w <= 0.003 && blend != 2 {
            return;
        }
        let mut tex = m.tex;
        if let Some(flip) = &m.flip
            && !flip.frames.is_empty()
            && flip.delta > 1e-4
        {
            let lt = flip.timing.local(t) - flip.timing.start;
            let f = ((lt / flip.delta).floor().max(0.0) as usize) % flip.frames.len();
            tex = flip.frames[f];
        }
        let layer = if tex >= 0 { tex as u16 } else { self.white };
        // The billboards the sprite stands in (the node itself included), nearest first.
        let mut boards = [(0usize, 0u8); 4];
        let mut count = 0;
        if sprite.post.is_none() {
            let mut i = node as i32;
            while i >= 0 && count < boards.len() {
                let n = &fx.nodes[i as usize];
                if let Some(mode) = n.bb {
                    boards[count] = (i as usize, mode);
                    count += 1;
                }
                i = n.p;
            }
        }
        let boards = &boards[..count];
        match boards.first() {
            Some(&(b, mode)) => {
                if boards.iter().any(|&(b, _)| self.world[b].determinant().abs() < 1e-12) {
                    return;
                }
                let wb = self.world[b];
                let rel = wb.inverse() * self.world[node];
                let scale = wb.x_axis.truncate().length() * self.scale;
                // A billboard inside another one is carried round as the outer one turns.
                let (outer, _) = boards[count - 1];
                let place = self.transform.transform_point3(self.world[outer].w_axis.truncate());
                let mut anchor = place;
                for pair in boards.windows(2).rev() {
                    let ((inner, _), (outer, mode)) = (pair[0], pair[1]);
                    let wo = self.world[outer];
                    let (right, up, back) = self.facing(&wo, mode, anchor, view);
                    let p = wo.inverse().transform_point3(self.world[inner].w_axis.truncate()) * wo.x_axis.truncate().length() * self.scale;
                    anchor += right * p.x + up * p.y + back * p.z;
                }
                // The atomic bomb's flash is a plain white sheet, 135 m wide and 81 m before the
                // bomb: the whole screen in the original's far and narrow view. The Modern camera
                // stands nearer than that, so there the flash is laid over the screen.
                if tex < 0 && view.is_wide() && sprite.quads.iter().any(|q| sheet_width(q, &rel) * scale > FLASH_WIDTH) {
                    let color = color * Vec4::new(1.0, 1.0, 1.0, view.flash_strength(place));
                    if color.w > 0.003 && out.len() < limit {
                        out.push(Quad { corners: [place; 4], uv: [[0.0; 2]; 4], color: color.to_array(), layer: render::FLASH_LAYER, blend, vertex_lit: false, continues_system: false });
                    }
                    return;
                }
                let (right, up, back) = self.facing(&wb, mode, anchor, view);
                for q in &sprite.quads {
                    if out.len() >= limit || q.len() < 20 {
                        return;
                    }
                    let mut corners = [Vec3::ZERO; 4];
                    let mut uv = [[0.0; 2]; 4];
                    for c in 0..4 {
                        let p = rel.transform_point3(Vec3::new(q[c * 5], q[c * 5 + 1], q[c * 5 + 2])) * scale;
                        corners[c] = anchor + right * p.x + up * p.y + back * p.z;
                        uv[c] = [q[c * 5 + 3], q[c * 5 + 4]];
                    }
                    out.push(Quad { corners, uv, color: color.to_array(), layer, blend, vertex_lit: false, continues_system: false });
                }
            }
            None => {
                let mut to_root = self.world[node];
                if let Some(post) = &sprite.post {
                    to_root = Mat4::from_cols_array(post) * to_root;
                }
                let full = self.transform * to_root;
                for q in &sprite.quads {
                    if out.len() >= limit || q.len() < 20 {
                        return;
                    }
                    let mut corners = [Vec3::ZERO; 4];
                    let mut uv = [[0.0; 2]; 4];
                    for c in 0..4 {
                        corners[c] = full.transform_point3(Vec3::new(q[c * 5], q[c * 5 + 1], q[c * 5 + 2]));
                        uv[c] = [q[c * 5 + 3], q[c * 5 + 4]];
                    }
                    out.push(Quad { corners, uv, color: color.to_array(), layer, blend, vertex_lit: false, continues_system: false });
                }
            }
        }
    }
}

/// An untextured sheet wider than this (metres) is a flash meant for the whole screen.
const FLASH_WIDTH: f32 = 100.0;

/// The length of a sprite quad's first side.
fn sheet_width(q: &[f32], to: &Mat4) -> f32 {
    if q.len() < 20 {
        return 0.0;
    }
    let corner = |c: usize| to.transform_point3(Vec3::new(q[c * 5], q[c * 5 + 1], q[c * 5 + 2]));
    corner(0).distance(corner(1))
}

/// The nodes emission and sprites read (with their ancestors).
fn needed_nodes(fx: &NifEffect) -> Vec<u8> {
    let mut needed = vec![0u8; fx.nodes.len()];
    let mark = |start: i32, bit: u8, needed: &mut Vec<u8>| {
        let mut i = start;
        while i >= 0 && (i as usize) < fx.nodes.len() {
            if needed[i as usize] & bit != 0 {
                break;
            }
            needed[i as usize] |= bit;
            i = fx.nodes[i as usize].p;
        }
    };
    for e in &fx.emitters {
        mark(e.node as i32, 1, &mut needed);
        mark(e.emitter.obj, 1, &mut needed);
    }
    for s in &fx.sprites {
        mark(s.node as i32, 2, &mut needed);
    }
    needed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dust() -> Player {
        let fx = dust_effect();
        Player::new(Box::leak(Box::new(fx)), Mat4::IDENTITY, 1.0, f32::INFINITY, 19, 0)
    }

    #[test]
    fn cached_static_nodes_match_full_evaluation_across_attachment_moves() {
        let mut fx = dust_effect();
        fx.nodes = serde_json::from_str(r#"[
            {"p":-1,"t":[4,5,6],"q":[0,0,0,1],"s":1},
            {"p":0,"t":[0,1,0],"q":[0,0,0,1],"s":2,
             "kf":{"start":0,"stop":1,"t":{"k":[[0,0,1,0],[1,0,5,0]]}},
             "vis":{"start":0,"stop":1,"k":[[0,1],[0.5,0]]}},
            {"p":1,"t":[1,0,0],"q":[0,0,0,1],"s":1},
            {"p":0,"t":[0,0,2],"q":[0,0,0,1],"s":1}
        ]"#).unwrap();
        fx.emitters[0].node = 2;
        fx.emitters[0].emitter.obj = 3;
        let fx: &'static NifEffect = Box::leak(Box::new(fx));
        let make = || Player::new(fx, Mat4::IDENTITY, 1., f32::INFINITY, 19, 0);
        let mut cached = make();
        let mut reference = make();
        reference.needed = needed_nodes(fx);
        assert_eq!(cached.needed, [0, 1, 1]);
        for i in 1..=18 {
            let place = Mat4::from_translation(Vec3::X * i as f32);
            cached.set_placement(place);
            reference.set_placement(place);
            assert_eq!(cached.update(0.075, 80), reference.update(0.075, 80));
            assert_eq!(cached.world, reference.world);
            assert_eq!(cached.visible, reference.visible);
            assert_eq!(cached.rng.0, reference.rng.0);
            let positions = |p: &Player| p.emitters[0].particles.iter().map(|v| v.pos).collect::<Vec<_>>();
            assert_eq!(positions(&cached), positions(&reference));
        }
    }

    fn dust_effect() -> NifEffect {
        serde_json::from_str(r#"{
            "duration": 1, "nodes": [], "sprites": [],
            "emitters": [{
                "world": true, "node": 0, "max": 120, "blended": true,
                "ctl": {"emit":{"start":0,"stop":1,"rate":{"k":[[0,60]]}}},
                "emitter": {
                    "shape":"box", "speed":0, "speed_var":0, "decl":0, "decl_var":0,
                    "planar":0, "planar_var":0, "life":1, "life_var":0,
                    "color":[1,1,1,1], "radius":1
                }
            }]
        }"#).unwrap()
    }

    #[test]
    fn round_volumes_draw_radius_then_azimuth_then_inclination_or_height() {
        // For seed 19 the location draws after the four common emitter
        // draws are 18223, 2996, 9099. Expected points include NIF_TO_RENDER.
        for (shape, point) in [
            ("sphere", Vec3::new(0.9196272, -0.1925265, -0.5952989)),
            ("cylinder", Vec3::new(0.9337212, -0.8892483, -0.6044223)),
        ] {
            let mut fx = dust_effect();
            let e = &mut fx.emitters[0];
            e.emitter.shape = shape.into();
            e.emitter.size = Some([2.0, 4.0, 0.0]);
            e.rot_speed = Some(3.0);
            let mut player = Player::new(Box::leak(Box::new(fx)), Mat4::IDENTITY, 1.0, f32::INFINITY, 19, 0);
            assert_eq!(player.step(1.5 / 60.0, 8), 1);
            let p = &player.emitters[0].particles[0];
            assert!(p.pos.distance(point) < 1e-6, "{shape}: {:?}", p.pos);
            assert!((p.age - 0.5 / 60.0).abs() < 1e-6);
            assert!((p.angle - 0.025).abs() < 1e-6);
            assert_eq!(player.rng.0, 2743833888);
        }
    }

    #[test]
    #[ignore = "requires the supplied smoke effect NIFs"]
    fn round_smoke_keeps_positions_and_rotation_across_frame_rates() {
        use crate::effects::extract;
        for (path, index, expected) in [
            ("Effects/SpecialOps/SmokeBarrage/SmokeLargeCloud.nif", 0, 3),
            ("Effects/BurningEffects/LingeringSmoke.nif", 2, 2),
        ] {
            let bytes = aa_ui::fs::DataRoot::workspace_default().read(path).unwrap();
            let file = aa_formats::nif::load(&bytes).unwrap();
            let fx: &'static NifEffect = Box::leak(Box::new(extract::extract(&file, path, &mut extract::Textures::default()).unwrap()));
            let at_second = |fps: usize| {
                let mut player = Player::new(fx, Mat4::IDENTITY, 1.0, f32::INFINITY, 19, 0);
                for _ in 0..fps {
                    player.update(1.0 / fps as f32, 90);
                }
                player
            };
            let normal = at_second(60);
            let reference = &normal.emitters[index].particles;
            assert_eq!(reference.len(), expected, "{path} at 60 FPS");
            for fps in [240, 600] {
                let fast = at_second(fps);
                let particles = &fast.emitters[index].particles;
                assert_eq!(particles.len(), expected, "{path} at {fps} FPS");
                for (a, b) in reference.iter().zip(particles) {
                    assert!(a.pos.distance(b.pos) < 1e-4, "{path} at {fps} FPS: {:?} vs {:?}", a.pos, b.pos);
                    assert!((a.age - b.age).abs() < 1e-5);
                    assert!((a.angle - b.angle).abs() < 1e-5);
                    assert!((a.angle - a.age * fx.emitters[index].rot_speed.unwrap()).abs() < 1e-5);
                }
            }
        }
    }

    #[test]
    fn a_flash_in_two_billboards_stands_before_the_bomb_and_fills_the_modern_view() {
        // the atomic bomb's flash: a 120 m sheet, 80 m before the bomb in the outer billboard
        let fx: NifEffect = serde_json::from_str(r#"{
            "duration": 1, "emitters": [],
            "nodes": [
                {"p":-1, "t":[0,0,10], "q":[0.7071068,0,0,0.7071068], "s":1, "bb":0},
                {"p":0, "t":[0,0,80], "q":[0,0,0.7071068,0.7071068], "s":1, "bb":0},
                {"p":1, "t":[0,0,0], "q":[0,0,0,1], "s":40}
            ],
            "sprites": [{"node":2, "blended":true, "quads":[[-1.5,-1.5,0,0,0, 1.5,-1.5,0,1,0, -1.5,1.5,0,0,1, 1.5,1.5,0,1,1]]}]
        }"#).unwrap();
        let bomb = Vec3::new(30.0, 0.0, -50.0);
        let player = Player::new(Box::leak(Box::new(fx)), Mat4::from_translation(bomb), 1.0, f32::INFINITY, 19, 0);
        let turn = Quat::from_euler(bevy::math::EulerRot::YXZ, 0.7, -0.6, 0.0);
        let mut view = View { right: turn * Vec3::X, up: turn * Vec3::Y, back: turn * Vec3::Z, ..Default::default() };
        let drawn = |view: &View| {
            let mut quads = Vec::new();
            player.render(view, &mut quads, 10);
            (render::take_flash(&mut quads), quads)
        };
        // the original's far view: the sheet itself, 80 m nearer to the camera than the bomb
        let place = bomb + Vec3::Y * 10.0;
        view.eye = place + view.back * 155.0;
        let (flash, quads) = drawn(&view);
        assert_eq!((flash, quads.len()), (0.0, 1));
        let sheet = quads[0].corners;
        assert!(((sheet[0] + sheet[3]) * 0.5).distance(place + view.back * 80.0) < 1e-3);
        assert!((sheet[0].distance(sheet[1]) - 120.0).abs() < 1e-3);
        // the Modern view, nearer than the sheet: the whole screen instead
        view.eye = place + view.back * 57.0;
        view.tan_half_y = 0.36;
        let (flash, quads) = drawn(&view);
        assert_eq!((flash, quads.len()), (1.0, 0));
    }

    #[test]
    fn box_births_have_the_age_of_their_rate_crossing() {
        let mut player = dust();
        player.step(2.5 / 60.0, 8);
        let p = &player.emitters[0].particles;
        assert_eq!(p.len(), 2);
        assert!((p[0].age - 1.5 / 60.0).abs() < 1e-6);
        assert!((p[1].age - 0.5 / 60.0).abs() < 1e-6);
    }

    #[test]
    #[ignore = "requires the supplied unpacking effect NIF"]
    fn unpacking_dust_keeps_its_authored_spin_and_fade_across_frame_rates() {
        use crate::effects::extract;
        let path = "Effects/Construction/Pack.nif";
        let bytes = aa_ui::fs::DataRoot::workspace_default().read(path).unwrap();
        let file = aa_formats::nif::load(&bytes).unwrap();
        let fx: &'static NifEffect = Box::leak(Box::new(extract::extract(&file, path, &mut extract::Textures::default()).unwrap()));
        let at_one_second = |fps: usize| {
            let mut p = Player::new(fx, Mat4::IDENTITY, 1.0, f32::INFINITY, 19, 0);
            for _ in 0..fps {
                p.update(1.0 / fps as f32, 90);
            }
            p
        };
        let (normal, fast) = (at_one_second(60), at_one_second(240));
        let particles = &normal.emitters[0].particles;
        assert_eq!(particles.len(), 22);
        assert_eq!(particles.len(), fast.emitters[0].particles.len());
        for (i, (a, b)) in particles.iter().zip(&fast.emitters[0].particles).enumerate() {
            let age = 1.0 - (i + 1) as f32 / 22.31405;
            assert!((a.age - age).abs() < 1e-5 && (b.age - age).abs() < 1e-5);
            assert!((a.angle - age * 0.018849555).abs() < 1e-5);
            assert!((a.angle - b.angle).abs() < 1e-5);
            assert!((a.pos.x - b.pos.x).abs() < 1e-4 && (a.pos.z - b.pos.z).abs() < 1e-4);
        }
        let mut quads = Vec::new();
        normal.render(&View::default(), &mut quads, 90);
        assert_eq!(quads.len(), particles.len());
        assert!(quads.iter().all(|q| q.vertex_lit));
        assert!(!quads[0].continues_system);
        assert!(quads[1..].iter().all(|q| q.continues_system));
        assert_eq!(quads[0].corners[0].y, quads[0].corners[1].y);
        assert_eq!(quads[0].corners[0].x, quads[0].corners[2].x);
        let expected = color_at(fx.emitters[0].colors.as_ref().unwrap(), particles[0].age / particles[0].life);
        assert_eq!(quads[0].color, expected.to_array());
        assert!(quads[0].color[3] > 0.6);
        let diameter = quads[0].corners[0].distance(quads[0].corners[1]);
        assert!((diameter - 8.0 * particles[0].age / 2.5).abs() < 1e-4);
        let mut retiring = normal;
        retiring.stop();
        let slots = &mut retiring.emitters[0].particles;
        let last_life = slots.last().unwrap().life;
        slots[0].life = slots[0].age;
        retiring.update(SUBSTEP, 0);
        assert_eq!(retiring.emitters[0].particles.len(), 21);
        assert_eq!(retiring.emitters[0].particles[0].life, last_life);
    }

    #[test]
    fn first_frame_is_drawable_and_moving_dust_stays_in_world_space() {
        let mut player = dust();
        assert_eq!(player.update(SUBSTEP, 10), 1);
        let mut quads = Vec::new();
        player.render(&View::default(), &mut quads, 10);
        assert_eq!(quads.len(), 1);
        let end = Vec3::X * 4.0;
        player.set_placement(Mat4::from_translation(end));
        assert_eq!(player.update_from(4.0 * SUBSTEP, 10, Vec3::ZERO), 4);
        assert_eq!(player.origin(), end);
        let particles = &player.emitters[0].particles;
        assert_eq!(particles[0].pos, Vec3::ZERO);
        for (i, p) in particles[1..].iter().enumerate() {
            assert!((p.pos.x - (i as f32 + 0.5)).abs() < 1e-5);
        }
    }

    #[test]
    fn stopped_smoke_ages_once_over_catch_up_and_respects_birth_budget() {
        let mut player = dust();
        assert_eq!(player.update(0.25, 3), 3);
        player.stop();
        let age = player.age;
        assert_eq!(player.update(0.0, 10), 0);
        assert_eq!(age, player.age);
        assert!(!player.finished());
        assert_eq!(player.update(4.0, 10), 0);
        assert!(player.finished());
        assert!((player.age - age - 4.0).abs() < 1e-5);
    }
}
