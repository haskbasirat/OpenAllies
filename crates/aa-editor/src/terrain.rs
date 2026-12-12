//! Edit a placed map without rebuilding its game objects or navigation graph.
//! Only the variation field of an existing, passable land tile changes. Other
//! TERRAIN bytes (including the v6 flag byte) and other chunks are preserved.
use crate::map_file::{ChunkSource, write_map};
use aa_mapworld::{
    Chunk, MapArchive,
    archive::Encoding,
    header::MapHeader,
    terrain::{TerrainChunk, TerrainGridLayout},
};
use std::{fs, io::Write, path::Path};

/// Apply a single budget to the whole archive, including maps received over LAN.
const MAX_DECODED: u64 = 128 << 20;

pub struct Document {
    chunks: Vec<Chunk>,
    terrain: usize,
    tile_offset: usize,
    stride: usize,
    width: usize,
    height: usize,
    names: Vec<String>,
    editable: Vec<bool>,
    cells: Vec<u16>,
    original: Vec<u16>,
    changes: usize,
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

impl Document {
    /// The caller supplies its resolved variation rules. Water, mountains,
    /// unknown terrain and impassable ground must not replace ordinary land.
    pub fn open(bytes: Vec<u8>, is_land: impl Fn(&str) -> bool) -> Result<Self, String> {
        let archive = MapArchive::from_bytes(bytes).map_err(err)?;
        let mut budget = MAX_DECODED;
        let chunks: Vec<_> = archive
            .directory()
            .iter()
            .map(|entry| {
                let chunk = archive.decode_chunk(&entry.name, budget).map_err(err)?;
                budget -= entry.decoded_bytes;
                Ok::<_, String>(chunk)
            })
            .collect::<Result<_, _>>()?;
        let index = |name: &str| {
            chunks
                .iter()
                .position(|c| c.directory.name == name)
                .ok_or_else(|| format!("Missing {name}"))
        };
        let header = MapHeader::decode(&chunks[index("MAP_HEADER")?]).map_err(err)?;
        let terrain = index("TERRAIN")?;
        let t = TerrainChunk::decode(&chunks[terrain]).map_err(err)?;
        let grid = TerrainGridLayout::from_world_extents(
            header.creator.world_extents_bits,
            t.resolution_bits,
        )
        .map_err(err)?;
        if grid.tile_count().map_err(err)? != t.tiles.len() {
            return Err("Map and terrain dimensions disagree".into());
        }
        let names: Vec<_> = t
            .palette_utf16
            .iter()
            .map(|id| String::from_utf16_lossy(id))
            .collect();
        let editable = names
            .iter()
            .enumerate()
            .map(|(i, name)| (t.version == 7 || i <= 255) && is_land(name))
            .collect();
        let cells: Vec<_> = t.tiles.iter().map(|tile| tile.variation_index()).collect();
        Ok(Self {
            chunks,
            terrain,
            tile_offset: t.tile_data_offset,
            stride: t.serialized_stride as usize,
            width: grid.width as usize,
            height: grid.height as usize,
            names,
            editable,
            original: cells.clone(),
            cells,
            changes: 0,
        })
    }

    pub fn dimensions(&self) -> (usize, usize) {
        (self.width, self.height)
    }
    pub fn palette(&self) -> &[String] {
        &self.names
    }
    pub fn cells(&self) -> &[u16] {
        &self.cells
    }
    pub fn changes(&self) -> usize {
        self.changes
    }
    pub fn editable(&self, brush: u16) -> bool {
        self.editable.get(brush as usize).copied().unwrap_or(false)
    }

    /// Return the previous variation if the operation actually changed a cell.
    pub fn paint(&mut self, index: usize, brush: u16) -> Option<u16> {
        let before = *self.cells.get(index)?;
        if before == brush || !self.editable(before) || !self.editable(brush) {
            return None;
        }
        if before == self.original[index] {
            self.changes += 1;
        } else if brush == self.original[index] {
            self.changes -= 1;
        }
        self.cells[index] = brush;
        Some(before)
    }

