//! View.Swivel for scenery rooted at the placement's base. Merged meshes
//! retain one joint index per vertex. Only changed rotations reach the GPU.
use crate::{preload::WindSwivel, session, terrain::CloudScroll};
use bevy::prelude::*;
use bevy::render::storage::ShaderBuffer;
use rayon::prelude::*;
use std::f32::consts::{FRAC_PI_4, PI};

const MAX_ANGLE: f32 = 0.10471976; // six degrees (458060)

struct Joint {
    spec: WindSwivel,
    phase: f32,
    yaw: Quat,
    axis: Vec2,
    angle: f32,
    velocity: f32,
}

impl Joint {
    /// 457F60 applies wind in the opposite direction to the projected
    /// cloud texture's UV scroll. In 458060 both force and spring contain
    /// mass, which cancels when converting the impulse to angular velocity.
    /// With wind alone the two local angles stay on this fixed axis.
    fn advance(&mut self, time: f32, dt: f32, speed: f32) -> Option<Quat> {
        let dt = dt.min(0.08);
        let drive = ((time - self.phase) * self.spec.speed).sin() + 1.0;
        let impulse = drive * 0.5 * self.spec.strength * speed;
        let spring = self.angle * (1.0 + self.angle.abs()) * self.spec.spring * 60.0 * dt;
        let damping = (1.0 - dt * self.spec.inertia * 60.0).max(0.0);
        self.velocity = (impulse - spring + self.velocity * damping).clamp(-PI, PI);
        let angle = (self.angle + self.velocity * dt).clamp(-MAX_ANGLE, MAX_ANGLE);
        if self.angle == angle {
            return None;
        }
        self.angle = angle;
        // 458710 / 871880: tilt the base's local axes. Convert the
        // result back to the already yawed, world-space batch vertices.
        let tilt = Quat::from_rotation_x(self.axis.y * angle) * Quat::from_rotation_z(self.axis.x * angle);
        Some(self.yaw * tilt * self.yaw.conjugate())
    }
}

#[derive(Resource, Default)]
pub(super) struct Wind {
    rng: aa_simulation::NativeRng,
    joints: Vec<Joint>,
    // Two vec4s per joint, matching the Swivel layout in wind.wesl.
    poses: Vec<Vec4>,
    buffer: Handle<ShaderBuffer>,
    motion: f32,
    last: Option<f64>,
    uploaded: Option<f64>,
}

impl Wind {
    pub(super) fn register(&mut self, spec: WindSwivel, placement: &Transform, motion: Vec2) -> Option<u32> {
        let direction = motion.try_normalize()?;
        self.motion = motion.length();
        let yaw = placement.rotation;
        let local = yaw.conjugate() * Vec3::new(direction.x, 0.0, -direction.y);
        let axis = Vec2::new(local.x, -local.z);
        // 44DC60 / 44DD50: one random time offset per swivel. As with
        // CloudScroll, this is an isolated view stream; the exact ordering
        // of unrelated UI and effect draws is unknown.
        let phase = self.rng.next_u32() as f32 / 4_294_967_296.0 * FRAC_PI_4;
        let index = self.joints.len() as u32;
        self.joints.push(Joint { spec, phase, yaw, axis, angle: 0.0, velocity: 0.0 });
        self.poses.extend([placement.translation.extend(1.0), Vec4::W]);
        Some(index)
    }

    pub(super) fn bind(
        mut self,
        chunks: &[(super::DoodadChunkBuilder, bool)],
        commands: &mut Commands,
        buffers: &mut Assets<ShaderBuffer>,
        materials: &mut Assets<crate::look::OriginalMaterial>,
    ) {
        if self.joints.is_empty() {
            return;
        }
        self.buffer = buffers.add(ShaderBuffer::from(self.poses.clone()));
        for (chunk, _) in chunks {
            if !chunk.swivels.is_empty()
                && let Some(mut m) = materials.get_mut(&chunk.material)
            {
                m.extension.swivels = self.buffer.clone();
            }
        }
        commands.insert_resource(self);
    }

    fn step(&mut self, now: f64, paused: bool, velocity: f32) -> bool {
        let Some(last) = self.last else {
            self.last = Some(now);
            return false;
        };
        if now < last {
            self.last = Some(now);
            return false;
        }
        if paused || now == last {
            self.last = Some(now);
            return false;
        }
        // Step at up to 120 Hz: every 60 Hz VSync frame (16.67 ms >> 8.33 ms)
        // advances identically with zero skipped frames or sway-phase drift,
        // while 400-600 FPS frames skip redundant 4,596-joint spring passes.
        if now - last < 1.0 / 120.0 {
            return false;
        }
        self.last = Some(now);
        let dt = (now - last) as f32;
        let speed = velocity * self.motion;
        let advance = |(joint, pose): (&mut Joint, &mut [Vec4])| {
            if let Some(rotation) = joint.advance(now as f32, dt, speed) {
                pose[1] = Vec4::from_array(rotation.to_array());
                true
            } else {
                false
            }
        };
        // Each swivel owns a spring and a distinct pair of GPU values.
        // Always advance every spring, even after the first changed pose.
        if self.joints.len() >= 4096 {
            self.joints.par_iter_mut()
                .zip(self.poses.par_chunks_exact_mut(2))
                .with_min_len(512)
                .map(advance)
                .reduce(|| false, |a, b| a | b)
        } else {
            self.joints.iter_mut().zip(self.poses.chunks_exact_mut(2))
                .fold(false, |changed, item| advance(item) | changed)
        }
    }
}

