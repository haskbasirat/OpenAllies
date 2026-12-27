//! Actor and kingdom names the HUD shows, from the original data:
//! * an actor's name (`0x4D7F40` SetName keeps it as the string `name_<GTID>`
//!   of the world's text table; GetName, vtable +0x24, falls back to the
//!   definition's display name): a scenario map's actors take
//!   `name_<serialized GTID>` from the map's text table (Maps/<map>.TGI,
//!   e.g. `name_11613 = "Kursk"`); on a random map every city center (a
//!   Thing with a CityComponent and `name_list_ids`) gets a name from its
//!   NameList (Data/Namelists) at creation (`0x4F4A20` AssignName: a
//!   random index, then the first one of that list not given yet, so the
//!   names of one list do not repeat);
//! * a kingdom's display name: the players' names, and for the independent
//!   kingdoms the session record's name (RMC `[Kingdom] name`, e.g.
//!   side_enemy = "Enemies"; a scenario map's header `independent_N` text,
//!   e.g. "Civilian (Aggressive)").
//!
//! * a city center's name floats above it: its WhenCreated `city_name_vfx`
//!   (Effects/text_effects.tgi, VFXObjectName: the actor's name in
//!   `template_vfx_VFXObjectName_format|s`, colour 1,1,1, font
//!   large_outline, permanent, risen 10 m over its base), shown while the
//!   UVar ViewShowVFXObjectName (the options' "Names" toggle, default on)
//!   is set and the city is drawn (fog), under the HUD.
//!
//! A film's own TGI takes priority. For live random maps the generator
//! retains the name chosen at actor creation, including the original key.
//! Older saves without those assignments use a deterministic approximation.
use super::datafile;
use crate::session::Battle;
use aa_play::ActorId;
use aa_ui::fs::DataRoot;
use std::collections::HashMap;

#[derive(Default)]
pub struct Names {
    /// The battle the names were built for (map id, actor count).
    built: Option<(String, usize)>,
    /// Scenario metadata is stable for the lifetime of the loaded map.
    scenario_names: Option<HashMap<String, String>>,
    /// The film's own world text table, scoped to this HUD instance.
    film_names: HashMap<u32, String>,
    actors: HashMap<ActorId, String>,
    /// Kingdom name (aa-play id) -> display name.
    pub kingdoms: HashMap<String, String>,
}

impl Names {
    pub fn for_film(path: Option<&std::path::Path>) -> Self {
        let film_names = path
            .and_then(|rfm| std::fs::read(rfm.with_extension("TGI")).ok())
            .map(|bytes| film_table(&bytes))
            .unwrap_or_default();
        Self { film_names, ..Default::default() }
    }

    pub fn actor(&self, id: ActorId) -> Option<&str> {
        self.actors.get(&id).map(String::as_str)
    }

    /// The name a building shows: its own, else that of the city whose
    /// zone holds it (the SettlementDisplay names the settlement, not the
    /// block).
    pub fn building(&self, w: &aa_play::World, id: ActorId) -> Option<&str> {
        if let Some(n) = self.actor(id) {
            return Some(n);
        }
        let a = w.actor(id)?;
        self.actors
            .iter()
            .filter_map(|(c, n)| w.actor(*c).filter(|x| x.alive && w.data.def(x.def).city).map(|x| (x, n)))
            .filter(|(x, _)| x.pos.truncate().distance(a.pos.truncate()) <= w.data.def(x.def).city_zone_radius)
            .min_by(|p, q| p.0.pos.truncate().distance(a.pos.truncate()).total_cmp(&q.0.pos.truncate().distance(a.pos.truncate())))
            .map(|(_, n)| n.as_str())
    }

    /// A kingdom's display name.
    pub fn kingdom<'a>(&'a self, name: &'a str) -> &'a str {
        self.kingdoms.get(&name.to_ascii_lowercase()).map(String::as_str).unwrap_or(name)
    }

