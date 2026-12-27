#![allow(dead_code)]

//! AAA Tactile Remaster visual design system for OpenAllies Modern UI.
//!
//! Defines the weathered gunmetal / charcoal palette, brushed brass & olive
//! metallic accents, faction accent stripes, embedded military typography,
//! beveled steel panel styles, and procedural high-DPI UI chrome textures
//! (circular compass minimap bezel, tactical stars, resource badges).

use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

// ---------------------------------------------------------------------------
// Weathered Gunmetal & Antique Brushed-Brass Palette (AAA Tactile Remaster)
// ---------------------------------------------------------------------------

pub const BG_VOID: Color = Color::srgba(0.048, 0.052, 0.058, 0.98);
pub const BG_DEEP: Color = Color::srgba(0.082, 0.088, 0.096, 0.96);
pub const BG_PANEL: Color = Color::srgba(0.118, 0.125, 0.134, 0.95);
#[allow(dead_code)]
pub const BG_PANEL_SOLID: Color = Color::srgb(0.112, 0.118, 0.126);
pub const BG_PANEL_ELEVATED: Color = Color::srgba(0.160, 0.166, 0.175, 0.97);
pub const BG_SLOT: Color = Color::srgba(0.068, 0.072, 0.078, 0.95);
pub const BG_SLOT_HOVER: Color = Color::srgba(0.185, 0.180, 0.155, 0.97);
pub const BG_SLOT_PRESSED: Color = Color::srgba(0.245, 0.205, 0.118, 0.98);
pub const BG_ROW: Color = Color::srgba(0.125, 0.130, 0.138, 0.96);
pub const BG_ROW_ALT: Color = Color::srgba(0.098, 0.104, 0.112, 0.96);
#[allow(dead_code)]
pub const BG_ROW_HOVER: Color = Color::srgba(0.172, 0.174, 0.168, 0.98);
pub const BG_BACKDROP_SCRIM: Color = Color::srgba(0.032, 0.035, 0.040, 0.86);
pub const BG_CARD_TRANSLUCENT: Color = Color::srgba(0.082, 0.088, 0.096, 0.86);

pub const BORDER_STEEL: Color = Color::srgb(0.275, 0.282, 0.292);
pub const BORDER_STEEL_BRIGHT: Color = Color::srgb(0.425, 0.422, 0.405);
pub const BORDER_DARK: Color = Color::srgb(0.042, 0.045, 0.050);

pub const GOLD_BRASS: Color = Color::srgb(0.795, 0.655, 0.340);
pub const GOLD_BRIGHT: Color = Color::srgb(0.935, 0.805, 0.460);
pub const GOLD_DIM: Color = Color::srgb(0.490, 0.405, 0.205);
pub const GOLD_FILL_SUBTLE: Color = Color::srgba(0.795, 0.655, 0.340, 0.16);

pub const TEXT_PRIMARY: Color = Color::srgb(0.945, 0.935, 0.905);
pub const TEXT_SECONDARY: Color = Color::srgb(0.725, 0.720, 0.695);
pub const TEXT_MUTED: Color = Color::srgb(0.490, 0.495, 0.498);
pub const TEXT_DARK: Color = Color::srgb(0.075, 0.080, 0.086);

/// Warm antique remaster accents for machined gunmetal consoles, badges, and bars.
pub const TEXT_IVORY_BRIGHT: Color = Color::srgb(1.000, 0.968, 0.865);
pub const WARM_IVORY: Color = Color::srgb(0.955, 0.935, 0.880);
pub const TEXT_WARM_SUB: Color = Color::srgb(0.795, 0.745, 0.625);
pub const ANTIQUE_BRASS: Color = Color::srgb(0.760, 0.625, 0.325);
pub const BRONZE_RIM: Color = Color::srgb(0.560, 0.465, 0.270);
pub const GUNMETAL_WELL: Color = Color::srgba(0.068, 0.073, 0.080, 0.92);
pub const GUNMETAL_FEED: Color = Color::srgba(0.075, 0.082, 0.090, 0.84);
pub const MORALE_CRIMSON: Color = Color::srgb(0.780, 0.265, 0.220);
pub const MORALE_AMBER: Color = Color::srgb(0.865, 0.620, 0.240);
pub const SUPPLY_STEEL_BLUE: Color = Color::srgb(0.380, 0.565, 0.765);
pub const FACTION_STAR_BLUE: Color = Color::srgb(0.165, 0.295, 0.585);

/// Authentic WWII weathered olive-gunmetal military steel palette matching
/// `minimap_handset_housing`, `olive_steel_panel`, and `hud_cable_seam`.
pub const OLIVE_CHASSIS: Color = Color::srgb(0.225, 0.255, 0.195);
pub const OLIVE_CHASSIS_DARK: Color = Color::srgb(0.135, 0.155, 0.118);
pub const OLIVE_RIM_LIGHT: Color = Color::srgb(0.415, 0.440, 0.355);
pub const OLIVE_RIM_DARK: Color = Color::srgb(0.088, 0.102, 0.078);
pub const OLIVE_SCREEN_BG: Color = Color::srgba(0.058, 0.068, 0.052, 0.98);
pub const OLIVE_ECON_BG: Color = Color::srgba(0.050, 0.058, 0.046, 0.97);
pub const OLIVE_WELL_BG: Color = Color::srgba(0.044, 0.052, 0.040, 0.96);
pub const OLIVE_DIVIDER: Color = Color::srgba(0.515, 0.465, 0.310, 0.58);

pub const ALLY_BLUE: Color = Color::srgb(0.228, 0.558, 0.902);
pub const ALLY_BLUE_BRIGHT: Color = Color::srgb(0.380, 0.710, 1.000);
pub const ENEMY_RED: Color = Color::srgb(0.847, 0.235, 0.235);
pub const ENEMY_RED_BRIGHT: Color = Color::srgb(0.960, 0.340, 0.330);
pub const NEUTRAL_SLATE: Color = Color::srgb(0.620, 0.650, 0.680);

pub const HEALTH_GREEN: Color = Color::srgb(0.300, 0.780, 0.455);
pub const HEALTH_YELLOW: Color = Color::srgb(0.902, 0.722, 0.243);
pub const HEALTH_RED: Color = Color::srgb(0.878, 0.270, 0.270);
pub const MORALE_CYAN: Color = Color::srgb(0.310, 0.775, 0.910);

pub const INCOME_GREEN: Color = Color::srgb(0.365, 0.840, 0.425);
pub const RESOURCE_GOLD: Color = Color::srgb(0.930, 0.770, 0.320);
pub const RESOURCE_AMMO: Color = Color::srgb(0.905, 0.425, 0.340);
pub const RESOURCE_OIL: Color = Color::srgb(0.390, 0.790, 0.470);
pub const RESOURCE_POP: Color = Color::srgb(0.420, 0.735, 0.955);

