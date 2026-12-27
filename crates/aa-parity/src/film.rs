//! Original film (`.RFM`) reader.
//!
//! Container: a TGCK v2 chunk file (aa-metagame `chunk_file` documents the
//! layout), read with `aa_mapworld::MapArchive` (zlib chunks included). A
//! film written by 0x76C310 has five chunks: `MAP` (a zero word), `MAP_HEADER`
//! (59EA60: header and polymorphic creator), `MAPSTRINGS`, `SessionPlayers`
//! and `Orders`.
//!
//! Orders: one `[u32 LE length][packet]` record per world tick. Film record
//! 0x74D640 writes the mirror stream at the start of every world tick
//! 0x752AE0, before playback and before GWorld update 0x4F9970. Record `r`
//! therefore holds the decrees executed in the admin ticks between world
//! updates `r` and `r + 1`; a checkpoint in record `r` is the S state after
//! `r` world updates. Playback 0x751A40 runs record `r` right before update
//! `r + 1`. Each packet is decoded with the native descriptor registry
//! (9-bit ids) and the aa-orders payload schemas. The film ordering player
//! (Admin+0x284) persists across records and changes on
//! `TGC_SetPlayerOrderDecree`, as in `AdminNode::play_film_record`.
//!
//! Decoding a real film takes the registries of the data it was recorded with:
//! a mod's definition references are wider than the stock ones
//! (`Registries::load_overlay`). A record decoded with the wrong widths stops
//! with an error or at a descriptor past the 358, so a record only counts when
//! it ends exactly on its last bit. `aa-parity corpus` runs this over every real
//! film; research/byte-exact/FILM-CORPUS.md holds the result.
use crate::decree::{Decree, id};
use crate::registries::Registries;
use crate::{Error, Result};
use aa_mapworld::header::{DerivedCreator, MapHeader, WorldParameters};
use aa_mapworld::{MapArchive, SourceIdentity};
use aa_orders::payload::Field;
use serde::Serialize;
use std::collections::BTreeMap;

/// Decoding guard for one chunk (not a game limit).
const CHUNK_BUDGET: u64 = 1 << 30;