    /// The cities the player may know of, their names, where these float and
    /// where the city stands (drawn world).
    pub fn cities<'a>(&'a self, b: &'a Battle) -> impl Iterator<Item = (ActorId, &'a str, bevy::prelude::Vec3, bevy::prelude::Vec3)> + 'a {
        let w = &b.world;
        self.actors.iter().filter_map(move |(&id, name)| {
            let a = w.actor(id).filter(|a| a.alive && w.data.def(a.def).city)?;
            if !super::fog::drawn(b, id) {
                return None;
            }
            let ground = w.ground(a.pos.truncate()).z;
            let above = |rise: f32| crate::battle_view::to_render(bevy::prelude::Vec3::new(a.pos.x, a.pos.y, ground + rise));
            Some((id, name.as_str(), above(NAME_RISE), above(0.0)))
        })
    }

    /// Build the actor names once per battle (and again when actors were
    /// created since, e.g. a city rebuilt).
    pub fn update(&mut self, data: &DataRoot, strings: &aa_ui::resources::StringTable, b: &Battle) {
        let w = &b.world;
        if !b.in_film() && !self.film_names.is_empty() {
            self.film_names.clear();
            self.built = None;
        }
        // World actor indices are append-only, so spawning a new recruit only
        // requires examining the new actors, never reopening the map file.
        let from = match &mut self.built {
            Some((id, count)) if *id == w.map.id && *count <= w.actors.len() => {
                if *count == w.actors.len() {
                    return;
                }
                std::mem::replace(count, w.actors.len())
            }
            _ => {
                self.actors.clear();
                let path = format!("Maps/{}.RMP", w.map.id);
                self.scenario_names = data.exists(&path).then(|| map_table(data, &path));
                self.built = Some((w.map.id.clone(), w.actors.len()));
                0
            }
        };
        let added = &w.actors[from..];
        let resolve = |k: &str| if k.starts_with('#') { strings.resolve(k) } else { k.to_string() };
        // 0x4D7F40 stores name_%d of the actor's native GTID (+0x14).
        // A Rust actor index isn't that GTID. On a generated film the
        // world's original placement id is also retained in map.placed.
        if !self.film_names.is_empty() {
            for a in added.iter().filter(|a| a.alive) {
                let name = w.ids.actor(a.id).and_then(|gtid| self.film_names.get(&gtid.raw())).or_else(|| {
                    let index = w.books.actor(a.id)?.placed?;
                    self.film_names.get(&w.map.placed.get(index)?.serialized_id)
                });
                if let Some(name) = name {
                    self.actors.insert(a.id, resolve(name));
                }
            }
        }
        // a scenario map's text table
        if let Some(table) = &self.scenario_names {
            for a in added.iter().filter(|a| a.alive) {
                let Some(p) = w.books.actor(a.id).and_then(|s| s.placed).and_then(|i| w.map.placed.get(i)) else { continue };
                if let Some(n) = table.get(&format!("name_{}", p.serialized_id)) {
                    self.actors.entry(a.id).or_insert_with(|| resolve(n));
                }
            }
            return;
        }
        // The generator reserves names before placement and creates trailers
        // recursively. Use its final placed index, independent of HUD order.
        if let Some(generated) = &w.map.generated {
            for a in added.iter().filter(|a| a.alive) {
                let Some(index) = w.books.actor(a.id).and_then(|s| s.placed) else { continue };
                if let Some(name) = generated.names.get(&index) {
                    self.actors.entry(a.id).or_insert_with(|| resolve(&name.text));
                }
            }
        }
        // Older saves and actors created outside the generator have no draw.
        if !added.iter().any(|a| a.alive && w.data.def(a.def).city && !self.actors.contains_key(&a.id)) {
            return;
        }
        let (lists, centers) = name_lists(data);
        // names already given (also to cities named before)
        let mut used: std::collections::HashSet<String> = self.actors.values().cloned().collect();
        let seed = w.map.id.bytes().fold(0x9E37_79B9u64, |h, c| h.rotate_left(5) ^ u64::from(c));
        for a in added.iter().filter(|a| a.alive) {
            let def = w.data.def(a.def);
            if !def.city {
                continue;
            }
            let Some(list_ids) = centers.get(&def.id.to_ascii_lowercase()) else { continue };
            let Some(names) = lists.get(list_ids).filter(|l| !l.is_empty()) else { continue };
            if self.actors.contains_key(&a.id) {
                continue;
            }
            // Approximate the missing draw, then search from the first entry.
            let mut x = seed ^ (u64::from(a.id).wrapping_mul(0x2545_F491_4F6C_DD1D));
            x ^= x >> 33;
            let drawn = (x % names.len() as u64) as usize;
            let chosen = std::iter::once(&names[drawn]).chain(names).map(|key| resolve(key))
                .find(|candidate| !used.contains(candidate)).unwrap_or_else(|| resolve(&names[drawn]));
            used.insert(chosen.clone());
            self.actors.insert(a.id, chosen);
        }
    }
}

