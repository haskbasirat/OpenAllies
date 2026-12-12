//! A profile's first random-map film otherwise rebuilds the entire rules
//! catalog, even if both GameData and GeneralData came from disk.
use super::data::RmgData;
use crate::data::DataFolder;
use aa_rules::sources::{BASELINE_LEDGER_SHA256, Origin, sha256};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

const VERSION: &str = "aa-play-random-maps-v2";

// DataFolder keys cover names, sizes and modification times. Also hash the
// actual loose definitions so restoring timestamps cannot hide a mod edit.
// Opening the sources verifies the base archive against the installed ledger.
fn key(root: &Path, folder: &DataFolder) -> anyhow::Result<String> {
    folder.with_sources(root, |sources| {
        let mut listing = format!("{VERSION}:{BASELINE_LEDGER_SHA256}:{}", folder.key());
        let files = &mut sources.files;
        for i in 0..files.catalog_entries().len() {
            let row = &files.catalog_entries()[i];
            if row.origin != Origin::V14Loose {
                continue;
            }
            let ext = row.logical_path.rsplit_once('.').map(|(_, ext)| ext.to_ascii_lowercase());
            if matches!(ext.as_deref(), Some("tgi" | "lst" | "txt")) {
                let path = row.logical_path.clone();
                let file = files.read(&path)?;
                listing.push_str(&format!("\n{}:{}:{}", path.len(), path, file.sha256));
            }
        }
        Ok(sha256(listing.as_bytes()))
    })
}

fn read(path: &Path, key: &str) -> Option<RmgData> {
    let bytes = fs::read(path).ok()?;
    let (digest, payload) = bytes.split_at_checked(64)?;
    if sha256(payload).as_bytes() != digest {
        return None;
    }
    let (stored, data): (String, RmgData) = serde_json::from_slice(payload).ok()?;
    (stored == key).then_some(data)
}

fn write(path: &Path, key: &str, data: &RmgData) -> std::io::Result<()> {
    static SERIAL: AtomicU64 = AtomicU64::new(0);
    let bytes = serde_json::to_vec(&(key, data))?;
    fs::create_dir_all(path.parent().expect("cache directory"))?;
    let id = SERIAL.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_extension(format!("{}.{}.tmp", std::process::id(), id));
    let mut file = fs::File::create_new(&tmp)?;
    let result = file.write_all(sha256(&bytes).as_bytes()).and_then(|_| file.write_all(&bytes));
    drop(file);
    result.and_then(|_| fs::rename(&tmp, path)).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

pub(super) fn load_on(root: &Path, folder: &DataFolder) -> anyhow::Result<RmgData> {
    let build = || RmgData::load(folder.catalog(root)?);
    if std::env::var("AA_PLAY_NO_CACHE").is_ok_and(|v| !v.is_empty() && v != "0") {
        return build();
    }
    let Ok(key) = key(root, folder) else { return build() };
    let path = folder.cache_path(root, "random-maps.cache");
    if let Some(data) = read(&path, &key) {
        return Ok(data);
    }
    let data = build()?;
    let _ = write(&path, &key, &data);
    Ok(data)
}

/// JSON keys cannot be pairs. Preserve both directions and the variation
/// index of each terrain transition as a sequence of map entries.
pub(super) mod transitions {
    use serde::{Deserialize, Deserializer, Serializer};
    use std::collections::BTreeMap;

    type Table = BTreeMap<(usize, usize), usize>;

    pub fn serialize<S: Serializer>(table: &Table, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(table)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Table, D::Error> {
        let pairs = Vec::<((usize, usize), usize)>::deserialize(deserializer)?;
        Ok(pairs.into_iter().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mapgen::{RandomMapData, RandomMapParams};

    #[test]
    fn transitions_preserve_both_directions() {
        let mut biome = crate::mapgen::data::BiomeDef::default();
        biome.transitions.insert((3, 7), 20);
        biome.transitions.insert((7, 3), 20);
        let bytes = serde_json::to_vec(&biome).unwrap();
        let decoded: crate::mapgen::data::BiomeDef = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(decoded.transitions, biome.transitions);
    }

    #[test]
    #[ignore = "requires AA_GAME_ROOT with the installed game data"]
    fn cached_definitions_generate_the_same_map_and_reject_stale_data() {
        let root = std::path::PathBuf::from(std::env::var_os("AA_GAME_ROOT").unwrap());
        let dir = std::env::temp_dir().join(format!("aa-mapgen-test-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let definition = dir.join("test.tgi");
        fs::write(&definition, b"first").unwrap();
        let time = fs::metadata(&definition).unwrap().modified().unwrap();
        let folder = DataFolder::new(&dir).unwrap();
        let original = key(&root, &folder).unwrap();
        fs::write(&definition, b"other").unwrap();
        fs::File::options().write(true).open(&definition).unwrap().set_modified(time).unwrap();
        let changed = DataFolder::new(&dir).unwrap();
        assert_eq!(changed.key(), folder.key());
        let edited = key(&root, &changed).unwrap();
        assert_ne!(edited, original);
        fs::remove_file(definition).unwrap();

        let maps = RandomMapData::load(&root).unwrap();
        let path = dir.join("test.cache");
        write(&path, &original, &maps.data).unwrap();
        assert!(read(&path, &edited).is_none());
        let cached = RandomMapData { data: read(&path, &original).unwrap() };
        assert!(!maps.data.name_lists.is_empty());
        assert_eq!(maps.data.name_lists, cached.data.name_lists);
        let info = maps.catalog().rmcs.into_iter().find(|r| r.ids == "rmc_alaska").unwrap();
        let params = RandomMapParams::defaults(&info, 2, 100);
        let a = maps.generate(&params).unwrap();
        let b = cached.generate(&params).unwrap();
        assert_eq!(a.terrain, b.terrain);
        assert_eq!(a.things, b.things);
        assert_eq!(a.scenery, b.scenery);
        assert_eq!(a.world_picks, b.world_picks);
        assert_eq!(a.log, b.log);

        let mut bytes = fs::read(&path).unwrap();
        *bytes.last_mut().unwrap() ^= 1;
        fs::write(&path, bytes).unwrap();
        assert!(read(&path, &original).is_none());
        write(&path, &edited, &maps.data).unwrap();
        assert!(read(&path, &edited).is_some());
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