/// Faction-specific tactical accent stripe palette.
#[derive(Clone, Copy, Debug)]
#[allow(dead_code)]
pub struct FactionPalette {
    pub primary: Color,
    pub accent: Color,
    pub short_name: &'static str,
    pub full_name: &'static str,
}

pub fn faction_palette(nation: &str) -> FactionPalette {
    match nation.trim().to_ascii_uppercase().as_str() {
        "USA" => FactionPalette {
            primary: Color::srgb(0.31, 0.44, 0.29),
            accent: Color::srgb(0.30, 0.56, 0.82),
            short_name: "USA",
            full_name: "UNITED STATES",
        },
        "GER" => FactionPalette {
            primary: Color::srgb(0.31, 0.35, 0.33),
            accent: Color::srgb(0.75, 0.25, 0.25),
            short_name: "GER",
            full_name: "GERMANY",
        },
        "RUS" | "USSR" => FactionPalette {
            primary: Color::srgb(0.58, 0.16, 0.16),
            accent: Color::srgb(0.84, 0.66, 0.26),
            short_name: "USSR",
            full_name: "SOVIET UNION",
        },
        "GBR" | "UK" => FactionPalette {
            primary: Color::srgb(0.58, 0.51, 0.34),
            accent: Color::srgb(0.79, 0.62, 0.25),
            short_name: "GBR",
            full_name: "UNITED KINGDOM",
        },
        "JPN" => FactionPalette {
            primary: Color::srgb(0.68, 0.50, 0.21),
            accent: Color::srgb(0.80, 0.23, 0.18),
            short_name: "JPN",
            full_name: "IMPERIAL JAPAN",
        },
        _ => FactionPalette {
            primary: Color::srgb(0.28, 0.31, 0.35),
            accent: GOLD_BRASS,
            short_name: "CMD",
            full_name: "COMMAND",
        },
    }
}

/// Embedded OpenAllies typography handles for crisp, consistent rendering at every resolution.
#[derive(Resource, Clone)]
#[allow(dead_code)]
pub struct ModernFonts {
    pub display_bold: Handle<Font>,
    pub display_extrabold: Handle<Font>,
    pub text_regular: Handle<Font>,
    pub text_medium: Handle<Font>,
    pub text_semibold: Handle<Font>,
    pub mono_regular: Handle<Font>,
    pub mono_medium: Handle<Font>,
    /// Poltawski Nowy: names, headings and figures. One file with every weight.
    pub show: Handle<Font>,
    /// Cabin: every other word, also one file with every weight.
    pub words: Handle<Font>,
}

impl ModernFonts {
    pub fn load(fonts: &mut Assets<Font>) -> Self {
        let add = |fonts: &mut Assets<Font>, bytes: &'static [u8]| fonts.add(Font::from_bytes(bytes.to_vec()));
        Self {
            show: add(fonts, include_bytes!("../../../../aa-launcher/assets/fonts/poltawski-nowy.ttf")),
            words: add(fonts, include_bytes!("../../../../aa-launcher/assets/fonts/cabin.ttf")),
            display_bold: add(fonts, include_bytes!("../../../../aa-launcher/assets/fonts/aax-display-bold.ttf")),
            display_extrabold: add(fonts, include_bytes!("../../../../aa-launcher/assets/fonts/aax-display-extrabold.ttf")),
            text_regular: add(fonts, include_bytes!("../../../../aa-launcher/assets/fonts/aax-text-regular.ttf")),
            text_medium: add(fonts, include_bytes!("../../../../aa-launcher/assets/fonts/aax-text-medium.ttf")),
            text_semibold: add(fonts, include_bytes!("../../../../aa-launcher/assets/fonts/aax-text-semibold.ttf")),
            mono_regular: add(fonts, include_bytes!("../../../../aa-launcher/assets/fonts/aax-mono-regular.ttf")),
            mono_medium: add(fonts, include_bytes!("../../../../aa-launcher/assets/fonts/aax-mono-medium.ttf")),
        }
    }

    pub fn display(&self, size: f32) -> TextFont {
        TextFont::default().with_font(self.display_extrabold.clone()).with_font_size(size)
    }

    pub fn heading(&self, size: f32) -> TextFont {
        TextFont::default().with_font(self.display_bold.clone()).with_font_size(size)
    }

    pub fn body(&self, size: f32) -> TextFont {
        TextFont::default().with_font(self.text_regular.clone()).with_font_size(size)
    }

    pub fn label(&self, size: f32) -> TextFont {
        TextFont::default().with_font(self.text_semibold.clone()).with_font_size(size)
    }

    pub fn mono(&self, size: f32) -> TextFont {
        TextFont::default().with_font(self.mono_medium.clone()).with_font_size(size)
    }
}

/// Interactive button interaction + focus policy components for Bevy 0.20 UI.
#[allow(deprecated)]
pub const fn interactive_btn() -> (Interaction, bevy::ui::FocusPolicy) {
    (Interaction::None, bevy::ui::FocusPolicy::Block)
}

/// Procedural high-contrast chrome textures, etched HUD icons, and metallic
/// faction crests for the OpenAllies Modern HUD.
#[derive(Resource, Clone)]
pub struct ModernArt {
    pub minimap_bezel: Handle<Image>,
    pub star_emblem: Handle<Image>,
    /// Etched antique-gold speech-bubble icon (`64×64`) for the Minimap TR Chat button.
    pub icon_chat: Handle<Image>,
    /// Etched antique-gold headquarters/building icon (`64×64`) for Economy Bar Col 4 (Buildings).
    pub icon_building: Handle<Image>,
    /// Sculpted metallic faction crests (`128×128`) for the idle Center Console monitor well.
    pub crest_ussr: Handle<Image>,
    pub crest_usa: Handle<Image>,
    pub crest_ger: Handle<Image>,
    pub crest_gbr: Handle<Image>,
    pub crest_jpn: Handle<Image>,
}

impl ModernArt {
    pub fn generate(images: &mut Assets<Image>) -> Self {
        Self {
            minimap_bezel: images.add(build_minimap_bezel_image(256)),
            star_emblem: images.add(build_star_emblem_image(64)),
            icon_chat: images.add(build_chat_icon_image(64)),
            icon_building: images.add(build_building_icon_image(64)),
            crest_ussr: images.add(build_faction_crest_ussr(128)),
            crest_usa: images.add(build_faction_crest_usa(128)),
            crest_ger: images.add(build_faction_crest_ger(128)),
            crest_gbr: images.add(build_faction_crest_gbr(128)),
            crest_jpn: images.add(build_faction_crest_jpn(128)),
        }
    }