/// Names are serialized in the film's [Text] section beside its title
/// and description. Ignore unrelated fields, including other name keys.
fn film_table(bytes: &[u8]) -> HashMap<u32, String> {
    let decoded = aa_ui::data::decode(bytes);
    let mut names = HashMap::new();
    for node in datafile::parse(decoded.trim_start_matches('\u{feff}')) {
        if !node.name.eq_ignore_ascii_case("Text") {
            continue;
        }
        for (key, value) in node.fields {
            let Some((prefix, number)) = key.split_once('_') else { continue };
            if !prefix.eq_ignore_ascii_case("name") || value.is_empty() {
                continue;
            }
            // %d prints a signed value, including a generation in the high word.
            let Ok(gtid) = number.parse::<i32>().map(|i| i as u32).or_else(|_| number.parse::<u32>()) else { continue };
            if gtid != 0 {
                names.insert(gtid, value);
            }
        }
    }
    names
}

/// The `[Text]` fields of a map's TGI (lower-case keys).
fn map_table(data: &DataRoot, path: &str) -> HashMap<String, String> {
    let tgi = match path.rsplit_once('.') {
        Some((stem, _)) => format!("{stem}.TGI"),
        None => format!("{path}.TGI"),
    };
    let mut out = HashMap::new();
    for n in datafile::load(data, &tgi).iter().filter(|n| n.name.eq_ignore_ascii_case("Text")) {
        for (k, v) in &n.fields {
            out.insert(k.to_ascii_lowercase(), v.clone());
        }
    }
    out
}

type Lists = (HashMap<String, Vec<String>>, HashMap<String, String>);

static CACHE: std::sync::OnceLock<Lists> = std::sync::OnceLock::new();
static WARM: std::sync::Mutex<Option<std::thread::JoinHandle<Lists>>> = std::sync::Mutex::new(None);

/// Parse the name lists in the background from the start (every Buildings
/// file is read: ~0.3 s that would stall the first battle frame).
pub fn warm(root: DataRoot) {
    if let Ok(mut g) = WARM.lock() {
        if g.is_none() && CACHE.get().is_none() {
            *g = Some(std::thread::spawn(move || parse_lists(&root)));
        }
    }
}

/// The NameLists (ids -> name keys) and every Thing's `name_list_ids`
/// (Thing IDS -> list ids), parsed once.
fn name_lists(data: &DataRoot) -> &'static Lists {
    CACHE
        .get_or_init(|| {
            let warmed = WARM.lock().ok().and_then(|mut g| g.take()).and_then(|h| h.join().ok());
            warmed.unwrap_or_else(|| parse_lists(data))
        })
}