#[derive(Clone, Debug, Serialize)]
pub struct ChunkInfo {
    pub name: String,
    pub packed_bytes: u64,
    pub decoded_bytes: u64,
    pub zlib: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct KingdomInfo {
    pub id: String,
    pub nation: String,
    pub faction: String,
    pub color: String,
    pub handicap: String,
    /// The display key (+8 through the film's strings: `side01` -> `Player`).
    pub display: String,
    /// The kingdom's team id (`string_14`, e.g. "team_1").
    pub team: String,
    /// `byte_10`: a map independent kingdom (cities), not a player slot.
    pub independent: bool,
}
impl KingdomInfo {
    fn list(parameters: &WorldParameters) -> Vec<Self> {
        parameters
            .kingdoms
            .iter()
            .map(|k| KingdomInfo {
                id: text(&k.id),
                nation: text(&k.nation),
                faction: text(&k.faction),
                color: text(&k.color),
                handicap: text(&k.handicap),
                display: text(&k.display_key),
                team: text(&k.string_14),
                independent: k.byte_10 != 0,
            })
            .collect()
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct FilmHeader {
    /// The decoded MAP_HEADER; `map_header.creator` is the base creator
    /// payload (512A00), whose `rng_seed` seeds the world RNG at 0x76AA90.
    pub map_header: MapHeader,
    /// Derived creator data (Load source IDS, Random settings).
    pub creator: DerivedCreator,
    pub creator_class: String,
    pub seed: u32,
    /// Kingdom parameters of the world creator (WP::CreateKingdomsAndTeams
    /// input), in stored order.
    pub creator_kingdoms: Vec<KingdomInfo>,
    /// Kingdom parameters of the header itself.
    pub header_kingdoms: Vec<KingdomInfo>,
    /// `rmc` of a random-map creator.
    pub rmc: Option<String>,
}

/// One SessionPlayers row (76C310): player+0x20 id, player+0x24 name and the
/// bound kingdom's Kingdom+0x188 index (`None` = no kingdom, written as
/// `u32::MAX`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SessionPlayer {
    pub id: u32,
    pub name: String,
    pub kingdom_index: Option<u32>,
}

/// One decoded decree of a world-tick record.
#[derive(Clone, Debug, Serialize)]
pub struct FilmDecree {
    /// Native descriptor ordinal.
    pub descriptor: u16,
    pub name: &'static str,
    /// The film ordering player when this decree runs (after a SetPlayer:
    /// its own player).
    pub player: Option<u32>,
    /// Absolute bit position of the payload in the packet.
    pub payload_bit: usize,
    pub decree: Decree,
    pub fields: Vec<Field>,
}

/// The decode stopped inside a record. The decrees before it are kept.
#[derive(Clone, Debug, Serialize)]
pub struct DecodeFailure {
    pub message: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct TickRecord {
    /// Film record index = world tick (see the module documentation).
    pub tick: u32,
    /// Packet body bits (0 for an empty tick).
    pub body_bits: usize,
    pub decrees: Vec<FilmDecree>,
    pub error: Option<DecodeFailure>,
}

/// A `KKC_SetSimSyncValueOrderDecree` checkpoint of the simulation sync log
/// S (`[0xB36560]`): `count` is the S last index (`end - 1`, 0x74E670), which
/// equals the number of S entries since the 0x77D900(0, 0) reset of session
/// launch 0x775BF0; `hash` is the rolling hash after that entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Checkpoint {
    pub tick: u32,
    pub count: i32,
    pub hash: i32,
}

#[derive(Clone, Debug, Serialize)]
pub struct Film {
    pub source: SourceIdentity,
    pub chunks: Vec<ChunkInfo>,
    pub header: FilmHeader,
    pub players: Vec<SessionPlayer>,
    pub map_strings_bytes: usize,
    pub ticks: Vec<TickRecord>,
    pub checkpoints: Vec<Checkpoint>,
}

fn text(units: &[u16]) -> String {
    String::from_utf16_lossy(units)
}
fn chunk_error(chunk: &'static str, message: impl Into<String>) -> Error {
    Error::Chunk {
        chunk,
        message: message.into(),
    }
}

/// SessionPlayers chunk (76C310).
pub fn decode_session_players(bytes: &[u8]) -> Result<Vec<SessionPlayer>> {
    let mut at = 0usize;
    let mut take = |n: usize| -> Result<&[u8]> {
        let end = at
            .checked_add(n)
            .filter(|&e| e <= bytes.len())
            .ok_or_else(|| chunk_error("SessionPlayers", format!("truncated at byte {at}")))?;
        let out = &bytes[at..end];
        at = end;
        Ok(out)
    };
    let word = |b: &[u8]| u32::from_le_bytes(b.try_into().expect("four bytes"));
    let count = word(take(4)?);
    let mut players = Vec::new();
    for _ in 0..count {
        let id = word(take(4)?);
        let units = u16::from_le_bytes(take(2)?.try_into().expect("two bytes")) as usize;
        let name: Vec<u16> = take(units * 2)?
            .chunks_exact(2)
            .map(|p| u16::from_le_bytes([p[0], p[1]]))
            .collect();
        let kingdom = word(take(4)?);
        players.push(SessionPlayer {
            id,
            name: text(&name),
            kingdom_index: (kingdom != u32::MAX).then_some(kingdom),
        });
    }
    if at != bytes.len() {
        return Err(chunk_error("SessionPlayers", "unconsumed bytes"));
    }
    Ok(players)
}

/// Split the Orders chunk into its per-world-tick packets.
pub fn split_orders(bytes: &[u8]) -> Result<Vec<&[u8]>> {
    let mut at = 0usize;
    let mut out = Vec::new();
    while at < bytes.len() {
        let len = bytes
            .get(at..at + 4)
            .map(|b| u32::from_le_bytes(b.try_into().expect("four bytes")) as usize)
            .ok_or_else(|| {
                chunk_error("Orders", format!("truncated record length at byte {at}"))
            })?;
        let body = bytes.get(at + 4..at + 4 + len).ok_or_else(|| {
            chunk_error("Orders", format!("record at byte {at} exceeds the chunk"))
        })?;
        out.push(body);
        at += 4 + len;
    }
    Ok(out)
}

/// Decode one world-tick packet. `player` is the persistent film ordering
/// player.
pub fn decode_record(
    tick: u32,
    body: &[u8],
    registry: &aa_orders::Registry,
    registries: &Registries,
    player: &mut Option<u32>,
) -> TickRecord {
    let mut decrees = Vec::new();
    let mut error = None;
    let body_bits = match aa_orders::Packet::new(body.to_vec()) {
        Err(e) => {
            error = Some(DecodeFailure {
                message: format!("invalid packet: {e}"),
            });
            0
        }
        Ok(packet) => {
            let bits = aa_orders::net::admin::body_bits(&packet).max(0) as usize;
            let counts = |r| registries.count(r).map(|(n, _)| n);
            let mut gate = aa_orders::Gate::default();
            let result = aa_orders::dispatch(
                Some(&packet),
                None,
                registry,
                false,
                &mut gate,
                |descriptor, cursor, _gate| {
                    let payload_bit = cursor.position().absolute().map_err(|e| e.to_string())?;
                    let fields = aa_orders::payload::decode(descriptor, cursor, registries)
                        .map_err(|e| e.to_string())?;
                    let decree = Decree::from_fields(descriptor, &fields, &counts);
                    if let Decree::SetPlayer { player: p } = decree {
                        *player = (p != 0).then_some(p);
                    }
                    decrees.push(FilmDecree {
                        descriptor: descriptor as u16,
                        name: aa_orders::native::DESCRIPTORS[descriptor].name,
                        player: *player,
                        payload_bit,
                        decree,
                        fields,
                    });
                    Ok(())
                },
            );
            if let Err(e) = result {
                error = Some(DecodeFailure {
                    message: e.to_string(),
                });
            }
            bits
        }
    };
    TickRecord {
        tick,
        body_bits,
        decrees,
        error,
    }
}

/// MAP_HEADER of a film: the header, its derived creator data. The mode word of
/// the rules is read whatever it holds (WorldRules::Load 0x512420 stores it
/// without branching on it); a film of a saved game has mode 2 in its creator.
pub fn decode_film_header(chunk: &aa_mapworld::Chunk) -> Result<(MapHeader, DerivedCreator)> {
    // A saved game's own header, when a film's chain walks through it (0x59F600):
    // its stream keeps the text of its localized strings (0x49AD70). Saved means
    // the mode's saved-game flag that 0x4981A0 registers: modes 2, 4, 5 and 6.
    if MapHeader::rules_mode(chunk).is_ok_and(aa_mapworld::world::saved_game_mode) {
        return Ok(MapHeader::decode_saved(chunk)?);
    }
    Ok(MapHeader::decode_any_creator(chunk)?)
}

fn film_header(chunk: &aa_mapworld::Chunk) -> Result<FilmHeader> {
    let (map_header, creator) = decode_film_header(chunk)?;
    let rmc = match &creator {
        DerivedCreator::Random(s) => Some(text(&s.rmc)),
        _ => None,
    };
    Ok(FilmHeader {
        creator_class: text(&map_header.creator.class_name),
        seed: map_header.creator.rng_seed,
        creator_kingdoms: KingdomInfo::list(&map_header.creator.parameters),
        header_kingdoms: KingdomInfo::list(&map_header.parameters),
        rmc,
        creator,
        map_header,
    })
}

/// A film's header and its text table, without its records: what the file dialog
/// reads of each film (0x59F570 and the resource's load).
#[derive(Clone, Debug)]
pub struct HeaderOnly {
    pub header: FilmHeader,
    /// `MAPSTRINGS` (59FDA0): the map's text table, lower-case key to text.
    pub strings: BTreeMap<String, String>,
}

impl HeaderOnly {
    /// The film's text for `key`; the key itself when it has none.
    pub fn map_string(&self, key: &str) -> String {
        self.strings
            .get(&key.to_ascii_lowercase())
            .cloned()
            .unwrap_or_else(|| key.to_owned())
    }
}

/// See [`HeaderOnly`]. A film the game never closed has an empty chunk directory
/// and no header (`Not a KKC_MapResource`).
pub fn read_header(bytes: Vec<u8>) -> Result<HeaderOnly> {
    let archive = MapArchive::from_bytes(bytes)?;
    if archive.directory().is_empty() {
        return Err(chunk_error(
            "MAP_HEADER",
            "empty chunk directory: the game never closed this film",
        ));
    }
    let header = film_header(&archive.decode_chunk("MAP_HEADER", CHUNK_BUDGET)?)?;
    let strings = archive
        .decode_chunk("MAPSTRINGS", CHUNK_BUDGET)
        .map_or_else(|_| BTreeMap::new(), |c| map_strings(&c.bytes));
    Ok(HeaderOnly { header, strings })
}

/// The `key = "text"` lines of a film's `[Text]` table.
fn map_strings(bytes: &[u8]) -> BTreeMap<String, String> {
    let text = if bytes.starts_with(&[0xFF, 0xFE]) {
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|p| u16::from_le_bytes([p[0], p[1]]))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    };
    text.lines()
        .filter_map(|line| {
            let (key, value) = line.split_once('=')?;
            let value = value.trim();
            let value = value
                .strip_prefix('"')
                .and_then(|v| v.strip_suffix('"'))
                .unwrap_or(value);
            Some((key.trim().to_ascii_lowercase(), value.to_owned()))
        })
        .collect()
}

/// What the film version check in 0x5A3980 (before CreateGWorld) does with a
/// film header on a target with this version string
/// (`[0xB3888C]`, the data's `Version` var) and build (`[0xB27A80]`, 4129.7 in
/// every AA.exe of the project). `FilmForcePlayback` skips the check.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub enum FilmVersionCheck {
    Accepted,
    /// `failed_film_wrong_version|s`, thrown with the film's version.
    WrongVersion { film: String },
    /// `failed_film_wrong_build|g`, thrown with the film's build.
    WrongBuild { film: f32 },
}