    /// Resolve the sculpted metallic faction crest emblem for the given nation code.
    pub fn faction_crest(&self, nation: &str) -> Handle<Image> {
        match nation.trim().to_ascii_uppercase().as_str() {
            "RUS" | "USSR" => self.crest_ussr.clone(),
            "USA" => self.crest_usa.clone(),
            "GER" => self.crest_ger.clone(),
            "GBR" | "UK" => self.crest_gbr.clone(),
            "JPN" => self.crest_jpn.clone(),
            _ => self.star_emblem.clone(),
        }
    }
}

// ---------------------------------------------------------------------------
// Beveled Metallic Panel & Button Helpers
// ---------------------------------------------------------------------------

pub const fn bevel_steel() -> BorderColor {
    BorderColor {
        top: BORDER_STEEL_BRIGHT,
        left: BORDER_STEEL,
        right: BORDER_DARK,
        bottom: BORDER_DARK,
    }
}

pub const fn bevel_gold() -> BorderColor {
    BorderColor {
        top: GOLD_BRIGHT,
        left: GOLD_BRASS,
        right: GOLD_DIM,
        bottom: GOLD_DIM,
    }
}

pub const fn bevel_recessed() -> BorderColor {
    BorderColor {
        top: BORDER_DARK,
        left: BORDER_DARK,
        right: BORDER_STEEL,
        bottom: BORDER_STEEL,
    }
}

pub const fn bevel_olive_recessed() -> BorderColor {
    BorderColor {
        top: OLIVE_RIM_DARK,
        left: OLIVE_RIM_DARK,
        right: OLIVE_RIM_LIGHT,
        bottom: OLIVE_RIM_LIGHT,
    }
}

pub const fn bevel_olive_raised() -> BorderColor {
    BorderColor {
        top: OLIVE_RIM_LIGHT,
        left: OLIVE_RIM_LIGHT,
        right: OLIVE_RIM_DARK,
        bottom: OLIVE_RIM_DARK,
    }
}

pub fn gunmetal_gradient() -> BackgroundGradient {
    BackgroundGradient(vec![Gradient::Linear(LinearGradient::to_bottom(vec![
        ColorStop::auto(Color::srgba(0.145, 0.160, 0.180, 0.96)),
        ColorStop::auto(Color::srgba(0.088, 0.098, 0.112, 0.96)),
    ]))])
}

pub fn header_gradient() -> BackgroundGradient {
    BackgroundGradient(vec![Gradient::Linear(LinearGradient::to_bottom(vec![
        ColorStop::auto(Color::srgba(0.168, 0.184, 0.204, 0.98)),
        ColorStop::auto(Color::srgba(0.106, 0.118, 0.134, 0.98)),
    ]))])
}

pub fn metallic_button_gradient() -> BackgroundGradient {
    BackgroundGradient(vec![Gradient::Linear(LinearGradient::to_bottom(vec![
        ColorStop::auto(Color::srgb(0.42, 0.41, 0.37)),
        ColorStop::auto(Color::srgb(0.27, 0.26, 0.23)),
        ColorStop::auto(Color::srgb(0.18, 0.18, 0.16)),
    ]))])
}

pub fn gold_action_gradient() -> BackgroundGradient {
    BackgroundGradient(vec![Gradient::Linear(LinearGradient::to_bottom(vec![
        ColorStop::auto(Color::srgb(0.84, 0.68, 0.32)),
        ColorStop::auto(Color::srgb(0.62, 0.48, 0.20)),
    ]))])
}

pub fn panel_shadow() -> BoxShadow {
    BoxShadow::new(
        Color::srgba(0.0, 0.0, 0.0, 0.68),
        Val::Px(0.0),
        Val::Px(4.0),
        Val::Px(0.0),
        Val::Px(12.0),
    )
}

pub fn health_bar_color(frac: f32) -> Color {
    if frac > 0.60 {
        HEALTH_GREEN
    } else if frac > 0.30 {
        HEALTH_YELLOW
    } else {
        HEALTH_RED
    }
}

/// Strip legacy `<color=...>`, `<rc>`, `<setx=...>`, `<font=...>` inline tags for crisp Modern UI text.
/// Inline special-glyph token embedded inside original Axis & Allies tooltips
/// and economy strings (see `Data/Fonts/special_glyphs_AA.tgi`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InlineGlyph {
    Money,
    Ammo,
    Fuel,
    UnitLimit,
    Building,
    Experience,
    Gem,
}

fn decode_c1_glyph(c: char) -> Option<InlineGlyph> {
    match c as u32 {
        128 | 139 => Some(InlineGlyph::Money),
        129 => Some(InlineGlyph::Ammo),
        130 => Some(InlineGlyph::Fuel),
        131 | 149 => Some(InlineGlyph::UnitLimit),
        148 => Some(InlineGlyph::Building),
        133 => Some(InlineGlyph::Experience),
        132 => Some(InlineGlyph::Gem),
        _ => None,
    }
}

/// Parse legacy markup text into alternating plain-text chunks (`Ok`) and inline
/// etched-icon tokens (`Err(InlineGlyph)`), stripping `<...>` tags and dropping
/// any unknown C1 control codes (`0x80..=0x9F`) so tofu `□` boxes never appear.
pub fn parse_inline_glyph_spans(raw: &str) -> Vec<Result<String, InlineGlyph>> {
    let mut out: Vec<Result<String, InlineGlyph>> = Vec::new();
    let mut buf = String::new();
    let flush = |buf: &mut String, out: &mut Vec<Result<String, InlineGlyph>>| {
        if !buf.is_empty() {
            out.push(Ok(std::mem::take(buf)));
        }
    };
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '<' {
            let mut tag = String::new();
            let mut closed = false;
            for t in chars.by_ref() {
                if t == '>' {
                    closed = true;
                    break;
                }
                tag.push(t);
            }
            if closed {
                if tag.to_ascii_lowercase().starts_with("setx=") {
                    buf.push_str("  ");
                }
            } else {
                buf.push('<');
                buf.push_str(&tag);
            }
        } else if let Some(glyph) = decode_c1_glyph(c) {
            flush(&mut buf, &mut out);
            out.push(Err(glyph));
        } else if ('\u{0080}'..='\u{009F}').contains(&c) {
            // Drop any other unmapped C1 special-glyph control byte so it never renders as tofu.
        } else {
            buf.push(c);
        }
    }
    flush(&mut buf, &mut out);
    out
}