fn parse_lists(data: &DataRoot) -> Lists {
    {
        {
            let mut lists = HashMap::new();
            for f in super::gamedata::files_with(data, "Namelists", ".tgi", false) {
                for n in datafile::load(data, &f).iter().filter(|n| n.name.eq_ignore_ascii_case("NameList")) {
                    let Some(ids) = n.get("IDS").or(n.get("ids")) else { continue };
                    let names: Vec<String> = n.children_named("Name").filter_map(|c| c.get("name")).map(|s| s.trim_matches('"').to_string()).collect();
                    lists.insert(ids.to_ascii_lowercase(), names);
                }
            }
            let mut centers = HashMap::new();
            for f in super::gamedata::files_with(data, "Buildings", ".tgi", true) {
                for n in datafile::load(data, &f).iter().filter(|n| n.name.eq_ignore_ascii_case("Thing")) {
                    if let (Some(ids), Some(list)) = (n.get("IDS").or(n.get("ids")), n.get("name_list_ids")) {
                        if !list.eq_ignore_ascii_case("null") {
                            centers.insert(ids.to_ascii_lowercase(), list.to_ascii_lowercase());
                        }
                    }
                }
            }
            (lists, centers)
        }
    }
}

/// city_name_vfx (Effects/text_effects.tgi): rise_to_height and font.
const NAME_RISE: f32 = 10.0;
const NAME_FONT: &str = "large_outline";
pub(super) const CITY_WIDGET: &str = "CityNames";

/// VFX text keeps its size through camera zoom. The 1600x900 frames at two
/// zooms put the line's top at the projected point and expand the glyph
/// cells on each axis by the interface scale. Rebuild locally so a label
/// crossing the left edge doesn't clamp each glyph separately to x = 0.
fn city_text(ui: &mut aa_ui::ui::Ui, text: &str, x: f32, y: f32) -> (aa_ui::layout::Rect, Vec<aa_ui::draw::TextFace>, Vec<aa_ui::draw::GlyphQuad>) {
    use aa_ui::layout::Rect;
    let spec = aa_ui::ui::LabelSpec {
        font: NAME_FONT,
        rect: Rect::new(0.0, 0.0, ui.screen.width as f32, ui.screen.height as f32),
        clip: [0.0; 4],
        justify: aa_ui::ve::Justify::Left,
        multiline: false,
        color: [1.0; 4],
        background: [0.0; 4],
        scroll: 0.0,
    };
    let drawn = ui.label_rebuild(text, &spec);
    let g = ui.geo();
    let left = x - drawn.size[0] * g.sx * 0.5;
    let rect = Rect::new(left, y, left + drawn.size[0] * g.sx, y + drawn.size[1] * g.sy);
    let fonts = ui.ui_fonts();
    let mut faces: Vec<aa_ui::draw::TextFace> = Vec::new();
    let mut glyphs = Vec::with_capacity(drawn.quads.len());
    for q in &drawn.quads {
        let fo = fonts.font(q.font);
        let ids = fo.map(|x| x.ids.clone()).unwrap_or_default();
        let face = match faces.iter().position(|x| x.ids == ids) {
            Some(i) => i,
            None => {
                faces.push(aa_ui::draw::TextFace { ids, face: fo.map(|x| x.face.clone()) });
                faces.len() - 1
            }
        };
        glyphs.push(aa_ui::draw::GlyphQuad {
            c: q.glyph,
            face,
            rect: Rect::new(left + q.geo[0] * g.sx, y + q.geo[1] * g.sy, left + q.geo[2] * g.sx, y + q.geo[3] * g.sy),
            cell: [q.geo[4], q.geo[5]],
            color: q.color,
            highlight: q.highlight,
            image: fo.and_then(|x| x.images.get(&q.glyph)).map(|i| i.path.clone()),
        });
    }
    (rect, faces, glyphs)
}

