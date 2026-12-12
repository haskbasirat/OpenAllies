//! A portrait's normal-aspect ObjectAnimations. The existing portrait
//! worker reads the selected model's TGI and bakes its KF skin tracks once.
//! Only the displayed portrait needs a changing mesh or camera.
use super::super::datafile::{self, Node};
use super::PortraitModel;
use crate::effects::{anim, extract};
use aa_ui::fs::DataRoot;
use bevy::mesh::VertexAttributeValues;
use bevy::prelude::*;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Idle,
    Fidget,
    Selected,
}

struct Sequence {
    kind: Kind,
    ids: String,
    path: String,
    seconds: f32,
}

struct Definition {
    sequences: Vec<Sequence>,
    loops: [u32; 2],
}

/// The supplied Generals and Units keep their portrait Thing in the
/// containing general or officer's file. Check the ID before binding any
/// clips, since the same file can declare other things or factions.
fn definition(data: &DataRoot, path: &str, id: &str) -> Option<Definition> {
    let (folder, _) = path.rsplit_once('/')?.0.rsplit_once('/')?;
    let file = format!("{folder}/{}.tgi", id.strip_suffix("_portrait")?);
    let things = datafile::load(data, &file);
    let thing = things.iter().find(|n| n.name.eq_ignore_ascii_case("Thing")
        && n.get("ids").is_some_and(|v| v.eq_ignore_ascii_case(id)))?;
    let view = thing.child("View")?;
    let prefix = view.get("resource_prefix")?;
    let templates = datafile::load(data, "Templates/template_animation.tgi");
    let template = |id: &str| templates.iter().find(|n| n.args.first().is_some_and(|name| name.eq_ignore_ascii_case(id)));
    let defaults = template("ObjectAnimation")?;
    let mut sequences = Vec::new();
    let mut add = |view: &Node| {
        let Some(aspect) = view.child("AspectNormal") else { return };
        for row in aspect.children_named("Animation") {
            let Some(ids) = row.get("ids") else { continue };
            let Some(base) = row.template().and_then(template) else { continue };
            let kind = match row.get("type").or_else(|| base.get("type")).unwrap_or("").to_ascii_uppercase().as_str() {
                "IDLE" => Kind::Idle,
                "FIDGET" => Kind::Fidget,
                "SELECTED" => Kind::Selected,
                _ => continue,
            };
            let seconds = row.float("length").or_else(|| base.float("length")).or_else(|| defaults.float("length")).unwrap_or(0.0);
            if !seconds.is_finite() || seconds <= 0.0 { continue; }
            let Some(pattern) = row.get("kf").or_else(|| base.get("kf")).or_else(|| defaults.get("kf")) else { continue };
            let rel = pattern.replacen("%s", prefix, 1).replacen("%s", ids, 1).replace('\\', "/");
            let path = if rel.starts_with('/') { rel } else { format!("{folder}/{rel}") };
            sequences.push(Sequence { kind, ids: ids.to_ascii_lowercase(), path, seconds });
        }
    };
    if thing.template().is_some_and(|s| s.eq_ignore_ascii_case("AAGeneralPortrait")) {
        let generals = datafile::load(data, "Templates/template_faction_aa.tgi");
        let base = generals.iter().find(|n| n.args.first().is_some_and(|s| s.eq_ignore_ascii_case("AAGeneralPortrait")))?;
        add(base.child("View")?);
    }
    add(view);
    let objects = datafile::load(data, "Templates/template_object.tgi");
    let base = objects.iter().find(|n| n.args.first().is_some_and(|s| s.eq_ignore_ascii_case("Object"))).and_then(|n| n.child("View"));
    let loops = ["idle_loops_min", "idle_loops_max"].map(|key| {
        view.int(key).or_else(|| base.and_then(|v| v.int(key))).unwrap_or(1).max(1) as u32
    });
    Some(Definition { sequences, loops })
}

struct Clip {
    sequence: Sequence,
    baked: anim::Baked,
}

pub(super) struct Motion {
    clips: Vec<Clip>,
    idle: usize,
    fidgets: Vec<usize>,
    loops: [u32; 2],
}