/// Whether a map calls a side by this word because nobody gave it a name:
/// "kingdom_1", "team_0", "independent_2".
pub fn is_map_word(word: &str) -> bool {
    word.split_once('_').is_some_and(|(kind, n)| {
        ["kingdom", "team", "independent"].iter().any(|k| kind.eq_ignore_ascii_case(k)) && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())
    })
}

/// A text with such words said in plain ones.
pub fn say_map_words(text: &str, say: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while !rest.is_empty() {
        let inside = |c: char| c.is_alphanumeric() || c == '_';
        let end = rest.find(|c| !inside(c)).unwrap_or(rest.len());
        if end == 0 {
            let c = rest.chars().next().unwrap_or_default();
            out.push(c);
            rest = &rest[c.len_utf8()..];
            continue;
        }
        let word = &rest[..end];
        match is_map_word(word).then(|| say(word)).flatten() {
            Some(plain) => out.push_str(&plain),
            None => out.push_str(word),
        }
        rest = &rest[end..];
    }
    out
}

#[cfg(test)]
mod map_words {
    use super::*;

    #[test]
    fn a_side_without_a_name_is_said_in_plain_words() {
        let say = |w: &str| (w == "kingdom_1").then(|| "Germany".to_string());
        assert_eq!(say_map_words("kingdom_1 has lost a Bunker.", say), "Germany has lost a Bunker.");
        assert_eq!(say_map_words("Anna's kingdom_12, \u{e9}t\u{e9}", say), "Anna's kingdom_12, \u{e9}t\u{e9}");
        assert!(is_map_word("team_0") && !is_map_word("team_") && !is_map_word("Kingdom of 1") && !is_map_word("steam_1"));
    }
}

pub fn strip_legacy_markup(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for span in parse_inline_glyph_spans(raw) {
        match span {
            Ok(txt) => out.push_str(&txt),
            Err(InlineGlyph::Money) => out.push('$'),
            Err(InlineGlyph::Ammo) => out.push_str("Ammo "),
            Err(InlineGlyph::Fuel) => out.push_str("Oil "),
            Err(InlineGlyph::UnitLimit) => out.push_str("Reg "),
            Err(InlineGlyph::Building) => out.push_str("Bld "),
            Err(InlineGlyph::Experience) => out.push_str("XP "),
            Err(InlineGlyph::Gem) => {}
        }
    }
    out.trim().to_string()
}

/// Generate a high-craft brushed gunmetal & brass circular compass bezel texture
/// matching CoH3's bottom-left tactical minimap housing.
fn build_minimap_bezel_image(size: u32) -> Image {
    let mut data = vec![0u8; (size * size * 4) as usize];
    let c = size as f32 * 0.5;
    let r_outer = c - 1.5;
    let r_rim = r_outer - 5.0;
    let r_inner = r_outer - 22.0;

    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 + 0.5 - c;
            let dy = y as f32 + 0.5 - c;
            let dist = (dx * dx + dy * dy).sqrt();
            let idx = ((y * size + x) * 4) as usize;
            if dist > r_outer + 1.0 {
                continue;
            }
            let edge_aa = (r_outer + 0.5 - dist).clamp(0.0, 1.0);
            let angle = dy.atan2(dx);
            // Directional brushed-steel top-left lighting sheen.
            let sheen = ((angle + 2.35).cos() * 0.5 + 0.5).clamp(0.0, 1.0);

            if dist >= r_rim {
                // Outer dark steel + subtle top highlight rim
                let base = 0.14 + 0.18 * sheen;
                let brass = if (dist - r_rim).abs() < 1.3 { 0.22 } else { 0.0 };
                data[idx] = ((base + brass * 0.78) * 255.0).clamp(0.0, 255.0) as u8;
                data[idx + 1] = ((base + brass * 0.62) * 255.0).clamp(0.0, 255.0) as u8;
                data[idx + 2] = ((base * 1.08 + brass * 0.28) * 255.0).clamp(0.0, 255.0) as u8;
                data[idx + 3] = (edge_aa * 250.0) as u8;
            } else if dist >= r_inner {
                // Compass ring with 36 graduation ticks (major every 90 deg, medium every 30 deg)
                let deg = (angle.to_degrees().rem_euclid(360.0)) % 360.0;
                let near_tick = |step: f32, half_deg: f32| {
                    let rem = deg % step;
                    rem < half_deg || (step - rem) < half_deg
                };
                let major = near_tick(90.0, 1.35) && dist > r_inner + 3.0 && dist < r_rim - 2.0;
                let medium = near_tick(30.0, 0.95) && dist > r_inner + 6.0 && dist < r_rim - 4.0;
                let minor = near_tick(10.0, 0.65) && dist > r_inner + 10.0 && dist < r_rim - 5.0;
                let inner_brass = (dist - r_inner) < 1.6;
                let (mut r, mut g, mut b) = (0.095 + 0.06 * sheen, 0.104 + 0.06 * sheen, 0.116 + 0.065 * sheen);
                if inner_brass || major {
                    r = 0.78;
                    g = 0.64;
                    b = 0.30;
                } else if medium {
                    r = 0.48;
                    g = 0.51;
                    b = 0.55;
                } else if minor {
                    r = 0.27;
                    g = 0.30;
                    b = 0.34;
                }
                data[idx] = (r * 255.0) as u8;
                data[idx + 1] = (g * 255.0) as u8;
                data[idx + 2] = (b * 255.0) as u8;
                data[idx + 3] = 244;
            } else {
                // Deep dark well behind the angled tactical diamond map
                let vig = (dist / r_inner).clamp(0.0, 1.0);
                let v = (0.045 + 0.03 * (1.0 - vig)) * 255.0;
                data[idx] = v as u8;
                data[idx + 1] = (v * 1.06) as u8;
                data[idx + 2] = (v * 1.14) as u8;
                data[idx + 3] = 236;
            }
        }
    }

    let mut image = Image::new(
        Extent3d { width: size, height: size, depth_or_array_layers: 1 },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = bevy::image::ImageSampler::linear();
    image
}

