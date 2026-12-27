//! The cities' names over a battle of the Modern look: light words with a dark
//! edge, where the original's float (`ui/names.rs`), under everything of the HUD.
//! The options' "Names" and the fog of war hide them as they do the original's.

use super::{MODERN_WORLD_LAYER, look};
use crate::session::Battle;
use crate::ui::front::{Front, Page};
use crate::ui::render::UiDraw;
use aa_play::ActorId;
use bevy::camera::visibility::RenderLayers;
use bevy::prelude::*;
use std::collections::HashMap;

/// A name's letters at 1920x1080, and how thick their edge is.
const SIZE: f32 = 29.0;
const EDGE: f32 = 1.7;
/// The highest a name goes while its city can be seen: clear of the upper bar.
const TOP: f32 = 80.0;

#[derive(Resource, Default)]
pub struct CityNames {
    signs: HashMap<ActorId, (String, Entity)>,
    scale: f32,
    pub shown: bool,
}

#[derive(Component)]
struct CityName;

pub fn plugin(app: &mut App) {
    app.init_resource::<CityNames>().add_systems(Update, sync.after(crate::ui::names::place));
}

#[allow(clippy::too_many_arguments)]
fn sync(
    mut commands: Commands,
    mut names: ResMut<CityNames>,
    front: Res<Front>,
    draw: Res<UiDraw>,
    battle: Option<Res<Battle>>,
    fonts: Option<Res<super::theme::ModernFonts>>,
    ui_scale: Res<UiScale>,
    cameras: Query<(&Camera, &GlobalTransform), With<crate::camera::NativeCamera>>,
    mut signs: Query<(&mut Transform, &mut Visibility), With<CityName>>,
) {
    let on = draw.hide_legacy_batches && front.page == Page::Game && front.ui.uvars.get_bool("ViewShowVFXObjectName");
    let list = front.hud.as_ref().filter(|_| on).map(|h| &h.names);
    let (Some(list), Some(b), Some(fonts), Ok((camera, cam))) = (list, battle, fonts, cameras.single()) else {
        names.shown = false;
        for (_, e) in std::mem::take(&mut names.signs).into_values() {
            commands.entity(e).despawn();
        }
        return;
    };
    let Some(view) = camera.logical_viewport_size() else { return };
    let ui = ui_scale.0.max(0.1);
    let vp = view / ui;
    let scale = look::Scale::of(vp).within(vp).0 * ui;
    if (names.scale - scale).abs() > 1e-3 {
        names.scale = scale;
        for (_, e) in std::mem::take(&mut names.signs).into_values() {
            commands.entity(e).despawn();
        }
    }
    let mut seen: Vec<ActorId> = Vec::new();
    for (id, name, at, foot) in list.cities(&b) {
        let (Ok(mut p), Ok(foot)) = (camera.world_to_viewport(cam, at), camera.world_to_viewport(cam, foot)) else { continue };
        p.y = height(p.y, foot.y, scale);
        if p.x < -300.0 || p.y < -60.0 || p.x > view.x + 300.0 || p.y > view.y + 60.0 {
            continue;
        }
        seen.push(id);
        let at = Vec3::new((p.x - view.x * 0.5).round(), (view.y * 0.5 - p.y).round(), -1.0);
        if let Some((words, e)) = names.signs.get(&id) {
            if words == name {
                if let Ok((mut t, mut v)) = signs.get_mut(*e) {
                    if t.translation != at {
                        t.translation = at;
                    }
                    v.set_if_neq(Visibility::Visible);
                }
                continue;
            }
            commands.entity(*e).despawn();
        }
        let e = sign(&mut commands, &fonts, scale, name, at);
        names.signs.insert(id, (name.to_owned(), e));
    }
    for (id, (_, e)) in &names.signs {
        if !seen.contains(id) && let Ok((_, mut v)) = signs.get_mut(*e) {
            v.set_if_neq(Visibility::Hidden);
        }
    }
    names.shown = !seen.is_empty();
}

/// Over the roof, but on the screen as long as the city's middle is.
fn height(name: f32, foot: f32, scale: f32) -> f32 {
    name.max((TOP * scale).min(foot - 24.0 * scale))
}

fn sign(commands: &mut Commands, fonts: &super::theme::ModernFonts, scale: f32, name: &str, at: Vec3) -> Entity {
    let font = look::disp(fonts, look::Scale(scale), SIZE);
    let layer = RenderLayers::layer(MODERN_WORLD_LAYER);
    commands
        .spawn((CityName, Transform::from_translation(at), Visibility::Visible, layer.clone()))
        .with_children(|s| {
            let mut words = |x: f32, y: f32, z: f32, color: Color| {
                s.spawn((Text2d::new(name), font.clone(), TextColor(color), TextLayout::new(Justify::Center, bevy::text::LineBreak::NoWrap), Transform::from_xyz(x, y, z), layer.clone()));
            };
            let r = (EDGE * scale).max(1.0);
            let dark = Color::srgb_u8(0x17, 0x12, 0x0C);
            words(0.0, -2.0 * r, 0.0, dark.with_alpha(0.55));
            for i in 0..8 {
                let d = Vec2::from_angle(i as f32 * std::f32::consts::FRAC_PI_4) * r;
                words(d.x, d.y, 0.1, dark);
            }
            words(0.0, 0.0, 0.2, super::kit::BRIGHT);
        })
        .id()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_stays_on_the_screen_with_its_city() {
        assert_eq!(height(300.0, 500.0, 1.0), 300.0);
        assert_eq!(height(-90.0, 180.0, 1.0), 80.0);
        assert_eq!(height(-400.0, -100.0, 1.0), -124.0);
        assert_eq!(height(-90.0, 180.0, 1.5), 120.0);
    }
}
