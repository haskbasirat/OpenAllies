//! Still pictures of the generals for the menus: each asked for once, taken
//! offscreen from the player's own game by the same models, cameras and light
//! as the battle's portrait, and kept.
use super::{NifCamera, Portraits, fit};
use crate::look::OriginalMaterial;
use bevy::camera::RenderTarget;
use bevy::camera::visibility::RenderLayers;
use bevy::prelude::*;
use bevy::render::render_resource::TextureFormat;
use std::collections::{HashMap, VecDeque};

/// Only the gallery's camera draws this layer.
const LAYER: usize = 6;
/// The pictures are square, a little over twice their usual size on screen.
const SIDE: u32 = 448;

#[derive(Resource, Default)]
pub struct Gallery {
    pictures: HashMap<String, Handle<Image>>,
    waiting: VecDeque<String>,
    loader: Portraits,
    sitting: Option<Sitting>,
}

struct Sitting {
    entities: Vec<Entity>,
    frames: u8,
    until: f64,
}

/// The portrait model of a general, by nation and faction id ("RUS", "chuikov").
pub fn general_model(nation: &str, faction: &str) -> Option<String> {
    let mut letters = faction.chars();
    let name: String = letters.next()?.to_uppercase().chain(letters.flat_map(char::to_lowercase)).collect();
    Some(format!("Generals/{0}/{name}/{name}Portrait.nif", nation.to_ascii_uppercase()))
}

impl Gallery {
    /// The picture of a portrait model. It is empty until it has been taken;
    /// whatever shows it needs no second look.
    pub fn picture(&mut self, images: &mut Assets<Image>, model: &str) -> Handle<Image> {
        if let Some(h) = self.pictures.get(model) {
            return h.clone();
        }
        let h = images.add(Image::new_target_texture(SIDE, SIDE, TextureFormat::Rgba8UnormSrgb, None));
        self.pictures.insert(model.to_owned(), h.clone());
        self.waiting.push_back(model.to_owned());
        h
    }
}

#[allow(clippy::too_many_arguments)]
pub fn update(
    mut commands: Commands,
    gallery: Option<ResMut<Gallery>>,
    front: Option<Res<crate::ui::front::Front>>,
    time: Res<Time<Real>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<OriginalMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    let (Some(mut g), Some(front)) = (gallery, front) else { return };
    if g.waiting.is_empty() && g.sitting.is_none() {
        return;
    }
    let g = &mut *g;
    if let Some(s) = &mut g.sitting {
        s.frames = s.frames.saturating_sub(1);
        if s.frames == 0 && time.elapsed_secs_f64() >= s.until {
            for e in s.entities.drain(..) {
                commands.entity(e).despawn();
            }
            g.sitting = None;
            // The meshes and textures are not needed again.
            g.loader.models.clear();
        }
        return;
    }
    if g.loader.loading.is_some() {
        g.loader.poll(&mut meshes, &mut materials, &mut images);
    }
    let Some(path) = g.waiting.front().cloned() else { return };
    let key = (path.clone(), crate::scene::NEUTRAL_TEAM);
    let Some(model) = g.loader.models.get(&key).cloned() else {
        g.loader.request(&path, key.1, &front, None);
        return;
    };
    g.waiting.pop_front();
    let (Some(m), Some(image)) = (model, g.pictures.get(&path)) else { return };
    let NifCamera { eye, dir, up, aspect, fov, near, far } = m.camera.unwrap_or_else(|| fit::camera(m.min, m.max, UVec2::splat(SIDE)));
    let to_light = crate::look::sun_to_light();
    let layer = RenderLayers::layer(LAYER);
    let root = commands.spawn((Transform::IDENTITY, Visibility::Visible, layer.clone())).id();
    for (mesh, mat) in &m.parts {
        if let Some(mut mm) = materials.get_mut(mat) {
            mm.extension.params.sun = to_light.extend(1.0);
        }
        commands.spawn((
            Mesh3d(mesh.clone()),
            MeshMaterial3d(mat.clone()),
            layer.clone(),
            bevy::light::NotShadowCaster,
            bevy::light::NotShadowReceiver,
            ChildOf(root),
        ));
    }
    let lens = PerspectiveProjection { fov, aspect_ratio: aspect, near, far, ..default() };
    let projection = if m.camera.is_some() { Projection::custom(crate::camera::NativeProjection::fixed(lens)) } else { Projection::Perspective(lens) };
    let up = if up.length_squared() > 0.5 { up } else { Vec3::Y };
    let camera = commands
        .spawn((
            Camera3d::default(),
            Camera { order: -11, clear_color: ClearColorConfig::Custom(Color::BLACK), ..default() },
            RenderTarget::Image(image.clone().into()),
            projection,
            Transform::from_translation(eye).looking_at(eye + dir, up),
            bevy::core_pipeline::tonemapping::Tonemapping::None,
            bevy::core_pipeline::tonemapping::DebandDither::Disabled,
            bevy::light::cluster::ClusterConfig::None,
            Msaa::Sample4,
            layer,
        ))
        .id();
    // The first picture also waits for its pipelines.
    let first = g.pictures.len() - g.waiting.len() <= 1;
    g.sitting = Some(Sitting { entities: vec![root, camera], frames: 8, until: time.elapsed_secs_f64() + if first { 0.7 } else { 0.25 } });
}

#[test]
fn a_general_is_found_by_nation_and_name() {
    assert_eq!(general_model("rus", "chuikov").as_deref(), Some("Generals/RUS/Chuikov/ChuikovPortrait.nif"));
    assert_eq!(general_model("GER", "MANSTEIN").as_deref(), Some("Generals/GER/Manstein/MansteinPortrait.nif"));
    assert_eq!(general_model("ger", ""), None);
}