/// See [`FilmVersionCheck`]. `string_58` is header+0x58, `word_50` header+0x50,
/// filled by the header constructor 0x5A14C0 when the film was recorded. The
/// strings compare with `wcscmp`; the build with `fucompp`, as binary32.
pub fn film_version_check(header: &MapHeader, version: &str, build: f32) -> FilmVersionCheck {
    let film_version = text(&header.string_58);
    if film_version != version {
        return FilmVersionCheck::WrongVersion { film: film_version };
    }
    let film_build = f32::from_bits(header.word_50);
    if film_build == build {
        FilmVersionCheck::Accepted
    } else {
        FilmVersionCheck::WrongBuild { film: film_build }
    }
}

/// Compatibility classification for older recordings (such as stock `1.0.5.0`)
/// against a newer `1.0.5.*` release (such as Expanded `1.0.5.16`) that share
/// the same TGCK v2 container, header layout, build (`4129.7`), and 9-bit order
/// descriptor framing, while differing in definition registry counts / balance data.
///
/// Strict native validation remains [`film_version_check`] (unchanged).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub enum FilmVersionCompat {
    /// Exact version and build match (strict `film_version_check == Accepted`).
    Exact,
    /// Same `1.0.5.*` binary frame layout and build (`4129.7`), different data
    /// release (`film != target`). Safe to decode and replay when paired with its
    /// matching definition set (e.g. stock `1.0.5.0` data via `open_viewer_film`)
    /// or explicit compatibility playback (`FilmData::force_playback`).
    CompatibleLegacy { film: String, target: String },
    /// Incompatible version family.
    WrongVersion { film: String },
    /// Incompatible engine build.
    WrongBuild { film: f32 },
}

