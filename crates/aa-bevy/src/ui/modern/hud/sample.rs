//! The battle's panels at the size the player is choosing, shown over the
//! options while the size is moved. Only their places and looks: nothing in
//! them can be pressed.
use super::super::kit::Kit;
use super::super::look;
use super::MINIMAP_DIAMOND_ROTATION_DEG;
use super::field::{EDGE, MAP, MID_H, MID_W, OVER, RIGHT_W, STRIP, map_side};
use bevy::prelude::*;

/// `k` is the battle's kit ([`Kit::new`]), not the page's.
pub(in crate::ui::modern) fn spawn(commands: &mut Commands, k: &Kit, z: i32) -> Entity {
    let s = k.s;
    let wide = k.window.x / s.0;
    let (left, right) = (EDGE + MAP + 10.0, EDGE + RIGHT_W + 10.0);
    let mid = MID_W.min(wide - left - right);
    let at = ((wide - mid) * 0.5).clamp(left, wide - right - mid);
    let place = |x: f32, bottom: f32, w: f32, h: f32| Node { position_type: PositionType::Absolute, left: s.px(x), bottom: s.px(bottom), width: s.px(w), height: s.px(h), align_items: AlignItems::Center, ..default() };
    let root = commands
        .spawn((
            Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() },
            GlobalZIndex(z),
        ))
        .id();
    commands.entity(root).with_children(|p| {
        p.spawn((
            Node { position_type: PositionType::Absolute, left: Val::ZERO, right: Val::ZERO, bottom: Val::ZERO, height: s.px(MAP + 130.0), ..default() },
            BackgroundGradient::from(LinearGradient::to_bottom(vec![
                ColorStop::percent(look::shade(0.0), 0.0),
                ColorStop::percent(look::shade(0.97), 32.0),
                ColorStop::percent(look::shade(0.97), 100.0),
            ])),
        ));
        p.spawn(Node { justify_content: JustifyContent::Center, ..place(at, OVER + 4.0, mid, 34.0) }).with_children(|r| {
            k.say(r, "This is its size in a battle", k.disp(24.0), look::LINEN);
        });

        // bottom left: the map and its corners
        p.spawn(place(EDGE, EDGE, MAP, MAP)).with_children(|m| {
            let side = map_side(s);
            let off = Val::Px((s.f(MAP) - side) * 0.5);
            m.spawn((
                Node { position_type: PositionType::Absolute, left: off, top: off, width: Val::Px(side), height: Val::Px(side), ..default() },
                BackgroundColor(Color::srgb_u8(0x33, 0x3D, 0x25)),
                UiTransform::from_rotation(Rot2::degrees(MINIMAP_DIAMOND_ROTATION_DEG)),
                Outline { width: s.px(2.0), offset: Val::ZERO, color: Color::srgb_u8(0x4A, 0x40, 0x32) },
            ));
            let far = MAP - 44.0;
            for (x, up, icon) in [(0.0, far, "f_supply"), (far, far, "f_chat"), (0.0, 0.0, "f_wrench"), (far, 0.0, "f_pause")] {
                m.spawn((look::plate(s), Node { justify_content: JustifyContent::Center, ..place(x, up, 44.0, 44.0) })).with_children(|b| k.icon(b, icon, 25.0, look::LINEN));
            }
        });

        // bottom middle: what you have, over what is selected
        p.spawn((look::plate(s), place(at, STRIP, mid, 42.0))).with_children(|r| {
            for (i, (icon, w, words)) in [("c_money", 206.0, "502"), ("c_ammo", 140.0, "+20"), ("c_oil", 140.0, "+10"), ("c_house", 150.0, "4/100"), ("c_helmet", 132.0, "3/12")].into_iter().enumerate() {
                r.spawn(Node { width: s.px(w * mid / MID_W), padding: UiRect::left(s.px(if i > 0 { 10.0 } else { 18.0 })), ..k.row(10.0) }).with_children(|c| {
                    k.icon(c, icon, 28.0, Color::WHITE);
                    k.say(c, words, k.disp(if i > 2 { 21.0 } else { 24.0 }), look::LINEN);
                });
            }
            r.spawn(k.row(9.0)).with_children(|c| {
                k.icon(c, "f_clock", 24.0, look::WEB);
                k.say(c, "05:12", k.disp(21.0), look::LINEN);
            });
        });
        p.spawn((look::plate(s), place(at, EDGE, mid, MID_H)));

        // bottom right: the four panels, over the orders
        let x = wide - EDGE - RIGHT_W;
        p.spawn((look::plate(s), place(x, STRIP, RIGHT_W, 42.0))).with_children(|r| {
            for icon in ["f_objectives", "f_gear", "f_book", "f_politics"] {
                r.spawn(Node { width: s.px(RIGHT_W / 4.0), justify_content: JustifyContent::Center, ..k.row(0.0) }).with_children(|b| k.icon(b, icon, 27.0, look::LINEN));
            }
        });
        p.spawn((look::plate(s), place(x, EDGE, RIGHT_W, MID_H))).with_children(|g| {
            for i in 0..12 {
                g.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: s.px(5.0 + (i % 4) as f32 * 81.0),
                        top: s.px(4.0 + (i / 4) as f32 * 54.0),
                        width: s.px(79.0),
                        height: s.px(52.0),
                        border_radius: BorderRadius::all(s.px(2.0)),
                        ..default()
                    },
                    BackgroundColor(look::CELL),
                ));
            }
        });
    });
    root
}