/// Generate a crisp 5-point brass tactical star inside a dark gunmetal hexagon badge.
fn build_star_emblem_image(size: u32) -> Image {
    let mut data = vec![0u8; (size * size * 4) as usize];
    let c = size as f32 * 0.5;
    let r_hex = c * 0.88;
    let r_star_outer = c * 0.56;
    let r_star_inner = c * 0.24;

    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 + 0.5 - c;
            let dy = y as f32 + 0.5 - c;
            let dist = (dx * dx + dy * dy).sqrt();
            let idx = ((y * size + x) * 4) as usize;
            // Hexagon SDF
            let px = dx.abs();
            let py = dy.abs();
            let hex = (px * 0.866_025_4 + py * 0.5).max(py) - r_hex;
            if hex > 1.0 {
                continue;
            }
            let aa = (0.5 - hex).clamp(0.0, 1.0);
            // 5-point star test (pointing up, -PI/2)
            let ang = (dy.atan2(dx) + std::f32::consts::FRAC_PI_2).rem_euclid(std::f32::consts::TAU);
            let sector = std::f32::consts::TAU / 5.0;
            let local = (ang % sector) - sector * 0.5;
            let t = local.abs() / (sector * 0.5);
            let r_limit = r_star_outer * (1.0 - t) + r_star_inner * t;
            let in_star = dist <= r_limit;
            let border = hex > -2.5;
            let (r, g, b) = if in_star {
                (0.92, 0.78, 0.36)
            } else if border {
                (0.76, 0.62, 0.28)
            } else {
                (0.11, 0.125, 0.145)
            };
            data[idx] = (r * 255.0) as u8;
            data[idx + 1] = (g * 255.0) as u8;
            data[idx + 2] = (b * 255.0) as u8;
            data[idx + 3] = (aa * 255.0) as u8;
        }
    }

    let mut image = Image::new(
        Extent3d { width: size, height: size, depth_or_array_layers: 1 },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = bevy::image::ImageSampler::linear();
    image
}

fn new_rgba_image(size: u32, data: Vec<u8>) -> Image {
    let mut image = Image::new(
        Extent3d { width: size, height: size, depth_or_array_layers: 1 },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = bevy::image::ImageSampler::linear();
    image
}

/// Evaluate exact signed distance to a 5-point upright star centered at `(0, 0)`
/// with its top point pointing straight up (`-Y`). Negative inside, positive outside.
fn sd_star5(px: f32, py: f32, r_outer: f32, r_inner: f32) -> f32 {
    let dist = (px * px + py * py).sqrt();
    if dist < 1e-5 {
        return -r_inner;
    }
    let sector = std::f32::consts::TAU / 5.0;
    let half = sector * 0.5;
    // Shift by +half so straight-up (-PI/2) maps to local = 0.0 (exact star tip)
    // and valleys sit at local = +/-half.
    let ang = (py.atan2(px) + std::f32::consts::FRAC_PI_2 + half).rem_euclid(std::f32::consts::TAU);
    let local = (ang % sector) - half;
    let a = local.abs();
    // Exact straight edge from top tip p0=(0, -r_outer) to adjacent valley p1=(r_inner*sin(half), -r_inner*cos(half))
    let p0x = 0.0f32;
    let p0y = -r_outer;
    let p1x = r_inner * half.sin();
    let p1y = -r_inner * half.cos();
    let qx = dist * a.sin();
    let qy = -dist * a.cos();
    let ex = p1x - p0x;
    let ey = p1y - p0y;
    let elen = (ex * ex + ey * ey).sqrt().max(1e-5);
    // Outward normal of edge p0 -> p1 in screen coordinates (x right, y down) is (+ey, -ex).
    let nx = ey / elen;
    let ny = -ex / elen;
    (qx - p0x) * nx + (qy - p0y) * ny
}

/// Evaluate signed distance to a 2D line segment `a..b`.
fn sd_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let pax = px - ax;
    let pay = py - ay;
    let bax = bx - ax;
    let bay = by - ay;
    let denom = (bax * bax + bay * bay).max(1e-6);
    let h = ((pax * bax + pay * bay) / denom).clamp(0.0, 1.0);
    let dx = pax - bax * h;
    let dy = pay - bay * h;
    (dx * dx + dy * dy).sqrt()
}

/// Evaluate signed distance to an axis-aligned rounded box centered at `(cx, cy)`.
fn sd_round_box(px: f32, py: f32, cx: f32, cy: f32, hx: f32, hy: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - hx + r;
    let qy = (py - cy).abs() - hy + r;
    (qx.max(0.0).hypot(qy.max(0.0))) + qx.max(qy).min(0.0) - r
}

/// Evaluate signed distance to a triangle `(ax,ay)-(bx,by)-(cx,cy)`.
fn sd_triangle(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32, cx: f32, cy: f32) -> f32 {
    let d0 = sd_segment(px, py, ax, ay, bx, by);
    let d1 = sd_segment(px, py, bx, by, cx, cy);
    let d2 = sd_segment(px, py, cx, cy, ax, ay);
    let dist = d0.min(d1).min(d2);
    let s0 = (bx - ax) * (py - ay) - (by - ay) * (px - ax);
    let s1 = (cx - bx) * (py - by) - (cy - by) * (px - bx);
    let s2 = (ax - cx) * (py - cy) - (ay - cy) * (px - cx);
    let inside = (s0 >= 0.0 && s1 >= 0.0 && s2 >= 0.0) || (s0 <= 0.0 && s1 <= 0.0 && s2 <= 0.0);
    if inside { -dist } else { dist }
}