/// Returns true when two dotted version strings share the `1.0.5.*` binary film
/// wire family (same `major.minor.patch`, numeric 4th component).
pub fn same_film_wire_family(a: &str, b: &str) -> bool {
    fn parse4(s: &str) -> Option<[u32; 4]> {
        let mut it = s.trim().split('.');
        let p = [
            it.next()?.parse().ok()?,
            it.next()?.parse().ok()?,
            it.next()?.parse().ok()?,
            it.next()?.parse().ok()?,
        ];
        it.next().is_none().then_some(p)
    }
    match (parse4(a), parse4(b)) {
        (Some(x), Some(y)) => x[0] == 1 && x[1] == 0 && x[2] == 5 && x[..3] == y[..3],
        _ => false,
    }
}

/// Classify a film header against `(target_version, build)` without weakening
/// strict [`film_version_check`].
pub fn film_version_compat(header: &MapHeader, target_version: &str, build: f32) -> FilmVersionCompat {
    let film_build = f32::from_bits(header.word_50);
    if film_build != build {
        return FilmVersionCompat::WrongBuild { film: film_build };
    }
    let film_version = text(&header.string_58);
    if film_version == target_version {
        FilmVersionCompat::Exact
    } else if same_film_wire_family(&film_version, target_version) {
        FilmVersionCompat::CompatibleLegacy {
            film: film_version,
            target: target_version.to_owned(),
        }
    } else {
        FilmVersionCompat::WrongVersion { film: film_version }
    }
}