/// The floating city names of this frame, drawn under the HUD (the
/// commands go first in the UI draw list).
#[allow(clippy::too_many_arguments)]
pub fn place(
    mut front: bevy::prelude::ResMut<super::front::Front>,
    battle: Option<bevy::prelude::Res<Battle>>,
    mut draw: bevy::prelude::ResMut<super::render::UiDraw>,
    windows: bevy::prelude::Query<&bevy::window::Window, bevy::prelude::With<bevy::window::PrimaryWindow>>,
    cameras: bevy::prelude::Query<(&bevy::prelude::Camera, &bevy::prelude::GlobalTransform), bevy::prelude::With<crate::camera::NativeCamera>>,
) {
    let _profile = crate::frame_profile::span(crate::frame_profile::NAMES);
    // The Modern look draws them itself (`modern/city_names.rs`).
    if draw.hide_legacy_batches {
        return;
    }
    let Some(b) = battle else { return };
    let f = front.as_mut();
    if f.page != super::front::Page::Game {
        return;
    }
    if !f.ui.uvars.get_bool("ViewShowVFXObjectName") {
        return;
    }
    let Ok(window) = windows.single() else { return };
    let Ok((camera, tf)) = cameras.single() else { return };
    let scale = window.scale_factor();
    let Some(hud) = f.hud.as_ref() else { return };
    let format = f.ui.strings.resolve("#template_vfx_VFXObjectName_format|s");
    let mut spots: Vec<(String, f32, f32)> = Vec::new();
    for (_, name, p, _) in hud.names.cities(&b) {
        let Ok(s) = camera.world_to_viewport(tf, p) else { continue };
        let (x, y) = (s.x * scale, s.y * scale);
        if x < -200.0 || y < -50.0 || x > window.physical_width() as f32 + 200.0 || y > window.physical_height() as f32 + 50.0 {
            continue;
        }
        spots.push((format.replacen("%s", name, 1), x, y));
    }
    if spots.is_empty() {
        return;
    }
    let geo = f.ui.geo();
    draw.city_scale = [geo.sx, geo.sy];
    let screen = aa_ui::layout::Rect::new(0.0, 0.0, window.physical_width() as f32, window.physical_height() as f32);
    let mut cmds = Vec::new();
    for (text, x, y) in spots {
        let (rect, faces, glyphs) = city_text(&mut f.ui, &text, x, y);
        if rect.r <= 0.0 || rect.b <= 0.0 || rect.l >= screen.r || rect.t >= screen.b {
            continue;
        }
        cmds.push(aa_ui::draw::DrawCmd {
            widget: CITY_WIDGET.into(),
            ve: "city_name_vfx".into(),
            kind: aa_ui::draw::DrawKind::Text(aa_ui::draw::Text {
                text,
                face: f.ui.font_face(NAME_FONT),
                font: NAME_FONT.into(),
                faces,
                glyphs,
                rect,
                justify: aa_ui::ve::Justify::Center,
                multiline: false,
                color: [1.0, 1.0, 1.0, 1.0],
                clip: Some(screen),
            }),
        });
    }
    if !cmds.is_empty() {
        let rest = std::mem::take(&mut draw.list.commands);
        cmds.extend(rest);
        draw.list.commands = cmds;
        draw.has_overlays = true;
        draw.list_gen = draw.list_gen.wrapping_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn film_sidecar_names_require_world_ids_and_do_not_carry_to_other_huds() {
        let table = film_table(br#"
            [Text language=Default]
            {
                name = "Film title"
                name_42 = "Coastal village"
                NAME_111 = "Harbor"
                name_-2147483647 = "Rebuilt"
                name_0 = "Invalid"
                name_110 = ""
            }
            [Other]
            {
                name_42 = "Unrelated"
            }
        "#);
        assert_eq!(table.len(), 3);
        assert_eq!(table[&42], "Coastal village");
        assert_eq!(table[&111], "Harbor");
        assert_eq!(table[&0x8000_0001], "Rebuilt");
        let first = Names { film_names: table, ..Default::default() };
        assert_eq!(first.film_names.len(), 3);
        assert!(Names::for_film(None).film_names.is_empty());
    }

    #[test]
    #[ignore = "requires AA_GAME_ROOT and AA_UI_TEST_FILM pointing to a copied random-map film and sibling TGI"]
    fn playback_hud_keeps_names_from_the_film_world() {
        use aa_parity::playback::{FilmData, SyncMode, open_film};
        use super::super::hud::GameHud;
        let root = std::path::PathBuf::from(std::env::var_os("AA_GAME_ROOT").unwrap());
        let path = std::path::PathBuf::from(std::env::var_os("AA_UI_TEST_FILM").unwrap());
        let reference = aa_parity::film::read_header(std::fs::read(&path).unwrap()).unwrap();
        let data = FilmData::for_film(&root, &path);
        let (world, player) = open_film(&path, &data, SyncMode::Report).unwrap();
        let mut battle = Battle::new(world, crate::session::NO_KINGDOM);
        battle.attach_film(player);
        let new_ui = || aa_ui::ui::Ui::new(DataRoot::expanded(&root.join("reconstruction")), aa_ui::layout::Screen { width: 1600, height: 900 });
        let mut ui = new_ui();
        let hud = GameHud::show_with_film(&mut ui, Some(&battle), Some(&path));
        let w = &battle.world;
        let mut checked = 0;
        for city in w.actors.iter().filter(|a| a.alive && w.data.def(a.def).city) {
            let gtid = w.ids.actor(city.id).unwrap().raw();
            let name = reference.strings.get(&format!("name_{gtid}")).unwrap();
            assert_eq!(hud.names.actor(city.id), Some(name.as_str()));
            checked += 1;
        }
        assert!(checked > 0);
        battle.film = None;
        let live = GameHud::show_with_film(&mut new_ui(), Some(&battle), Some(&path));
        assert!(live.names.film_names.is_empty());
        // Without a film table the generated assignments alone must match
        // that same world's independently recorded MAPSTRINGS.
        let w = &battle.world;
        let generated = w.map.generated.as_ref().unwrap();
        for city in w.actors.iter().filter(|a| a.alive && w.data.def(a.def).city) {
            let index = w.books.actor(city.id).unwrap().placed.unwrap();
            let gtid = w.ids.actor(city.id).unwrap().raw();
            let expected = &reference.strings[&format!("name_{gtid}")];
            assert!(generated.names.contains_key(&index));
            assert_eq!(live.names.actor(city.id), Some(expected.as_str()));
        }
    }

    #[test]
    fn city_text_is_centered_below_the_projected_point_and_scales_per_axis() {
        use aa_ui::layout::Screen;
        for screen in [Screen { width: 1024, height: 768 }, Screen { width: 1600, height: 900 }] {
            let mut ui = aa_ui::ui::Ui::new(DataRoot::workspace_default(), screen);
            let scale = ui.geo();
            let (rect, _, glyphs) = city_text(&mut ui, "Port", 10.0, 45.0);
            assert!((rect.l + rect.r - 20.0).abs() < 0.01);
            assert_eq!(rect.t, 45.0);
            assert_eq!(glyphs.len(), 4);
            // Partially off-screen glyphs are clipped at paint time, after
            // scaling. They should not all be collapsed onto the left edge.
            assert!(glyphs[0].rect.l < 0.0 && glyphs[0].rect.l < glyphs[1].rect.l);
            let (far, _, other) = city_text(&mut ui, "Port", 600.0, 240.0);
            assert!((rect.width() - far.width()).abs() < 0.001);
            for (g, h) in glyphs.iter().zip(&other) {
                assert!((g.rect.width() - h.rect.width()).abs() < 0.001);
                let w = g.rect.width() / scale.sx;
                let h = g.rect.height() / scale.sy;
                assert!((w.round() - w).abs() < 0.001 && (h.round() - h).abs() < 0.001);
            }
        }
    }
}