pub(super) fn update(
    battle: Option<Res<session::Battle>>,
    scroll: Option<Res<CloudScroll>>,
    wind: Option<ResMut<Wind>>,
    mut buffers: ResMut<Assets<ShaderBuffer>>,
) {
    let _profile = crate::frame_profile::span(crate::frame_profile::SCENERY);
    let (Some(battle), Some(scroll), Some(mut wind)) = (battle, scroll, wind) else { return };
    let now = (battle.world.tick as f64 + f64::from(session::tick_fraction(&battle))) * f64::from(aa_play::DT);
    if wind.step(now, battle.paused, scroll.speed()) {
        // Upload the GPU swivel storage buffer at ~75 Hz (every frame at 60 Hz
        // VSync, skipping redundant 147 KB uploads on 300-600 FPS frames) while
        // keeping per-frame spring integration exact.
        let due = wind.uploaded.is_none_or(|prev| now < prev || now - prev >= 1.0 / 75.0);
        if due && let Some(mut buffer) = buffers.get_mut(&wind.buffer) {
            wind.uploaded = Some(now);
            buffer.clear();
            buffer.extend_from_slice(&wind.poses);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PINE: WindSwivel = WindSwivel { inertia: 2.0, spring: 0.1, speed: 0.75, strength: 10.0 };

    #[test]
    fn wind_impulse_and_spring_follow_the_local_view_clock() {
        let mut j = Joint { spec: PINE, phase: 0.25, yaw: Quat::IDENTITY, axis: Vec2::X, angle: 0.0, velocity: 0.0 };
        // sin(0) gives half strength. At 1/60 s inertia 2 damps all
        // previous velocity. A second frame without wind restores the tilt.
        let r = j.advance(0.25, 1.0 / 60.0, 0.006).unwrap();
        assert!((j.angle - 0.0005).abs() < 1e-8);
        assert!((r * Vec3::Y).x < 0.0);
        j.advance(0.5, 1.0 / 60.0, 0.0);
        assert!((j.velocity + 0.000050025).abs() < 1e-8);
        j.advance(0.25, 1.0, 5.0);
        assert_eq!((j.angle, j.velocity), (MAX_ANGLE, PI));
    }

    #[test]
    fn large_forest_matches_sequential_springs_and_pose_bytes() {
        let make = || {
            let mut wind = Wind::default();
            for i in 0..4123 {
                let tf = Transform::from_xyz(i as f32, 0.5, 0.0).with_rotation(Quat::from_rotation_y(i as f32 * 0.03));
                wind.register(PINE, &tf, Vec2::new(0.4, -0.8) / 128.0);
            }
            wind
        };
        let (mut parallel, mut sequential) = (make(), make());
        let mut prev = 0.;
        assert!(!parallel.step(prev, false, 0.6));
        for now in [0.016, 0.04, 0.16, 0.176] {
            let mut changed = false;
            for (joint, pose) in sequential.joints.iter_mut().zip(sequential.poses.chunks_exact_mut(2)) {
                if let Some(q) = joint.advance(now as f32, (now - prev) as f32, 0.6 * sequential.motion) {
                    pose[1] = Vec4::from_array(q.to_array());
                    changed = true;
                }
            }
            assert_eq!(parallel.step(now, false, 0.6), changed);
            for (a, b) in parallel.poses.iter().zip(&sequential.poses) {
                assert_eq!(a.to_array().map(f32::to_bits), b.to_array().map(f32::to_bits));
            }
            prev = now;
        }
    }

    #[test]
    fn wind_preserves_each_pivot_and_world_direction_across_yaws_and_pauses() {
        let mut wind = Wind::default();
        let p = Transform::from_xyz(17.0, 3.0, -8.0);
        assert_eq!(wind.register(PINE, &p, Vec2::ZERO), None);
        for angle in [0.0, 1.2, -2.1] {
            wind.register(PINE, &p.with_rotation(Quat::from_rotation_y(angle)), Vec2::X / 128.0);
        }
        assert!(!wind.step(0.0, false, 0.6));
        assert!(wind.step(0.016, false, 0.6));
        let snapshot = wind.poses.clone();
        assert!(!wind.step(0.016, false, 0.6));
        assert!(!wind.step(2.0, true, 0.6));
        assert_eq!(snapshot, wind.poses);
        for pose in wind.poses.chunks_exact(2) {
            let pivot = pose[0].truncate();
            let q = Quat::from_array(pose[1].to_array());
            let rotated = |v| pivot + q * (v - pivot);
            assert_eq!(rotated(p.translation), p.translation);
            let tip = rotated(p.translation + Vec3::Y * 5.0);
            assert!(tip.x < pivot.x && (tip.z - pivot.z).abs() < 1e-5);
        }
    }
}