impl Motion {
    pub(super) fn load(
        data: &DataRoot,
        path: &str,
        id: &str,
        model: &aa_formats::nif::NifFile,
        converted: &[(String, usize)],
    ) -> Option<Self> {
        let spec = definition(data, path, id)?;
        let nodes = extract::scene(model).nodes;
        let bind = |name: &str| nodes.iter().find(|n| n.name.eq_ignore_ascii_case(name))
            .map_or(Mat3::IDENTITY, |n| Mat3::from_quat(Quat::from_array(n.q).normalize()));
        let mut moving = vec![false; converted.len()];
        let mut clips = Vec::new();
        for sequence in spec.sequences {
            let Some(file) = data.read(&sequence.path).ok().and_then(|b| aa_formats::nif::load(&b).ok()) else { continue };
            let (tracks, duration) = extract::kf_tracks(&file, &bind, Some(1.0));
            if tracks.is_empty() || !duration.is_finite() || duration > 30.0 { continue; }
            let Some(baked) = anim::bake_clip(model, &tracks, duration, sequence.kind == Kind::Idle, converted) else { continue };
            for part in &baked.parts {
                if let Some(frames) = &part.frames {
                    moving[part.mesh] |= frames.windows(2).any(|pair| pair[0] != pair[1]);
                }
            }
            clips.push(Clip { sequence, baked });
        }
        if !moving.iter().any(|&v| v) { return None; }
        // Static background geometry need not be stored once per pose.
        for clip in &mut clips {
            clip.baked.parts.retain(|part| moving[part.mesh]);
        }
        let idle = clips.iter().position(|c| c.sequence.kind == Kind::Idle)?;
        let fidgets = (0..clips.len()).filter(|&i| clips[i].sequence.kind == Kind::Fidget).collect();
        Some(Self { clips, idle, fidgets, loops: spec.loops })
    }
}

/// Presentation clock only. The selected cue follows voice playback even
/// when the player accelerates the simulation. Never draw from world RNG.
pub(super) struct Player {
    model: Arc<PortraitModel>,
    clip: usize,
    started: f64,
    repeats: u32,
    seed: u32,
    last: Option<(usize, usize)>,
}

fn random(seed: &mut u32) -> u32 {
    *seed = seed.wrapping_mul(0x41c6_4e6d).wrapping_add(0x3039);
    *seed >> 16
}

fn idle_repeats(seed: &mut u32, [min, max]: [u32; 2]) -> u32 {
    min + random(seed) % max.saturating_sub(min).max(1)
}

impl Player {
    pub(super) fn start(model: Arc<PortraitModel>, selected: Option<&str>, now: f64, mut seed: u32) -> Option<Self> {
        let m = model.motion.as_ref()?;
        let clip = selected.and_then(|id| m.clips.iter().position(|c|
            c.sequence.kind == Kind::Selected && c.sequence.ids.eq_ignore_ascii_case(id))).unwrap_or(m.idle);
        let repeats = if clip == m.idle { idle_repeats(&mut seed, m.loops) } else { 1 };
        Some(Self { model, clip, repeats, started: now, seed, last: None })
    }