impl Film {
    pub fn read(path: &std::path::Path, registries: &Registries) -> Result<Self> {
        let bytes = std::fs::read(path).map_err(|source| Error::Io {
            path: path.display().to_string(),
            source,
        })?;
        Self::from_bytes(bytes, registries)
    }

    pub fn from_bytes(bytes: Vec<u8>, registries: &Registries) -> Result<Self> {
        let archive = MapArchive::from_bytes(bytes)?;
        let mut chunks = Vec::new();
        let mut decoded = BTreeMap::new();
        for row in archive.directory() {
            let chunk = archive.decode_chunk(&row.name, CHUNK_BUDGET)?;
            chunks.push(ChunkInfo {
                name: row.name.clone(),
                packed_bytes: row.packed_bytes,
                decoded_bytes: row.decoded_bytes,
                zlib: chunk.encoding == aa_mapworld::archive::Encoding::Zlib,
            });
            decoded.insert(row.name.clone(), chunk);
        }
        let get = |name: &'static str| {
            decoded
                .get(name)
                .ok_or_else(|| chunk_error(name, "chunk missing"))
        };

        if decoded.is_empty() {
            return Err(chunk_error(
                "MAP_HEADER",
                "empty chunk directory: the game never closed this film",
            ));
        }
        let header = film_header(get("MAP_HEADER")?)?;
        let players = decode_session_players(&get("SessionPlayers")?.bytes)?;
        let map_strings_bytes = decoded.get("MAPSTRINGS").map_or(0, |c| c.bytes.len());