/// High-DPI procedural etched antique-gold speech bubble icon (`64×64` RGBA)
/// matching the Minimap Top-Right Chat socket (`ChatActivate`) in `hud2-regiment.png`.
fn build_chat_icon_image(size: u32) -> Image {
    let mut data = vec![0u8; (size * size * 4) as usize];
    let s = size as f32;

    let bubble_sdf = |nx: f32, ny: f32| -> f32 {
        // Slightly wide elliptical chat bubble centered slightly above center
        let ex = (nx - 0.50) / 0.36;
        let ey = (ny - 0.44) / 0.27;
        let d_oval = ((ex * ex + ey * ey).sqrt() - 1.0) * 0.30;
        // Crisp lower-left speech tail triangle
        let d_tail = sd_triangle(nx, ny, 0.29, 0.60, 0.46, 0.66, 0.20, 0.80);
        d_oval.min(d_tail)
    };

    for y in 0..size {
        for x in 0..size {
            let nx = (x as f32 + 0.5) / s;
            let ny = (y as f32 + 0.5) / s;
            let d = bubble_sdf(nx, ny) * s;
            let d_shadow = bubble_sdf(nx - 0.025, ny - 0.032) * s;

            // Two etched horizontal text lines carved inside the speech bubble
            let line1 = sd_round_box(nx, ny, 0.50, 0.39, 0.17, 0.026, 0.015) * s;
            let line2 = sd_round_box(nx, ny, 0.45, 0.49, 0.12, 0.026, 0.015) * s;
            let carved = line1.min(line2);

            let mut r = 0.0f32;
            let mut g = 0.0f32;
            let mut b = 0.0f32;
            let mut a = 0.0f32;

            if d_shadow < 2.2 {
                let sa = ((2.2 - d_shadow) / 3.4).clamp(0.0, 1.0) * 0.55;
                a = sa;
            }

            if d < 1.0 {
                let aa = (0.7 - d).clamp(0.0, 1.0);
                // Top-left directional brushed antique-gold sheen matching RemasterArt icons
                let sheen = (1.0 - ((nx - 0.32).hypot(ny - 0.24) * 1.15)).clamp(0.0, 1.0);
                let rim = ((d + 3.2) / 3.2).clamp(0.0, 1.0);
                let groove = 1.0 - (carved + 0.6).clamp(0.0, 1.0);
                let mut cr = (182.0 + 70.0 * sheen) * (1.0 - 0.20 * rim);
                let mut cg = (156.0 + 78.0 * sheen) * (1.0 - 0.22 * rim);
                let mut cb = (102.0 + 72.0 * sheen) * (1.0 - 0.26 * rim);
                // Dark recessed engraving for the two chat lines
                cr = cr * (1.0 - 0.68 * groove) + 28.0 * groove;
                cg = cg * (1.0 - 0.68 * groove) + 24.0 * groove;
                cb = cb * (1.0 - 0.68 * groove) + 18.0 * groove;
                let inv = 1.0 - aa;
                r = cr * aa + r * inv;
                g = cg * aa + g * inv;
                b = cb * aa + b * inv;
                a = aa + a * inv;
            }

            let idx = ((y * size + x) * 4) as usize;
            data[idx] = r.clamp(0.0, 255.0) as u8;
            data[idx + 1] = g.clamp(0.0, 255.0) as u8;
            data[idx + 2] = b.clamp(0.0, 255.0) as u8;
            data[idx + 3] = (a * 255.0).clamp(0.0, 255.0) as u8;
        }
    }
    new_rgba_image(size, data)
}

/// High-DPI procedural etched antique-gold headquarters/building icon (`64×64` RGBA)
/// for Economy Bar Column 4 (`Buildings: used/cap`, matching `hud2-regiment.png`).
fn build_building_icon_image(size: u32) -> Image {
    let mut data = vec![0u8; (size * size * 4) as usize];
    let s = size as f32;

    let house_sdf = |nx: f32, ny: f32| -> f32 {
        let roof = sd_triangle(nx, ny, 0.50, 0.14, 0.88, 0.48, 0.12, 0.48);
        let body = sd_round_box(nx, ny, 0.50, 0.64, 0.27, 0.20, 0.02);
        let chimney = sd_round_box(nx, ny, 0.70, 0.28, 0.055, 0.11, 0.01);
        roof.min(body).min(chimney)
    };

    for y in 0..size {
        for x in 0..size {
            let nx = (x as f32 + 0.5) / s;
            let ny = (y as f32 + 0.5) / s;
            let d = house_sdf(nx, ny) * s;
            let d_shadow = house_sdf(nx - 0.025, ny - 0.03) * s;
            let door = sd_round_box(nx, ny, 0.50, 0.73, 0.08, 0.11, 0.015) * s;
            let win_l = sd_round_box(nx, ny, 0.34, 0.61, 0.045, 0.045, 0.008) * s;
            let win_r = sd_round_box(nx, ny, 0.66, 0.61, 0.045, 0.045, 0.008) * s;
            let carved = door.min(win_l).min(win_r);

            let mut r = 0.0f32;
            let mut g = 0.0f32;
            let mut b = 0.0f32;
            let mut a = 0.0f32;

            if d_shadow < 2.0 {
                a = ((2.0 - d_shadow) / 3.0).clamp(0.0, 1.0) * 0.52;
            }
            if d < 1.0 {
                let aa = (0.7 - d).clamp(0.0, 1.0);
                let sheen = (1.0 - ((nx - 0.35).hypot(ny - 0.24) * 1.15)).clamp(0.0, 1.0);
                let groove = 1.0 - (carved + 0.6).clamp(0.0, 1.0);
                let mut cr = 186.0 + 66.0 * sheen;
                let mut cg = 160.0 + 74.0 * sheen;
                let mut cb = 108.0 + 68.0 * sheen;
                cr = cr * (1.0 - 0.72 * groove) + 26.0 * groove;
                cg = cg * (1.0 - 0.72 * groove) + 22.0 * groove;
                cb = cb * (1.0 - 0.72 * groove) + 18.0 * groove;
                let inv = 1.0 - aa;
                r = cr * aa + r * inv;
                g = cg * aa + g * inv;
                b = cb * aa + b * inv;
                a = aa + a * inv;
            }

            let idx = ((y * size + x) * 4) as usize;
            data[idx] = r.clamp(0.0, 255.0) as u8;
            data[idx + 1] = g.clamp(0.0, 255.0) as u8;
            data[idx + 2] = b.clamp(0.0, 255.0) as u8;
            data[idx + 3] = (a * 255.0).clamp(0.0, 255.0) as u8;
        }
    }
    new_rgba_image(size, data)
}

/// Sculpted metallic Soviet Red Star crest (`128×128` RGBA) with 3D faceted bevels
/// and antique-brass outline, inspired by `tip2-menu.png`'s idle console emblem.
fn build_faction_crest_ussr(size: u32) -> Image {
    let mut data = vec![0u8; (size * size * 4) as usize];
    let c = size as f32 * 0.5;
    let r_out = c * 0.86;
    let r_in = c * 0.35;

    for y in 0..size {
        for x in 0..size {
            let px = x as f32 + 0.5 - c;
            let py = y as f32 + 0.5 - c;
            let d = sd_star5(px, py, r_out, r_in);
            let d_sh = sd_star5(px - 2.5, py - 3.5, r_out, r_in);

            let mut r = 0.0f32;
            let mut g = 0.0f32;
            let mut b = 0.0f32;
            let mut a = 0.0f32;

            if d_sh < 5.0 {
                a = ((5.0 - d_sh) / 7.0).clamp(0.0, 1.0) * 0.62;
            }
            if d < 1.2 {
                let aa = (0.8 - d).clamp(0.0, 1.0);
                // 10-facet beveled star shading split cleanly along each upright arm ridge
                let sector = std::f32::consts::TAU / 5.0;
                let half = sector * 0.5;
                let ang = (py.atan2(px) + std::f32::consts::FRAC_PI_2 + half).rem_euclid(std::f32::consts::TAU);
                let left_facet = (ang % sector) < half;
                let top_lit = ((-py / r_out) * 0.42 + (-px / r_out) * 0.34 + 0.56).clamp(0.20, 1.15);
                let facet = if left_facet { 0.88 + 0.28 * top_lit } else { 0.54 + 0.24 * top_lit };
                let rim_gold = (-d < 3.4) as i32;
                let (cr, cg, cb) = if rim_gold == 1 {
                    (212.0 * facet, 172.0 * facet, 82.0 * facet)
                } else {
                    (202.0 * facet, 36.0 * facet, 30.0 * facet)
                };
                let inv = 1.0 - aa;
                r = cr * aa + r * inv;
                g = cg * aa + g * inv;
                b = cb * aa + b * inv;
                a = aa + a * inv;
            }
            let idx = ((y * size + x) * 4) as usize;
            data[idx] = r.clamp(0.0, 255.0) as u8;
            data[idx + 1] = g.clamp(0.0, 255.0) as u8;
            data[idx + 2] = b.clamp(0.0, 255.0) as u8;
            data[idx + 3] = (a * 255.0).clamp(0.0, 255.0) as u8;
        }
    }
    new_rgba_image(size, data)
}