    /// True only when another 20 Hz sample needs rendering.
    pub(super) fn sample(&mut self, now: f64, meshes: &mut Assets<Mesh>) -> bool {
        let Some(m) = self.model.motion.as_ref() else { return false };
        let elapsed = now - self.started;
        let length = f64::from(m.clips[self.clip].sequence.seconds) * f64::from(self.repeats);
        if elapsed >= length {
            if self.clip == m.idle && !m.fidgets.is_empty() {
                self.clip = m.fidgets[random(&mut self.seed) as usize % m.fidgets.len()];
                self.repeats = 1;
            } else {
                self.clip = m.idle;
                self.repeats = idle_repeats(&mut self.seed, m.loops);
            }
            self.started += length;
            if now - self.started >= f64::from(m.clips[self.clip].sequence.seconds) {
                self.started = now;
            }
        }
        let clip = &m.clips[self.clip];
        let age = (now - self.started).max(0.0) as f32;
        let phase = age.rem_euclid(clip.sequence.seconds) / clip.sequence.seconds;
        let index = anim::frame_at(clip.baked.frames, false, phase * clip.baked.duration);
        if self.last == Some((self.clip, index)) { return false; }
        self.last = Some((self.clip, index));
        for part in &clip.baked.parts {
            let Some((positions, normals)) = part.frames.as_ref().and_then(|frames| frames.get(index)) else { continue };
            let Some(mut mesh) = meshes.get_mut(&self.model.parts[part.mesh].0) else { continue };
            for (attr, values) in [(Mesh::ATTRIBUTE_POSITION, positions), (Mesh::ATTRIBUTE_NORMAL, normals)] {
                if let Some(VertexAttributeValues::Float32x3(dst)) = mesh.attribute_mut(attr) {
                    dst.copy_from_slice(values);
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_repeats_excludes_the_upper_bound() {
        // The shared View helper at 0x49B4D0 adds min to the remainder
        // after dividing by max - min. The shipped range gives 1 or 2.
        let mut seed = 7;
        let mut seen = [false; 2];
        for _ in 0..128 {
            let count = idle_repeats(&mut seed, [1, 3]);
            assert!((1..3).contains(&count));
            seen[(count - 1) as usize] = true;
        }
        assert_eq!(seen, [true, true]);
        assert_eq!(idle_repeats(&mut seed, [2, 2]), 2);
    }

    #[test]
    #[ignore = "requires the supplied UI definitions"]
    fn warmup_matches_first_visible_portrait_size() {
        use aa_ui::draw::DrawKind;
        use aa_ui::hud::{Hud, PlaceholderScene, PlaceholderWorld};
        use aa_ui::layout::{Rect, Screen};

        let size = |r: Rect| ((r.r - r.l).round() as u32, (r.b - r.t).round() as u32);
        for (width, height) in [(1600, 900), (1280, 720), (2560, 1440)] {
            let mut ui = aa_ui::ui::Ui::new(DataRoot::workspace_default(), Screen { width, height });
            let mut world = PlaceholderWorld { scene: PlaceholderScene::Ingame };
            let mut hud = Hud::show(&mut ui, &world);
            let path = "Root/Game/ControlPanel/ObjectDisplay/CompanyDisplay/PortraitButton/Portrait";
            assert!(ui.widget(path).is_none());
            let warm = size(super::super::warm_rect(&ui).unwrap());
            world.scene = PlaceholderScene::Corps;
            ui.update(1000);
            hud.update(&mut ui, &world);
            let shown = ui.draw_list().commands.into_iter().find_map(|c| {
                if let DrawKind::External { rect, .. } = c.kind
                    && c.widget.ends_with("PortraitButton/Portrait")
                {
                    Some(size(rect))
                } else {
                    None
                }
            });
            assert_eq!(shown, Some(warm), "{width}x{height}");
        }
    }

    #[test]
    #[ignore = "requires the supplied portrait NIFs, keyframes and converted meshes"]
    fn talk_moves_the_face_and_plays_on_selection_only_for_generals() {
        let data = DataRoot::workspace_default();
        let converted = DataRoot::new(DataRoot::reconstruction_dir().join("assets/converted/models"));
        for (path, id, kind) in [
            ("Generals/GER/Manstein/MansteinPortrait.nif", "manstein_portrait", Kind::Selected),
            ("Units/GER/GERInfantryCo/GERInfantryCOPortrait.nif", "ger_infantry_co_portrait", Kind::Fidget),
        ] {
            let model = aa_formats::nif::load(&data.read(path).unwrap()).unwrap();
            let json = format!("{}.json", path.trim_end_matches(".nif"));
            let payload: serde_json::Value = serde_json::from_slice(&converted.read(&json).unwrap()).unwrap();
            let parts: Vec<_> = payload["meshes"].as_array().unwrap().iter().map(|m| {
                (m["name"].as_str().unwrap().to_owned(), m["positions"].as_array().unwrap().len() / 3)
            }).collect();
            let motion = Motion::load(&data, path, id, &model, &parts).unwrap();
            assert_eq!(motion.loops, [1, 3]);
            assert_eq!(motion.clips.len(), 4);
            let talk = motion.clips.iter().position(|c| c.sequence.ids == "talk1").unwrap();
            let clip = &motion.clips[talk];
            assert_eq!(clip.sequence.kind, kind);
            assert_eq!(clip.sequence.seconds, 3.0);
            assert!(clip.baked.parts.iter().filter_map(|p| p.frames.as_ref()).any(|frames| {
                frames.windows(2).any(|pair| pair[0].0 != pair[1].0)
            }));
            let expected = if kind == Kind::Selected { talk } else { motion.idle };
            let portrait = Arc::new(PortraitModel {
                parts: Vec::new(),
                camera: None,
                motion: Some(motion),
                min: Vec3::ZERO,
                max: Vec3::ZERO,
            });
            let player = Player::start(portrait, Some("talk1"), 0.0, 7).unwrap();
            assert_eq!(player.clip, expected);
        }
    }
}