        let registry = aa_orders::native::registry()?;
        let mut player = None;
        let ticks: Vec<TickRecord> = split_orders(&get("Orders")?.bytes)?
            .into_iter()
            .enumerate()
            .map(|(tick, body)| {
                decode_record(tick as u32, body, &registry, registries, &mut player)
            })
            .collect();
        let checkpoints = ticks
            .iter()
            .flat_map(|t| {
                t.decrees.iter().filter_map(move |d| match d.decree {
                    Decree::SimSyncValue { index, hash } => Some(Checkpoint {
                        tick: t.tick,
                        count: index,
                        hash,
                    }),
                    _ => None,
                })
            })
            .collect();
        Ok(Self {
            source: archive.source().clone(),
            chunks,
            header,
            players,
            map_strings_bytes,
            ticks,
            checkpoints,
        })
    }

    /// The decoded Orders chunk of a film file, for trying other registries
    /// without decoding the rest again.
    pub fn orders_chunk(bytes: Vec<u8>) -> Result<Vec<u8>> {
        let archive = MapArchive::from_bytes(bytes)?;
        if archive.directory().is_empty() {
            return Err(chunk_error(
                "Orders",
                "empty chunk directory: the game never closed this film",
            ));
        }
        Ok(archive.decode_chunk("Orders", CHUNK_BUDGET)?.bytes)
    }

    /// Decrees of world tick `tick` (empty for an empty or absent record).
    pub fn decrees_at(&self, tick: u32) -> &[FilmDecree] {
        self.ticks.get(tick as usize).map_or(&[], |t| &t.decrees)
    }
    pub fn world_ticks(&self) -> usize {
        self.ticks.len()
    }
    pub fn non_empty_ticks(&self) -> usize {
        self.ticks.iter().filter(|t| t.body_bits > 0).count()
    }
    pub fn decree_count(&self) -> usize {
        self.ticks.iter().map(|t| t.decrees.len()).sum()
    }
    /// Records whose decode stopped early.
    pub fn failures(&self) -> impl Iterator<Item = &TickRecord> {
        self.ticks.iter().filter(|t| t.error.is_some())
    }
    /// Decrees per descriptor (`"<id> <name>"`).
    pub fn histogram(&self) -> BTreeMap<String, usize> {
        let mut out = BTreeMap::new();
        for d in self.ticks.iter().flat_map(|t| &t.decrees) {
            *out.entry(format!("{:3} {}", d.descriptor, d.name))
                .or_insert(0) += 1;
        }
        out
    }
    /// The creator kingdom bound to a session player, via the SessionPlayers
    /// Kingdom+0x188 index. Taking that index as the position in the creator
    /// kingdom list is inferred from the GKingdom::Init order of the
    /// original log (side01, side02, ...).
    pub fn player_kingdom(&self, player: u32) -> Option<&KingdomInfo> {
        let index = self
            .players
            .iter()
            .find(|p| p.id == player)?
            .kingdom_index?;
        self.header.creator_kingdoms.get(index as usize)
    }
    /// The header's own kingdom parameters with the same id as the
    /// player's creator kingdom (they carry the chosen nation and general).
    pub fn player_header_kingdom(&self, player: u32) -> Option<&KingdomInfo> {
        let id = &self.player_kingdom(player)?.id;
        self.header.header_kingdoms.iter().find(|k| &k.id == id)
    }
    /// SetPlayer decrees are bookkeeping; this counts the gameplay decrees.
    pub fn is_bookkeeping(descriptor: usize) -> bool {
        matches!(
            descriptor,
            id::SET_PLAYER | id::SIM_SYNC_VALUE | id::SYNC_VALUE | id::VERSION_ACK
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aa_mapworld::header::{WorldCreator, WorldParameters, WorldRules};

    fn dummy_header(version: &str, build: f32) -> MapHeader {
        MapHeader {
            source: SourceIdentity::of(&[]),
            version: 7,
            rules: WorldRules {
                version: 4,
                mode: 3,
                game_type: Vec::new(),
                rules: Vec::new(),
            },
            parameters: WorldParameters {
                version: 1,
                teams: Vec::new(),
                kingdoms: Vec::new(),
            },
            words_0c_10: [0, 0],
            name_key: Vec::new(),
            description_key: Vec::new(),
            display_extents_bits: None,
            word_50: build.to_bits(),
            word_54: 0,
            string_58: version.encode_utf16().collect(),
            string_5c: "A&A".encode_utf16().collect(),
            string_60: Vec::new(),
            byte_64: 0,
            string_38: Vec::new(),
            string_3c: Vec::new(),
            word_40: None,
            words_18_1c: [0, 0],
            entries: Vec::new(),
            creator_offset: 0,
            creator: WorldCreator {
                class_name: Vec::new(),
                version: 0,
                rules: WorldRules {
                    version: 4,
                    mode: 0,
                    game_type: Vec::new(),
                    rules: Vec::new(),
                },
                parameters: WorldParameters {
                    version: 1,
                    teams: Vec::new(),
                    kingdoms: Vec::new(),
                },
                world_extents_bits: [0, 0],
                biome: Vec::new(),
                weather: Vec::new(),
                rng_seed: 0,
            },
        }
    }

    #[test]
    fn strict_check_and_legacy_wire_compat_distinguish_1_0_5_0() {
        let h_16 = dummy_header("1.0.5.16", 4129.7);
        let h_0 = dummy_header("1.0.5.0", 4129.7);
        let h_bad_ver = dummy_header("1.0.4.0", 4129.7);
        let h_bad_build = dummy_header("1.0.5.0", 4100.0);

        // Strict native check stays unchanged: rejects 1.0.5.0 against 1.0.5.16.
        assert_eq!(film_version_check(&h_16, "1.0.5.16", 4129.7), FilmVersionCheck::Accepted);
        assert_eq!(
            film_version_check(&h_0, "1.0.5.16", 4129.7),
            FilmVersionCheck::WrongVersion { film: "1.0.5.0".into() }
        );
        assert_eq!(
            film_version_check(&h_bad_build, "1.0.5.0", 4129.7),
            FilmVersionCheck::WrongBuild { film: 4100.0 }
        );

        // Compatibility classifier distinguishes 1.0.5.0 same-wire-family vs incompatible versions/builds.
        assert_eq!(film_version_compat(&h_16, "1.0.5.16", 4129.7), FilmVersionCompat::Exact);
        assert_eq!(
            film_version_compat(&h_0, "1.0.5.16", 4129.7),
            FilmVersionCompat::CompatibleLegacy {
                film: "1.0.5.0".into(),
                target: "1.0.5.16".into(),
            }
        );
        assert_eq!(
            film_version_compat(&h_bad_ver, "1.0.5.16", 4129.7),
            FilmVersionCompat::WrongVersion { film: "1.0.4.0".into() }
        );
        assert_eq!(
            film_version_compat(&h_bad_build, "1.0.5.16", 4129.7),
            FilmVersionCompat::WrongBuild { film: 4100.0 }
        );
        assert!(same_film_wire_family("1.0.5.0", "1.0.5.16"));
        assert!(same_film_wire_family("1.0.5.14", "1.0.5.16"));
        assert!(!same_film_wire_family("1.0.4.0", "1.0.5.16"));
        assert!(!same_film_wire_family("1.0.5", "1.0.5.16"));
    }

    #[cfg(feature = "play")]
    #[test]
    #[ignore = "probes all 21 1.0.5.0 films from qa-output/dev44-replays/current-16-1.json"]
    fn probe_1_0_5_0_films_compatibility() {
        use crate::playback::{FILM_BUILD, FilmData, SyncMode, open_film, open_viewer_film};
        use std::path::{Path, PathBuf};

        let report = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../qa-output/dev44-replays/current-16-1.json");
        if !report.is_file() {
            eprintln!("report missing: {}", report.display());
            return;
        }
        let json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&report).unwrap()).unwrap();
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let mut total = 0usize;
        let mut wire_compat = 0usize;
        let mut viewer_opened = 0usize;
        let mut viewer_all_ckpts_matched = 0usize;
        let mut viewer_ckpts_matched = 0u64;
        let mut viewer_ckpts_checked = 0u64;
        let mut forced_opened = 0usize;
        let mut forced_all_ckpts_matched = 0usize;
        let mut forced_ckpts_matched = 0u64;
        let mut forced_ckpts_checked = 0u64;

        for case in json["current_16_1"]["cases"].as_array().unwrap() {
            let reason = case["reason"].as_str().unwrap_or("");
            if !reason.contains("WrongVersion") {
                continue;
            }
            total += 1;
            let label = case["label"].as_str().unwrap_or("");
            let path = PathBuf::from(case["film_path"].as_str().unwrap());
            let head = read_header(std::fs::read(&path).unwrap()).unwrap();
            let compat = film_version_compat(&head.header.map_header, "1.0.5.16", FILM_BUILD);
            if matches!(compat, FilmVersionCompat::CompatibleLegacy { .. }) {
                wire_compat += 1;
            }
            let data = FilmData::for_film(&root, &path);
            let viewer_res = open_viewer_film(&path, &data, SyncMode::Report).map(|(mut w, mut p)| {
                let n = p.film_ticks();
                for _ in 0..n {
                    p.step(&mut w);
                }
                p.stats().clone()
            });
            let mut forced_data = data.clone();
            forced_data.force_playback = true;
            let forced_res = open_film(&path, &forced_data, SyncMode::Report).map(|(mut w, mut p)| {
                let n = p.film_ticks();
                for _ in 0..n {
                    p.step(&mut w);
                }
                p.stats().clone()
            });

            let v_str = match &viewer_res {
                Ok(s) => {
                    viewer_opened += 1;
                    viewer_ckpts_matched += s.checkpoints_matched;
                    viewer_ckpts_checked += s.checkpoints_checked;
                    if s.checkpoints_matched == s.checkpoints_checked && s.checkpoints_checked > 0 {
                        viewer_all_ckpts_matched += 1;
                    }
                    format!(
                        "OK {}/{} (first={:?})",
                        s.checkpoints_matched, s.checkpoints_checked, s.first_mismatch
                    )
                }
                Err(e) => format!("ERR({e:?})"),
            };
            let f_str = match &forced_res {
                Ok(s) => {
                    forced_opened += 1;
                    forced_ckpts_matched += s.checkpoints_matched;
                    forced_ckpts_checked += s.checkpoints_checked;
                    if s.checkpoints_matched == s.checkpoints_checked && s.checkpoints_checked > 0 {
                        forced_all_ckpts_matched += 1;
                    }
                    format!(
                        "OK {}/{} (first={:?})",
                        s.checkpoints_matched, s.checkpoints_checked, s.first_mismatch
                    )
                }
                Err(e) => format!("ERR({e:?})"),
            };
            eprintln!("{label:52} | viewer(stock 1.0.5.0): {v_str:34} | forced(1.0.5.16): {f_str}");
        }
        eprintln!(
            "TOTAL={total} wire_compat={wire_compat}/{total} | viewer_stock: opened={viewer_opened}/{total}, full_pass={viewer_all_ckpts_matched}/{total}, ckpts={viewer_ckpts_matched}/{viewer_ckpts_checked} | forced_16_1: opened={forced_opened}/{total}, full_pass={forced_all_ckpts_matched}/{total}, ckpts={forced_ckpts_matched}/{forced_ckpts_checked}"
        );
        assert_eq!(wire_compat, total);
    }
}