    /// Preserve all uninterpreted parts of the map and validate the result
    /// through the archive and terrain readers before offering it to the game.
    pub fn encode(&self) -> Result<Vec<u8>, String> {
        let mut terrain = self.chunks[self.terrain].bytes.clone();
        for (i, &cell) in self.cells.iter().enumerate() {
            if self.original[i] != cell {
                let at = self.tile_offset + i * self.stride;
                let len = if self.stride == 6 { 1 } else { 2 };
                terrain[at..at + len].copy_from_slice(&cell.to_le_bytes()[..len]);
            }
        }
        let sources: Vec<_> = self
            .chunks
            .iter()
            .enumerate()
            .map(|(i, c)| ChunkSource {
                name: &c.directory.name,
                compressed: c.encoding == Encoding::Zlib,
                payload: if i == self.terrain {
                    &terrain
                } else {
                    &c.bytes
                },
            })
            .collect();
        let bytes = write_map("edited.rmp", &sources, 0).map_err(err)?;
        let archive = MapArchive::from_bytes(bytes.clone()).map_err(err)?;
        let decoded = archive.decode_chunk("TERRAIN", MAX_DECODED).map_err(err)?;
        let t = TerrainChunk::decode(&decoded).map_err(err)?;
        if !t
            .tiles
            .iter()
            .map(|tile| tile.variation_index())
            .eq(self.cells.iter().copied())
        {
            return Err("Terrain verification failed".into());
        }
        Ok(bytes)
    }
}

/// The profile's map folder is chosen by the game. No separators, dots or
/// device names are accepted. Never replace an existing file, even on a race.
pub fn save_as(folder: &Path, title: &str, bytes: &[u8]) -> Result<(), String> {
    let upper = title.to_ascii_uppercase();
    if title.is_empty()
        || title.len() > 32
        || !title
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        || matches!(upper.as_str(), "CON" | "PRN" | "NUL" | "AUX")
        || (upper.len() == 4
            && (upper.starts_with("LPT") || upper.starts_with("COM"))
            && upper.as_bytes()[3].is_ascii_digit())
    {
        return Err("Use 1-32 letters, numbers, dashes or underscores".into());
    }
    fs::create_dir_all(folder).map_err(err)?;
    let path = folder.join(format!("{title}.RMP"));
    let mut file = fs::File::create_new(&path).map_err(err)?;
    if let Err(e) = file.write_all(bytes).and_then(|_| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(err(e));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_as_never_replaces_or_leaves_the_directory() {
        let dir = std::env::temp_dir().join(format!(
            "aa-editor-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        for bad in [
            "",
            ".",
            "CON",
            "coM1",
            "LPT2",
            "../elsewhere",
            "x/y",
            "x\\y",
            "foo.rmp",
            "a:b",
        ] {
            assert!(save_as(&dir, bad, b"blocked").is_err());
        }
        assert!(!dir.exists());
        save_as(&dir, "Map_01", b"first").unwrap();
        assert!(save_as(&dir, "Map_01", b"second").is_err());
        let out = dir.join("Map_01.RMP");
        assert_eq!(fs::read(&out).unwrap(), b"first");
        fs::remove_file(out).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    #[ignore = "requires AA_GAME_ROOT containing extracted scenario maps"]
    fn terrain_changes_only_the_selected_variation_in_each_scenario() {
        let dir = std::path::PathBuf::from(std::env::var_os("AA_GAME_ROOT").unwrap())
            .join("reconstruction/assets/original/Data/Maps");
        let mut tested = 0;
        for item in fs::read_dir(dir).unwrap() {
            let path = item.unwrap().path();
            if !path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("rmp"))
            {
                continue;
            }
            let bytes = fs::read(&path).unwrap();
            let mut d = Document::open(bytes, |name| !name.contains("river")).unwrap();
            let (i, old) = d
                .cells
                .iter()
                .copied()
                .enumerate()
                .find(|&(_, v)| d.editable(v))
                .unwrap();
            let brush = d
                .cells
                .iter()
                .copied()
                .find(|&v| v != old && d.editable(v))
                .unwrap();
            assert_eq!(d.paint(usize::MAX, brush), None);
            assert_eq!(d.paint(i, old), None);
            if let Some(water) = d.cells.iter().copied().position(|v| !d.editable(v)) {
                assert_eq!(d.paint(water, brush), None);
                assert_eq!(d.paint(i, d.cells[water]), None);
            }
            assert_eq!(d.paint(i, brush), Some(old));
            assert_eq!(d.changes(), 1);
            let edited = Document::open(d.encode().unwrap(), |_| true).unwrap();
            assert_eq!(d.cells(), edited.cells());
            let off = d.tile_offset + d.stride * i;
            let len = if d.stride == 6 { 1 } else { 2 };
            for (n, (a, b)) in d.chunks.iter().zip(&edited.chunks).enumerate() {
                assert_eq!(a.directory.name, b.directory.name);
                assert_eq!(a.encoding, b.encoding);
                if n == d.terrain {
                    assert!(
                        a.bytes[..off] == b.bytes[..off]
                            && a.bytes[off + len..] == b.bytes[off + len..]
                    );
                } else {
                    assert!(a.bytes == b.bytes);
                }
            }
            assert_eq!(d.paint(i, old), Some(brush));
            assert_eq!(d.changes(), 0);
            tested += 1;
        }
        assert!(tested > 0);
        eprintln!("Edited and reloaded {tested} scenarios");
    }
}
