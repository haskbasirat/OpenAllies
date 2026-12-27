//! What the menus tell of a map before it is played: its picture from above,
//! where each side starts, its text, and what a mission asks for. Each map is
//! read once, on a thread of its own, and kept.

use crate::ui::front::Front;
use bevy::prelude::*;
use std::collections::HashMap;
use std::sync::mpsc;

/// The picture's side in pixels. It is shown turned by 45 degrees.
const SIDE: u32 = 384;

#[derive(Clone, Debug, Default)]
pub struct Sheet {
    /// From above, north up, not yet turned.
    pub picture: Option<Handle<Image>>,
    /// Where each side starts, by the map's start number: its kingdom's id in
    /// the map (none without a player), and the place as
    /// shares of the picture from its top left.
    pub starts: Vec<(String, Vec2)>,
    pub text: String,
    /// A mission's main objectives, in their order.
    pub goals: Vec<String>,
}

struct Read {
    path: String,
    pixels: Vec<u8>,
    starts: Vec<(String, Vec2)>,
    text: String,
    goals: Vec<String>,
}

#[derive(Resource, Default)]
pub struct Atlas {
    sheets: HashMap<String, Sheet>,
    asked: std::collections::HashSet<String>,
    door: Option<(mpsc::Sender<Read>, std::sync::Mutex<mpsc::Receiver<Read>>)>,
    /// Goes up with every map that has been read.
    pub revision: u32,
}

impl Atlas {
    /// The sheet of a map file such as `Maps/(2v2)Berlin.RMP`; none until it has
    /// been read (then [`Atlas::revision`] is another).
    pub fn sheet(&mut self, front: &Front, path: &str) -> Option<Sheet> {
        let key = path.to_ascii_lowercase();
        if let Some(s) = self.sheets.get(&key) {
            return Some(s.clone());
        }
        if self.asked.insert(key.clone()) {
            let (tx, _) = self.door.get_or_insert_with(|| {
                let (tx, rx) = mpsc::channel();
                (tx, std::sync::Mutex::new(rx))
            });
            let root = front.custom.root();
            let game = root.parent().unwrap_or(root).to_path_buf();
            let (tx, data, path) = (tx.clone(), front.ui.store.root.clone(), path.to_owned());
            let _ = std::thread::Builder::new().name("map-sheet".into()).spawn(move || {
                let _ = tx.send(read(&data, &game, &path, key));
            });
        }
        None
    }
}

fn read(data: &aa_ui::fs::DataRoot, game: &std::path::Path, path: &str, key: String) -> Read {
    let mut out = Read { path: key, pixels: Vec::new(), starts: Vec::new(), text: String::new(), goals: Vec::new() };
    let Some(bytes) = crate::ui::gamedata::read_resource(data, path) else {
        warn!("map sheet: {path} not found");
        return out;
    };
    if let Some(info) = crate::ui::gamedata::read_map_bytes(data, path, bytes.clone()) {
        out.text = info.description;
    }
    let strings = crate::ui::gamedata::map_strings(data, path);
    out.goals = aa_play::triggers::main_objectives(&bytes, |k| strings.get(&k.to_ascii_lowercase()).cloned());
    let id = path.rsplit_once('.').map_or(path, |p| p.0).to_owned();
    let map = crate::preload::game_data(game).and_then(|d| aa_play::GameMap::load_file(&id, bytes, &d, None));
    match map {
        Ok(m) => {
            out.pixels = crate::ui::minimap::picture(data, &m, SIDE);
            let size = Vec2::new(m.width as f32, m.height as f32) * m.cell_size;
            for (i, at) in m.start_locations.iter().enumerate() {
                let id = m.player_slots.get(i).and_then(|&s| m.slots.get(s)).map(|s| s.id.clone()).unwrap_or_default();
                out.starts.push((id, Vec2::new(at.x / size.x, 1.0 - at.y / size.y)));
            }
        }
        Err(e) => warn!("map sheet: {path}: {e:#}"),
    }
    out
}

pub fn update(mut atlas: ResMut<Atlas>, mut images: ResMut<Assets<Image>>) {
    let Some((_, rx)) = &atlas.bypass_change_detection().door else { return };
    let Some(r) = rx.lock().ok().and_then(|rx| rx.try_recv().ok()) else { return };
    let picture = (!r.pixels.is_empty()).then(|| {
        let img = image::RgbaImage::from_raw(SIDE, SIDE, r.pixels).expect("a map picture fills its size");
        images.add(super::look::with_mips(img))
    });
    atlas.sheets.insert(r.path, Sheet { picture, starts: r.starts, text: r.text, goals: r.goals });
    atlas.revision += 1;
}