/// Sculpted metallic US Allied Star inside a weathered olive-steel & antique-brass ring (`128×128`).
fn build_faction_crest_usa(size: u32) -> Image {
    let mut data = vec![0u8; (size * size * 4) as usize];
    let c = size as f32 * 0.5;
    let r_ring_out = c * 0.88;
    let r_ring_in = c * 0.74;
    let r_star_out = c * 0.68;
    let r_star_in = c * 0.27;

    for y in 0..size {
        for x in 0..size {
            let px = x as f32 + 0.5 - c;
            let py = y as f32 + 0.5 - c;
            let dist = px.hypot(py);
            let d_ring = (dist - r_ring_out).max(r_ring_in - dist);
            let d_star = sd_star5(px, py, r_star_out, r_star_in);
            let d_all = d_ring.min(d_star);
            let top_lit = ((-py / c) * 0.45 + (-px / c) * 0.35 + 0.55).clamp(0.15, 1.15);

            let mut r = 0.0f32;
            let mut g = 0.0f32;
            let mut b = 0.0f32;
            let mut a = 0.0f32;

            if dist < r_ring_out + 1.5 {
                // Deep navy/olive disc interior behind the star
                let disc_aa = (r_ring_out + 0.5 - dist).clamp(0.0, 1.0);
                r = 34.0 * top_lit;
                g = 52.0 * top_lit;
                b = 42.0 * top_lit;
                a = disc_aa * 0.85;
            }
            if d_all < 1.2 {
                let aa = (0.8 - d_all).clamp(0.0, 1.0);
                let sector = std::f32::consts::TAU / 5.0;
                let half = sector * 0.5;
                let ang = (py.atan2(px) + std::f32::consts::FRAC_PI_2 + half).rem_euclid(std::f32::consts::TAU);
                let facet = if (ang % sector) < half { 1.0 } else { 0.76 };
                let (cr, cg, cb) = if d_star < d_ring {
                    (226.0 * facet * top_lit, 222.0 * facet * top_lit, 206.0 * facet * top_lit)
                } else {
                    (196.0 * top_lit, 162.0 * top_lit, 82.0 * top_lit)
                };
                let inv = 1.0 - aa;
                r = cr * aa + r * inv;
                g = cg * aa + g * inv;
                b = cb * aa + b * inv;
                a = aa + a * inv;
            }
            let idx = ((y * size + x) * 4) as usize;
            data[idx] = r.clamp(0.0, 255.0) as u8;
            data[idx + 1] = g.clamp(0.0, 255.0) as u8;
            data[idx + 2] = b.clamp(0.0, 255.0) as u8;
            data[idx + 3] = (a * 255.0).clamp(0.0, 255.0) as u8;
        }
    }
    new_rgba_image(size, data)
}

/// Sculpted metallic German Cross (Balkenkreuz / Iron Cross silhouette, `128×128`).
fn build_faction_crest_ger(size: u32) -> Image {
    let mut data = vec![0u8; (size * size * 4) as usize];
    let c = size as f32 * 0.5;

    let cross_sdf = |px: f32, py: f32, arm_half: f32, bar_half: f32| -> f32 {
        let h_bar = sd_round_box(px, py, 0.0, 0.0, arm_half, bar_half, 1.5);
        let v_bar = sd_round_box(px, py, 0.0, 0.0, bar_half, arm_half, 1.5);
        h_bar.min(v_bar)
    };

    for y in 0..size {
        for x in 0..size {
            let px = x as f32 + 0.5 - c;
            let py = y as f32 + 0.5 - c;
            let d_outer = cross_sdf(px, py, c * 0.80, c * 0.30);
            let d_mid = cross_sdf(px, py, c * 0.72, c * 0.22);
            let d_core = cross_sdf(px, py, c * 0.62, c * 0.14);
            let top_lit = ((-py / c) * 0.4 + (-px / c) * 0.3 + 0.65).clamp(0.25, 1.15);

            let mut r = 0.0f32;
            let mut g = 0.0f32;
            let mut b = 0.0f32;
            let mut a = 0.0f32;
            if d_outer < 1.2 {
                let aa = (0.8 - d_outer).clamp(0.0, 1.0);
                let (cr, cg, cb) = if d_core < 0.0 {
                    (36.0 * top_lit, 39.0 * top_lit, 43.0 * top_lit)
                } else if d_mid < 0.0 {
                    (218.0 * top_lit, 214.0 * top_lit, 202.0 * top_lit)
                } else {
                    (92.0 * top_lit, 96.0 * top_lit, 102.0 * top_lit)
                };
                r = cr;
                g = cg;
                b = cb;
                a = aa;
            }
            let idx = ((y * size + x) * 4) as usize;
            data[idx] = r.clamp(0.0, 255.0) as u8;
            data[idx + 1] = g.clamp(0.0, 255.0) as u8;
            data[idx + 2] = b.clamp(0.0, 255.0) as u8;
            data[idx + 3] = (a * 255.0).clamp(0.0, 255.0) as u8;
        }
    }
    new_rgba_image(size, data)
}

