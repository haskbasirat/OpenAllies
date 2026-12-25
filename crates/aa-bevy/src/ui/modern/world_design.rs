//! World-space visual design coordinator.
//!
//! Extra Modern World Visual Design overlays (mini `INF` pill badges, cyan 3D
//! ground selection rings, and glowing 3D tactical order lines) are permanently
//! disabled so the authentic original Axis & Allies battlefield visuals
//! (`Banner.nif` regiment banners, per-soldier `LegacyIndicator` ground health
//! bars under every person in selected units, `FocusedCircle`/`FocusedSquare`
//! hover outlines, and green `ZoneBorder.tga` supply borders) ALWAYS render
//! cleanly over Modern 3D Graphics.

use bevy::prelude::*;

#[allow(dead_code)]
#[derive(Component)]
pub struct ModernWorldBadgeRoot;

#[derive(Resource, Default)]
pub struct ModernWorldDesign {
    badge_container: Option<Entity>,
    badges: Vec<Entity>,
    rings: Vec<Entity>,
    order_lines: Vec<Entity>,
    last_active: bool,
}

/// Keeps any legacy Modern World Design entities hidden and NEVER hides
/// `crate::ui::selection::Indicator` (`LegacyIndicator`) or spawns extra
/// overhead pill badges, cyan selection rings, or glowing order lines.
pub fn sync_modern_world_design(
    mut design: ResMut<ModernWorldDesign>,
    mut node_q: Query<(&mut Node, &mut Visibility)>,
    mut mesh_q: Query<&mut Visibility, Without<Node>>,
) {
    if !design.last_active
        && design.badges.is_empty()
        && design.rings.is_empty()
        && design.order_lines.is_empty()
    {
        return;
    }

    for &e in &design.badges {
        if let Ok((mut n, mut v)) = node_q.get_mut(e) {
            n.display = Display::None;
            *v = Visibility::Hidden;
        }
    }
    if let Some(container) = design.badge_container
        && let Ok((mut n, mut v)) = node_q.get_mut(container)
    {
        n.display = Display::None;
        *v = Visibility::Hidden;
    }
    for &e in design.rings.iter().chain(&design.order_lines) {
        if let Ok(mut v) = mesh_q.get_mut(e) {
            *v = Visibility::Hidden;
        }
    }
    design.last_active = false;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::selection::Indicator as LegacyIndicator;

    #[test]
    fn world_design_never_hides_legacy_indicators_or_spawns_modern_overlays() {
        let mut app = App::new();
        app.init_resource::<ModernWorldDesign>();
        app.add_systems(Update, sync_modern_world_design);

        let health_bar = app
            .world_mut()
            .spawn((LegacyIndicator, Visibility::Visible))
            .id();

        app.update();

        // Authentic per-soldier ground health bar remains strictly visible.
        assert_eq!(
            *app.world().get::<Visibility>(health_bar).unwrap(),
            Visibility::Visible
        );
        // Zero extra badges, rings, or order lines were spawned.
        let design = app.world().resource::<ModernWorldDesign>();
        assert!(design.badge_container.is_none());
        assert!(design.badges.is_empty());
        assert!(design.rings.is_empty());
        assert!(design.order_lines.is_empty());
        assert!(!design.last_active);
    }
}