/// Sculpted metallic UK RAF Roundel crest (`128×128`) with brushed-brass outer bezel.
fn build_faction_crest_gbr(size: u32) -> Image {
    let mut data = vec![0u8; (size * size * 4) as usize];
    let c = size as f32 * 0.5;
    let r_brass = c * 0.86;
    let r_blue = c * 0.78;
    let r_white = c * 0.53;
    let r_red = c * 0.29;

    for y in 0..size {
        for x in 0..size {
            let px = x as f32 + 0.5 - c;
            let py = y as f32 + 0.5 - c;
            let dist = px.hypot(py);
            if dist > r_brass + 1.5 {
                continue;
            }
            let aa = (r_brass + 0.6 - dist).clamp(0.0, 1.0);
            let top_lit = ((-py / c) * 0.38 + (-px / c) * 0.30 + 0.72).clamp(0.35, 1.12);
            let (cr, cg, cb) = if dist < r_red {
                (186.0 * top_lit, 38.0 * top_lit, 36.0 * top_lit)
            } else if dist < r_white {
                (224.0 * top_lit, 218.0 * top_lit, 202.0 * top_lit)
            } else if dist < r_blue {
                (38.0 * top_lit, 64.0 * top_lit, 128.0 * top_lit)
            } else {
                (198.0 * top_lit, 162.0 * top_lit, 78.0 * top_lit)
            };
            let idx = ((y * size + x) * 4) as usize;
            data[idx] = cr.clamp(0.0, 255.0) as u8;
            data[idx + 1] = cg.clamp(0.0, 255.0) as u8;
            data[idx + 2] = cb.clamp(0.0, 255.0) as u8;
            data[idx + 3] = (aa * 255.0).clamp(0.0, 255.0) as u8;
        }
    }
    new_rgba_image(size, data)
}

/// Sculpted metallic Imperial Japan Rising Sun crest (`128×128`) in antique-brass bezel.
fn build_faction_crest_jpn(size: u32) -> Image {
    let mut data = vec![0u8; (size * size * 4) as usize];
    let c = size as f32 * 0.5;
    let r_out = c * 0.86;
    let r_rim = c * 0.79;
    let r_sun = c * 0.33;

    for y in 0..size {
        for x in 0..size {
            let px = x as f32 + 0.5 - c;
            let py = y as f32 + 0.5 - c;
            let dist = px.hypot(py);
            if dist > r_out + 1.5 {
                continue;
            }
            let aa = (r_out + 0.6 - dist).clamp(0.0, 1.0);
            let top_lit = ((-py / c) * 0.38 + (-px / c) * 0.30 + 0.72).clamp(0.35, 1.12);
            let ang = py.atan2(px).rem_euclid(std::f32::consts::TAU);
            let ray = ((ang * 16.0 / std::f32::consts::TAU).floor() as i32) % 2 == 0;
            let (cr, cg, cb) = if dist >= r_rim {
                (198.0 * top_lit, 160.0 * top_lit, 74.0 * top_lit)
            } else if dist <= r_sun || ray {
                (186.0 * top_lit, 36.0 * top_lit, 32.0 * top_lit)
            } else {
                (218.0 * top_lit, 210.0 * top_lit, 190.0 * top_lit)
            };
            let idx = ((y * size + x) * 4) as usize;
            data[idx] = cr.clamp(0.0, 255.0) as u8;
            data[idx + 1] = cg.clamp(0.0, 255.0) as u8;
            data[idx + 2] = cb.clamp(0.0, 255.0) as u8;
            data[idx + 3] = (a_mul(aa, 255.0)) as u8;
        }
    }
    new_rgba_image(size, data)
}

fn a_mul(a: f32, scale: f32) -> f32 {
    (a * scale).clamp(0.0, 255.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_legacy_markup_cleans_inline_tags() {
        assert_eq!(
            strip_legacy_markup("<color=0.1,0.5,1.0>★ <rc>1st Infantry<setx=120>Cost: 200"),
            "★ 1st Infantry  Cost: 200"
        );
        assert_eq!(strip_legacy_markup("Plain text"), "Plain text");
    }

    #[test]
    fn faction_palettes_cover_all_five_nations() {
        for (code, expected) in [
            ("USA", "USA"),
            ("GER", "GER"),
            ("RUS", "USSR"),
            ("GBR", "GBR"),
            ("JPN", "JPN"),
        ] {
            assert_eq!(faction_palette(code).short_name, expected);
        }
    }

    #[test]
    fn procedural_chrome_images_have_expected_dimensions() {
        let bezel = build_minimap_bezel_image(128);
        assert_eq!(bezel.width(), 128);
        assert_eq!(bezel.height(), 128);
        let star = build_star_emblem_image(32);
        assert_eq!(star.width(), 32);
        assert_eq!(star.height(), 32);
        let chat = build_chat_icon_image(64);
        assert_eq!((chat.width(), chat.height()), (64, 64));
        let bld = build_building_icon_image(64);
        assert_eq!((bld.width(), bld.height()), (64, 64));
        for crest in [
            build_faction_crest_ussr(128),
            build_faction_crest_usa(128),
            build_faction_crest_ger(128),
            build_faction_crest_gbr(128),
            build_faction_crest_jpn(128),
        ] {
            assert_eq!((crest.width(), crest.height()), (128, 128));
            let px = crest.data.as_ref().expect("crest pixel buffer");
            // Corners MUST be strictly transparent (alpha == 0) so crests never render as opaque boxes!
            for (x, y) in [(0usize, 0usize), (127, 0), (0, 127), (127, 127)] {
                let a = px[(y * 128 + x) * 4 + 3];
                assert_eq!(a, 0, "corner ({x},{y}) must be transparent");
            }
            // Center of every crest MUST be opaque.
            let center_a = px[(64 * 128 + 64) * 4 + 3];
            assert!(center_a > 220, "center pixel must be opaque, got alpha={center_a}");
        }
        // Verify upright USSR star tip at top-center (x=64, y=14) is opaque & crimson/gold,
        // while bottom-center indentation (x=64, y=112) is transparent!
        let ussr = build_faction_crest_ussr(128);
        let udata = ussr.data.as_ref().unwrap();
        assert!(udata[(14 * 128 + 64) * 4 + 3] > 200, "USSR star top tip must be opaque");
        assert_eq!(udata[(112 * 128 + 64) * 4 + 3], 0, "USSR star bottom-center notch must be transparent");
    }

    #[test]
    fn inline_glyph_parser_and_stripper_eliminate_c1_tofu() {
        let raw = "Cost \u{0080}250\nUpkeep \u{0080}+12 \u{0081}+7 \u{0094}1\u{009F}";
        let spans = parse_inline_glyph_spans(raw);
        assert!(spans.contains(&Err(InlineGlyph::Money)));
        assert!(spans.contains(&Err(InlineGlyph::Ammo)));
        assert!(spans.contains(&Err(InlineGlyph::Building)));
        let stripped = strip_legacy_markup("Requires \u{0080}250.");
        assert_eq!(stripped, "Requires $250.");
        assert!(!stripped.chars().any(|c| ('\u{0080}'..='\u{009F}').contains(&c)));
    }
}
