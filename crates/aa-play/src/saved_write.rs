//! Writing a saved game, the counterpart of [`crate::saved_world`]: the Save Game
//! task (`KKC_ResourceManagerTaskSaveGame::SaveGame` 0x5A0500 -> SaveFull 0x5A0380
//! -> the resource's Save 0x5B26B0 / 0x5B1C70, which writes the map resource with
//! its virtual +0x50) and the world's chunks, written by GWorld's Save 0x4F2DB0.
//! 0x5A0500 calls SaveFull with 0, which skips SaveFull's verify and repair of the
//! map status (GWorld+44); only the task's Run 0x5A0BA0 in its mode 1 calls
//! SaveFull(1), and repairs only when the byte `[B39940]+0x280` is set. A game saved
//! from the game menu so keeps the map status the world had.
//!
//! The file is the original's chunk file ("TGCK" version 2, the container of
//! `aa_metagame::chunk_file`) with the chunks of [`CHUNKS`], in that order, every one
//! zlib-compressed but `MAP` when the save is compressed (the byte 4F2DB0 passes to
//! each chunk's open 0x859150, read through `[B39940]+0x28C`): the directory of every
//! original saved game has this order and these encodings.
//!
//! In part. What is ported here, each proven byte for byte against the original's
//! own saved games (`tests::original_saved_games_re_encode_exactly`):
//! - the chunk order and encodings ([`CHUNKS`]);
//! - `GWORLD` ([`GworldWords`]): 4F2DB0's version word (0x8589B0 with 28), then the
//!   world's +D4 stream, +DC tick, +E0 begin, +E4 end, +E8 step, +140, +184, +194,
//!   +198, +44 and +48, 48 bytes, named as the world's sync dump 0x4F6280 names
//!   them. [`GworldWords::of_world`] takes each from where `aa-play` keeps it (see
//!   there); the words no battle code of `aa-play` changes come from the GWORLD the
//!   battle was loaded from;
//! - `IDMGR` ([`IdmgrWords`]): the GTID manager's Save 0x4EFD30, version 0, the next
//!   slot (+60008), the highest slot (+6000C), the capacity 0x10000 and the
//!   generations of slots 0..highest (+4, `highest * 2` bytes; the load 0x4F0230
//!   reads that many). [`IdmgrWords::of_world`] writes them from `crate::ids`;
//! - `MISC_DATA` ([`MiscData`]), the tail of 4F2DB0, read and written again; `aa-play`
//!   keeps none of it yet;
//! - the record writes ([`Out`]): 0x4F1B90's head (definition, class, GTID) and
//!   GThing's part, and with them `TEAMS` ([`TeamsChunk`]: the count +170, a
//!   presence byte and a record for each team) and `KINGDOMS` ([`KingdomsChunk`]: the
//!   word +158, the count +14C, a presence byte and a record for each kingdom), each
//!   the inverse of `aa_mapworld`'s reader;
//! - the frame of `DYNAMIC_THINGS` and its index ([`ThingsChunk`], 0x4F24C0: a word 0
//!   and the version 11, the records, then the index's word 0, the count and each
//!   record's length);
//! - a thing's GActor tail ([`thing_tail`], [`Out::component`]): the masks, every
//!   saved component in the Load's order, an organization with its members' records
//!   ([`Out::organization`], [`Out::walked_record`]), then the actor's own words,
//!   each the inverse of `aa_mapworld`'s component readers and saved-world walk
//!   (`tests::original_saved_things_re_encode_from_the_walk`, `components_read_back`);
//! - `UPDATABLES` ([`UpdatablesChunk`]): the Updatable table's count and the five
//!   world queues.
//!
//! Written from the world (`of_world`), the rest of each chunk as the battle was
//! loaded: `GWORLD`, `IDMGR`; in `KINGDOMS` the stockpiles and the Commander ([`KingdomsChunk::of_world`]); in `DYNAMIC_THINGS` which things
//! are still live and where they stand ([`ThingsChunk::of_world`]). Not written from
//! the world yet: the components' contents (health, supply, queues), the Minds, the
//! actor state, a thing made since the load, a researched property, `TEAMS`,
//! `UPDATABLES` (`crate::scheduler`'s queues) and `MISC_DATA`.
//!
//! Not written at all yet, each by the original's writer named: `MAP` and
//! `MAP_HEADER` (the map resource), `RULES` (GWorld+0C), `TERRAIN` (+30),
//! `HEIGHT_MAP` (+34), `MOUNTAIN_HEIGHT_MAP` (+38, then the byte +275 in the same
//! chunk), `RESTRICTION_GROUPS` (0x503FA0), `OBJECTIVES` (count +254 and each
//! objective's Save, then the word +25C), `USED_REQUIRED_OBJECTS` with its index,
//! `TRIGGERS` (0x54C830), `DENIZEN_GROUPS` (0x56A2A0), `SUN` (+4C). A campaign
//! battle (rules mode 4) also writes `METAGAME` after `KINGDOMS` (0x938960). So a
//! battle cannot be saved from `aa-play` yet: these chunks taken from the map would
//! load as the battle's start, not as it stands.

use aa_mapworld::actor_payload::{ActorLists, ActorPayload, ActorTail, CountedList, PresentString, PresentWord, PropertiesPayload, UpdatablePayload};
use aa_mapworld::inventory::{ActorPrefix, ByteSpan, ObjectState};
use aa_mapworld::saved_components::{
    BodyPayload, SavedComponent, StructurePayload, SupplyPayload,
};
use aa_mapworld::saved_world::{DamageRecord, SavedAircraft, SavedOrganization, SavedProperty, SavedQueueItem, SavedThing};
use aa_mapworld::kingdoms::{
    AbilityState, AiState, Commander, KingdomPayload, Kingdoms, PropertyState, ReferenceWord,
    StrategicEntry, StrategicState, TacticalState, TeamRecord, Teams,
};
use aa_mapworld::recruitment::{ItemState, Recruitment};
use aa_mapworld::terrain::TerrainChunk;
use aa_mapworld::{Chunk, IdManagerState, Inventory, MapArchive, Placement, ThingState, WorldState};

/// The chunks of a saved battle outside the campaign in the order the original
/// writes them, and whether each is compressed in a compressed save (`MAP`, the
/// resource's own word, never). A campaign battle (rules mode 4) has `METAGAME`
/// after `KINGDOMS` as well; no campaign save has been checked.
pub const CHUNKS: [(&str, bool); 21] = [
    ("MAP", false),
    ("MAP_HEADER", true),
    ("GWORLD", true),
    ("RULES", true),
    ("TERRAIN", true),
    ("HEIGHT_MAP", true),
    ("MOUNTAIN_HEIGHT_MAP", true),
    ("IDMGR", true),
    ("RESTRICTION_GROUPS", true),
    ("TEAMS", true),
    ("OBJECTIVES", true),
    ("KINGDOMS", true),
    ("USED_REQUIRED_OBJECTS", true),
    ("USED_REQUIRED_OBJECTS_INDEX", true),
    ("DYNAMIC_THINGS", true),
    ("DYNAMIC_THINGS_INDEX", true),
    ("TRIGGERS", true),
    ("DENIZEN_GROUPS", true),
    ("SUN", true),
    ("UPDATABLES", true),
    ("MISC_DATA", true),
];

/// The version 4F2DB0 writes first (0x8589B0 with 0x1C).
pub const GWORLD_VERSION: u32 = 0x1C;

/// GWorld+48 `m_mission_state` once StartMission 0x4FDCE0 has run.
pub const MISSION_RUNNING: u32 = 1;
/// GWorld+48 once 0x4F4DA0 has settled the mission's result.
pub const MISSION_ENDED: u32 = 2;

/// The words of the `GWORLD` chunk, in 4F2DB0's order, with the names the world's
/// sync dump 0x4F6280 gives them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GworldWords {
    /// +D4 `m_rng`: the world's random stream.
    pub stream: u32,
    /// +DC `m_game_ticks`.
    pub tick: u32,
    /// +E0, +E4, +E8 `m_game_time_begin_tick`, `m_game_time_end_tick`,
    /// `m_game_time_per_tick`, as bits.
    pub begin: u32,
    pub end: u32,
    pub step: u32,
    /// +140 `m_next_gplayer_id`. Nothing but the constructor 0x4F7D00 (0) and the
    /// load writes it that has been found; 0 on every original save.
    pub next_gplayer_id: u32,
    /// +184 `m_next_camera_id`, raised by the camera's virtual 0x4DBFB0 as it names
    /// a new camera `camera_%d`.
    pub next_camera_id: u32,
    /// +194 `m_next_area_id`, raised by the area's virtual 0x4DB890 (`area_%d`).
    pub next_area_id: u32,
    /// +198 `m_next_structure_queue_item_id`: the KKC_StructureQueueItem
    /// constructors 0x5895B0, 0x5896E0, 0x589830 and 0x589920 raise it and take the
    /// new value as the item's id.
    pub next_structure_queue_item_id: u32,
    /// +44 `m_map_status`: StartMission 0x4FDCE0 reports
    /// `start_mission_map_not_verified` below 2 (`KKE_MAP_STATUS_REPAIRED`), and the
    /// verify 0x4F8FE0 raises it to 2. 2 on every shipped map and original save.
    pub map_status: u32,
    /// +48 `m_mission_state`: 0 from the constructor 0x4F7D00, [`MISSION_RUNNING`]
    /// from StartMission, [`MISSION_ENDED`] from 0x4F4DA0. The other writes found
    /// are the load and 0x4F51F0, which copies +44 and +48 from another world.
    pub mission_state: u32,
}

impl GworldWords {
    /// The words a saved chunk holds (a version 28 one holds every word).
    pub fn of_state(state: &WorldState) -> Option<Self> {
        (state.version == GWORLD_VERSION && state.trailing.is_empty()).then_some(())?;
        Some(Self {
            stream: state.rng_state,
            tick: state.word_dc,
            begin: state.begin_time_bits,
            end: state.word_e4,
            step: state.delta_bits,
            next_gplayer_id: state.word_140,
            next_camera_id: state.word_184?,
            next_area_id: state.word_194?,
            next_structure_queue_item_id: state.word_198?,
            map_status: state.word_44?,
            mission_state: state.word_48?,
        })
    }

    /// The world as it stands, `loaded` the GWORLD of the map or saved game the
    /// battle was loaded from:
    /// - the stream and the clock are the world's;
    /// - +198 is `Books::next_item`, which aa-play's queue item creation raises as
    ///   the constructors do (`production::native` `next_item_id`);
    /// - +48: in a battle the mission state only rises, 0 -> 1 -> 2 (no write of 0
    ///   but the constructor's has been found), so it is the higher of the loaded one
    ///   and what the world has reached since: 1 once the session started
    ///   (`World::session_started`), 2 once a winner was settled (`World::winner`,
    ///   which aa-play's 0x4E9720 / 0x4F4DA0 ports set where 0x4F4DA0 sets 2);
    /// - +140, +184, +194 and +44 are the loaded ones: aa-play has no GPlayer, camera
    ///   or area creation, and saving from the game menu does not repair the map.
    ///   Whether the original creates a camera or an area in a battle is not settled.
    pub fn of_world(world: &crate::world::World, loaded: &Self) -> Self {
        let reached = if world.winner.is_some() {
            MISSION_ENDED
        } else if world.session_started {
            MISSION_RUNNING
        } else {
            0
        };
        Self {
            stream: world.native_rng.state,
            tick: world.clock.tick,
            begin: world.clock.begin.0,
            end: world.clock.end.0,
            step: world.clock.step.0,
            next_structure_queue_item_id: world.books.next_item,
            mission_state: loaded.mission_state.max(reached),
            ..*loaded
        }
    }

    /// The chunk's bytes.
    pub fn encode(&self) -> Vec<u8> {
        let words = [
            GWORLD_VERSION,
            self.stream,
            self.tick,
            self.begin,
            self.end,
            self.step,
            self.next_gplayer_id,
            self.next_camera_id,
            self.next_area_id,
            self.next_structure_queue_item_id,
            self.map_status,
            self.mission_state,
        ];
        words.iter().flat_map(|w| w.to_le_bytes()).collect()
    }
}

/// The words of the `IDMGR` chunk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdmgrWords {
    pub next_slot: u32,
    pub highest_slot: u32,
    /// The generations of slots 0..highest_slot.
    pub generations: Vec<u16>,
}

/// The capacity word of `IDMGR`: the manager's 0x10000 slots.
pub const IDMGR_CAPACITY: u32 = 0x1_0000;

impl IdmgrWords {
    pub fn of_state(state: &IdManagerState) -> Self {
        Self { next_slot: state.next_slot, highest_slot: state.highest_slot, generations: state.serialized_generations.clone() }
    }

    /// The world's GTID manager as 0x4EFD30 writes it: the next-fit cursor, the
    /// highest slot ever taken, and the generation of every slot below it, live or
    /// free.
    pub fn of_world(world: &crate::world::World) -> Self {
        let highest = world.ids.highest_slot().max(0) as u32;
        Self {
            next_slot: u32::from(world.ids.next_slot()),
            highest_slot: highest,
            generations: (0..highest).map(|s| world.ids.generation_at(s as u16)).collect(),
        }
    }

    /// The chunk's bytes: version 0, next, highest, capacity, then `highest`
    /// generations. `None` unless there are exactly `highest` generations (what
    /// the load 0x4F0230 reads).
    pub fn encode(&self) -> Option<Vec<u8>> {
        (self.generations.len() == self.highest_slot as usize).then_some(())?;
        let mut out = Vec::with_capacity(16 + self.generations.len() * 2);
        for w in [0, self.next_slot, self.highest_slot, IDMGR_CAPACITY] {
            out.extend(w.to_le_bytes());
        }
        for g in &self.generations {
            out.extend(g.to_le_bytes());
        }
        Some(out)
    }
}

/// The `MISC_DATA` chunk, the last 4F2DB0 writes: the count +26C and each entry of
/// +268 (its text and its word +4; on the original's saves a `namelist_*` id and a
/// number), the word +278, the text +290 (empty when there is none), the count of
/// the list +294 and each of its texts, then a byte, set when +27C is, and its two
/// words. A text is a 16-bit length and that many UTF-16 units. `aa-play` keeps
/// none of this yet, so only a decoded chunk is written again.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MiscData {
    pub entries: Vec<(Vec<u16>, u32)>,
    pub word_278: u32,
    pub text_290: Vec<u16>,
    pub texts_294: Vec<Vec<u16>>,
    pub pair_27c: Option<[u32; 2]>,
}

impl MiscData {
    pub fn encode(&self) -> Vec<u8> {
        // The string write puts the 16-bit length, then `(length & 0xFFFF) * 2` bytes.
        fn text(out: &mut Vec<u8>, t: &[u16]) {
            let t = &t[..t.len() & 0xFFFF];
            out.extend((t.len() as u16).to_le_bytes());
            out.extend(t.iter().flat_map(|u| u.to_le_bytes()));
        }
        let mut out = Vec::new();
        out.extend((self.entries.len() as u32).to_le_bytes());
        for (t, w) in &self.entries {
            text(&mut out, t);
            out.extend(w.to_le_bytes());
        }
        out.extend(self.word_278.to_le_bytes());
        text(&mut out, &self.text_290);
        out.extend((self.texts_294.len() as u32).to_le_bytes());
        for t in &self.texts_294 {
            text(&mut out, t);
        }
        out.push(u8::from(self.pair_27c.is_some()));
        for w in self.pair_27c.iter().flatten() {
            out.extend(w.to_le_bytes());
        }
        out
    }

    /// The chunk read in the same order; `None` unless it ends exactly there.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        fn take<'a>(bytes: &'a [u8], at: &mut usize, n: usize) -> Option<&'a [u8]> {
            let b = bytes.get(*at..at.checked_add(n)?)?;
            *at += n;
            Some(b)
        }
        fn word(bytes: &[u8], at: &mut usize) -> Option<u32> {
            take(bytes, at, 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        }
        fn text(bytes: &[u8], at: &mut usize) -> Option<Vec<u16>> {
            let n = take(bytes, at, 2).map(|b| u16::from_le_bytes([b[0], b[1]]))? as usize;
            Some(take(bytes, at, n * 2)?.chunks_exact(2).map(|u| u16::from_le_bytes([u[0], u[1]])).collect())
        }
        let at = &mut 0usize;
        let count = word(bytes, at)?;
        let mut entries = Vec::new();
        for _ in 0..count {
            let t = text(bytes, at)?;
            entries.push((t, word(bytes, at)?));
        }
        let word_278 = word(bytes, at)?;
        let text_290 = text(bytes, at)?;
        let count = word(bytes, at)?;
        let mut texts_294 = Vec::new();
        for _ in 0..count {
            texts_294.push(text(bytes, at)?);
        }
        let pair_27c = match take(bytes, at, 1)?[0] {
            0 => None,
            _ => Some([word(bytes, at)?, word(bytes, at)?]),
        };
        (*at == bytes.len()).then_some(Self { entries, word_278, text_290, texts_294, pair_27c })
    }
}

/// The stream writes the record Saves make: little-endian words and bytes, and a
/// text as its 16-bit length and `length & 0xFFFF` UTF-16 units.
#[derive(Clone, Debug, Default)]
pub struct Out(pub Vec<u8>);

impl Out {
    pub fn word(&mut self, w: u32) {
        self.0.extend(w.to_le_bytes());
    }
    pub fn byte(&mut self, b: u8) {
        self.0.push(b);
    }
    pub fn text(&mut self, t: &[u16]) {
        let t = &t[..t.len() & 0xFFFF];
        self.0.extend((t.len() as u16).to_le_bytes());
        self.0.extend(t.iter().flat_map(|u| u.to_le_bytes()));
    }
    /// A count word and that many words.
    pub fn words(&mut self, v: &[u32]) {
        self.word(v.len() as u32);
        for &w in v {
            self.word(w);
        }
    }
    /// The head 0x4F1B90 writes for every team and kingdom (and 0x4F24C0 for every
    /// thing): the definition id, the class, the GTID; the thing's own Save follows.
    pub fn record_head(&mut self, definition: &[u16], class: u32, gtid: u32) {
        self.text(definition);
        self.word(class);
        self.word(gtid);
    }
    /// GThing's part of a thing's Save, what `ThingState::decode_prefix` reads: the
    /// version, the name, +1C, the position and facing, the flags, and the extra word
    /// of version 1.
    pub fn thing(&mut self, t: &ThingState) {
        self.word(t.version);
        self.text(&t.name_utf16);
        self.word(t.word_1c);
        for &w in t.position_bits.iter().chain(&t.facing_bits) {
            self.word(w);
        }
        self.word(t.serialized_flags);
        if let Some(w) = t.legacy_version_one_word {
            self.word(w);
        }
    }
}

/// The class word of a TEAMS record.
pub const TEAM_CLASS: u32 = 5;

/// A team as a saved game holds it: what `aa_mapworld`'s TEAMS reader keeps, and
/// the display text 0x49AD70 writes after a non-empty key in a saved game (the
/// reader passes over it).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedTeam {
    pub record: TeamRecord,
    pub display_text: Option<Vec<u16>>,
}

/// The `TEAMS` chunk: the count +170, then for each team a presence byte and, when
/// it is set, 0x4F1B90's record (head, GThing, then the team's version, slot, key
/// (and text), the lists +4C and +58 and, from version 1, the text +64).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TeamsChunk {
    pub slots: Vec<(u8, Option<SavedTeam>)>,
}

impl TeamsChunk {
    /// A saved game's TEAMS, through `aa_mapworld`'s reader; the display texts are
    /// read where the writer puts them.
    pub fn decode(chunk: &Chunk) -> Option<Self> {
        let teams = Teams::decode_stream(chunk, true).ok()?;
        let mut slots = Vec::new();
        for slot in teams.slots {
            let team = match slot.record {
                None => None,
                Some(record) => {
                    let display_text = if record.display_key_utf16.is_empty() {
                        None
                    } else {
                        let mut head = Out::default();
                        Self::put_head(&mut head, &record);
                        let at = record.source_span.offset + head.0.len();
                        let n = usize::from(u16::from_le_bytes([*chunk.bytes.get(at)?, *chunk.bytes.get(at + 1)?]));
                        let units = chunk.bytes.get(at + 2..at + 2 + n * 2)?;
                        Some(units.chunks_exact(2).map(|u| u16::from_le_bytes([u[0], u[1]])).collect())
                    };
                    Some(SavedTeam { record, display_text })
                }
            };
            slots.push((slot.source_presence_byte, team));
        }
        Some(Self { slots })
    }

    /// The record up to its key.
    fn put_head(out: &mut Out, r: &TeamRecord) {
        out.record_head(&r.definition_id_utf16, TEAM_CLASS, r.serialized_id);
        out.thing(&r.thing);
        out.word(r.version);
        out.word(r.slot_index);
        out.text(&r.display_key_utf16);
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Out::default();
        out.word(self.slots.len() as u32);
        for (presence, team) in &self.slots {
            out.byte(*presence);
            let Some(SavedTeam { record: r, display_text }) = team else { continue };
            Self::put_head(&mut out, r);
            if !r.display_key_utf16.is_empty() {
                out.text(display_text.as_deref().unwrap_or_default());
            }
            out.words(&r.words_4c);
            out.words(&r.words_58);
            if let Some(t) = &r.string_64_utf16 {
                out.text(t);
            }
        }
        out.0
    }

    /// Update each saved team's member kingdom handle list (`words_4c`) from `world`
    /// when membership changed since load, preserving untouched bytes verbatim.
    pub fn of_world(&self, world: &crate::world::World) -> Self {
        let mut out = self.clone();
        for (team_idx, (_, team)) in out.slots.iter_mut().enumerate() {
            let Some(saved) = team.as_mut() else { continue };
            let live_members: Vec<u32> = world
                .kingdoms
                .iter()
                .filter(|k| !k.independent && k.team == team_idx as u32)
                .filter_map(|k| {
                    world
                        .ids
                        .kingdom_slot(k.id)
                        .and_then(|slot| world.map.slots.get(slot))
                        .and_then(|s| s.serialized_id)
                })
                .collect();
            if !live_members.is_empty() && live_members != saved.record.words_4c {
                saved.record.words_4c = live_members;
            }
        }
        out
    }

    /// Synthesize a valid native `TEAMS` chunk from `world.kingdoms` when no base
    /// `TEAMS` chunk is available (e.g., [`save_rsg_minimal`]).
    pub fn from_world(world: &crate::world::World) -> Self {
        let max_team = world
            .kingdoms
            .iter()
            .filter(|k| !k.independent)
            .map(|k| k.team as usize)
            .max();
        let Some(max_team) = max_team else {
            return Self { slots: Vec::new() };
        };
        let mut slots = Vec::with_capacity(max_team + 1);
        for t in 0..=max_team {
            let team_name = world
                .map
                .teams
                .get(t)
                .cloned()
                .unwrap_or_else(|| format!("team_{t}"));
            let serialized_id = world.map.team_ids.get(t).copied().unwrap_or(0);
            let members: Vec<u32> = world
                .kingdoms
                .iter()
                .filter(|k| !k.independent && k.team == t as u32)
                .filter_map(|k| {
                    world
                        .ids
                        .kingdom_slot(k.id)
                        .and_then(|slot| world.map.slots.get(slot))
                        .and_then(|s| s.serialized_id)
                })
                .collect();
            let record = TeamRecord {
                source_span: ByteSpan { offset: 0, length: 0 },
                definition_id_utf16: units("template_team"),
                serialized_id,
                thing: ThingState {
                    version: 2,
                    name_utf16: units(&team_name),
                    word_1c: 0,
                    position_bits: [0; 3],
                    facing_bits: [0, 0x3f80_0000, 0],
                    serialized_flags: 0,
                    legacy_version_one_word: None,
                },
                version: 1,
                slot_index: t as u32,
                display_key_utf16: Vec::new(),
                words_4c: members,
                words_58: Vec::new(),
                string_64_utf16: Some(Vec::new()),
            };
            slots.push((1u8, Some(SavedTeam { record, display_text: None })));
        }
        Self { slots }
    }
}

/// Native `HEIGHT_MAP` and `MOUNTAIN_HEIGHT_MAP` chunk (0x551E60): version 1,
/// minimum/maximum/default bits, resolution shift, sample count, `sample_count`
/// f32 height words, `sample_count` u8 water-area flags, and any trailing byte(s)
/// (`GWorld+275` on `MOUNTAIN_HEIGHT_MAP`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeightMapChunk {
    pub version: u32,
    pub minimum_bits: u32,
    pub maximum_bits: u32,
    pub default_bits: u32,
    pub resolution_bits: u32,
    pub heights: Vec<u32>,
    pub sample_flags: Vec<u8>,
    pub trailing: Vec<u8>,
}

impl HeightMapChunk {
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < 24 {
            return None;
        }
        let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().ok().unwrap());
        let version = word(0);
        if version != 1 {
            return None;
        }
        let minimum_bits = word(4);
        let maximum_bits = word(8);
        let default_bits = word(12);
        let resolution_bits = word(16);
        let count = word(20) as usize;
        let flags_at = 24usize.checked_add(count.checked_mul(4)?)?;
        let end = flags_at.checked_add(count)?;
        if end > bytes.len() {
            return None;
        }
        let mut heights = Vec::with_capacity(count);
        for at in (24..flags_at).step_by(4) {
            heights.push(word(at));
        }
        let sample_flags = bytes[flags_at..end].to_vec();
        let trailing = bytes[end..].to_vec();
        Some(Self {
            version,
            minimum_bits,
            maximum_bits,
            default_bits,
            resolution_bits,
            heights,
            sample_flags,
            trailing,
        })
    }

    pub fn encode(&self) -> Option<Vec<u8>> {
        if self.heights.len() != self.sample_flags.len() {
            return None;
        }
        let mut out = Out(Vec::with_capacity(24 + self.heights.len() * 5 + self.trailing.len()));
        out.word(self.version);
        out.word(self.minimum_bits);
        out.word(self.maximum_bits);
        out.word(self.default_bits);
        out.word(self.resolution_bits);
        out.word(self.heights.len() as u32);
        for &h in &self.heights {
            out.word(h);
        }
        out.0.extend_from_slice(&self.sample_flags);
        out.0.extend_from_slice(&self.trailing);
        Some(out.0)
    }

    /// Capture live `HEIGHT_MAP` (`mountain == false`) or `MOUNTAIN_HEIGHT_MAP`
    /// (`mountain == true`) from `world.map`, preserving metadata/flags/trailing bytes
    /// from `base` when available.
    pub fn of_world(world: &crate::world::World, base: Option<&Self>, mountain: bool) -> Self {
        if let Some(native) = world.map.native_terrain.as_deref() {
            let src = if mountain { &native.overlay } else { &native.base };
            if let Some(b) = base {
                let mut out = b.clone();
                if src.len() == out.heights.len() {
                    for (dst, &val) in out.heights.iter_mut().zip(src.iter()) {
                        let bits = val.to_bits();
                        if *dst != bits {
                            *dst = bits;
                        }
                    }
                }
                if !mountain && native.areas.len() == out.sample_flags.len() && !native.areas.is_empty() {
                    out.sample_flags.clone_from(&native.areas);
                }
                return out;
            }
            let sample_flags = if !mountain && native.areas.len() == src.len() {
                native.areas.clone()
            } else {
                vec![0u8; src.len()]
            };
            return Self {
                version: 1,
                minimum_bits: native.limits[0].to_bits(),
                maximum_bits: native.limits[1].to_bits(),
                default_bits: 0,
                resolution_bits: native.shift.max(1),
                heights: src.iter().map(|v| v.to_bits()).collect(),
                sample_flags,
                trailing: if mountain { vec![0] } else { Vec::new() },
            };
        }
        if let Some(b) = base {
            return b.clone();
        }
        let count = ((world.map.width + 1) * (world.map.height + 1)) as usize;
        let heights: Vec<u32> = if !mountain && world.map.heights.len() == count {
            world.map.heights.iter().map(|v| v.to_bits()).collect()
        } else {
            vec![0u32; count]
        };
        let res = ((world.map.cell_size.max(1.0) as u32).trailing_zeros()).clamp(1, 30);
        Self {
            version: 1,
            minimum_bits: (-100.0f32).to_bits(),
            maximum_bits: 100.0f32.to_bits(),
            default_bits: 0,
            resolution_bits: res,
            heights,
            sample_flags: vec![0u8; count],
            trailing: if mountain { vec![0] } else { Vec::new() },
        }
    }
}

/// Native `TERRAIN` chunk (v6/v7): resolution, biome, palette, tile records (with
/// per-tile `explored_mask` at bytes `2..4` on v7), and trailing topology/auxiliary bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerrainChunkWriter {
    pub version: u32,
    pub resolution_bits: u32,
    pub biome_utf16: Vec<u16>,
    pub palette_utf16: Vec<Vec<u16>>,
    pub tile_count: u32,
    pub serialized_stride: u32,
    pub serialized_tile_bytes: Vec<u8>,
    pub pending_auxiliary_bytes: Vec<u8>,
}

impl TerrainChunkWriter {
    pub fn decode(chunk: &Chunk) -> Option<Self> {
        let t = TerrainChunk::decode(chunk).ok()?;
        Some(Self {
            version: t.version,
            resolution_bits: t.resolution_bits,
            biome_utf16: t.biome_utf16,
            palette_utf16: t.palette_utf16,
            tile_count: t.tiles.len() as u32,
            serialized_stride: t.serialized_stride,
            serialized_tile_bytes: t.serialized_tile_bytes,
            pending_auxiliary_bytes: t.pending_auxiliary_bytes,
        })
    }

    pub fn encode(&self) -> Option<Vec<u8>> {
        let expected = (self.tile_count as usize).checked_mul(self.serialized_stride as usize)?;
        if self.serialized_tile_bytes.len() != expected {
            return None;
        }
        let mut out = Out::default();
        out.word(self.version);
        out.word(self.resolution_bits);
        out.text(&self.biome_utf16);
        out.word(self.palette_utf16.len() as u32);
        for p in &self.palette_utf16 {
            out.text(p);
        }
        out.word(self.tile_count);
        out.word(self.serialized_stride);
        out.0.extend_from_slice(&self.serialized_tile_bytes);
        out.0.extend_from_slice(&self.pending_auxiliary_bytes);
        Some(out.0)
    }

    /// Update v7 per-tile `explored_mask` (`bytes[2..4]`) from `world.fog.engine`
    /// while preserving terrain variation ids, flags, and auxiliary topology verbatim.
    pub fn of_world(&self, world: &crate::world::World) -> Self {
        let mut out = self.clone();
        if out.version == 7
            && out.serialized_stride == 8
            && let Some(e) = crate::fog::engine(world)
            && e.map.tiles.len() == out.tile_count as usize
        {
            for (tile_bytes, tile) in out.serialized_tile_bytes.chunks_exact_mut(8).zip(e.map.tiles.iter()) {
                let explored = (tile.fog & 0xFFFF) as u16;
                let le = explored.to_le_bytes();
                tile_bytes[2] = le[0];
                tile_bytes[3] = le[1];
            }
        }
        out
    }

    /// Synthesize a valid v7 `TERRAIN` chunk from `world.map` and `world.fog`.
    pub fn from_world(world: &crate::world::World) -> Self {
        let count = (world.map.width * world.map.height) as usize;
        let res = ((world.map.cell_size.max(1.0) as u32).trailing_zeros()).clamp(0, 30);
        let palette_utf16: Vec<Vec<u16>> = if world.map.variations.is_empty() {
            vec![units("default")]
        } else {
            world.map.variations.iter().map(|v| units(v)).collect()
        };
        let mut tile_bytes = vec![0u8; count * 8];
        for i in 0..count {
            let var = world.map.cell_variation.get(i).copied().unwrap_or(0).min((palette_utf16.len().saturating_sub(1)) as u16);
            let var_le = var.to_le_bytes();
            tile_bytes[i * 8] = var_le[0];
            tile_bytes[i * 8 + 1] = var_le[1];
            if let Some(e) = crate::fog::engine(world)
                && let Some(t) = e.map.tiles.get(i)
            {
                let exp = ((t.fog & 0xFFFF) as u16).to_le_bytes();
                tile_bytes[i * 8 + 2] = exp[0];
                tile_bytes[i * 8 + 3] = exp[1];
            }
        }
        Self {
            version: 7,
            resolution_bits: res,
            biome_utf16: units(&world.map.biome),
            palette_utf16,
            tile_count: count as u32,
            serialized_stride: 8,
            serialized_tile_bytes: tile_bytes,
            pending_auxiliary_bytes: Vec::new(),
        }
    }
}

/// One entry of the `OBJECTIVES` chunk (`502FC0` in a saved-game stream).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedObjective {
    pub version: u32,
    pub name: Vec<u16>,
    pub display_key: Vec<u16>,
    pub display_text: Option<Vec<u16>>,
    pub flag_10: u8,
}

/// Native `OBJECTIVES` chunk (`4FCB3B`): count, saved-stream objective records, and
/// trailing `GWorld+25C` word.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ObjectivesChunk {
    pub entries: Vec<SavedObjective>,
    pub word_25c: u32,
}

impl ObjectivesChunk {
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let mut at = 0usize;
        let take = |at: &mut usize, n: usize| -> Option<&[u8]> {
            let end = at.checked_add(n)?;
            let slice = bytes.get(*at..end)?;
            *at = end;
            Some(slice)
        };
        let word = |at: &mut usize| -> Option<u32> {
            Some(u32::from_le_bytes(take(at, 4)?.try_into().ok()?))
        };
        let text = |at: &mut usize| -> Option<Vec<u16>> {
            let n = u16::from_le_bytes(take(at, 2)?.try_into().ok()?) as usize;
            let raw = take(at, n.checked_mul(2)?)?;
            Some(raw.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect())
        };
        let count = word(&mut at)? as i32;
        if count < 0 {
            return None;
        }
        let mut entries = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let version = word(&mut at)?;
            if version != 0 {
                return None;
            }
            let name = text(&mut at)?;
            let display_key = text(&mut at)?;
            let display_text = if display_key.is_empty() { None } else { Some(text(&mut at)?) };
            let flag_10 = take(&mut at, 1)?[0];
            entries.push(SavedObjective { version, name, display_key, display_text, flag_10 });
        }
        let word_25c = word(&mut at)?;
        (at == bytes.len()).then_some(Self { entries, word_25c })
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Out::default();
        out.word(self.entries.len() as u32);
        for e in &self.entries {
            out.word(e.version);
            out.text(&e.name);
            out.text(&e.display_key);
            if !e.display_key.is_empty() {
                out.text(e.display_text.as_deref().unwrap_or_default());
            }
            out.byte(e.flag_10);
        }
        out.word(self.word_25c);
        out.0
    }

    /// Preserve `base` objectives and merge any live objectives from `crate::triggers::objectives`.
    pub fn of_world(world: &crate::world::World, base: Option<&Self>) -> Self {
        let mut out = base.cloned().unwrap_or_default();
        for k in &world.kingdoms {
            for obj in crate::triggers::objectives(world, k.id) {
                let name = units(&obj.key);
                if !out.entries.iter().any(|e| e.name == name) {
                    let display_key = units(&obj.key);
                    let display_text = (!display_key.is_empty()).then(|| units(&obj.text));
                    out.entries.push(SavedObjective {
                        version: 0,
                        name,
                        display_key,
                        display_text,
                        flag_10: u8::from(obj.primary),
                    });
                }
            }
        }
        out
    }
}

/// Native `TRIGGERS` chunk (`54D3D0` / `54C830`): version 4 or 5 trigger manager,
/// validated through `aa_triggers::decode::SavedManager::decode`, lossless across
/// decode/encode, and updated from live `crate::triggers::trigger_states`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TriggersChunk {
    pub manager: aa_triggers::decode::SavedManager,
    raw: Vec<u8>,
}

impl TriggersChunk {
    pub fn empty() -> Self {
        let manager = aa_triggers::decode::SavedManager {
            next_id: 0,
            triggers: Vec::new(),
            variables: Vec::new(),
            strings: Vec::new(),
        };
        let raw = Self::encode_v5(&manager);
        Self { manager, raw }
    }

    pub fn from_manager(manager: aa_triggers::decode::SavedManager) -> Self {
        let raw = Self::encode_v5(&manager);
        let decoded = Self::decode(&raw).unwrap_or(Self { manager, raw: raw.clone() });
        decoded
    }

    fn encode_v5(m: &aa_triggers::decode::SavedManager) -> Vec<u8> {
        use aa_triggers::decode::{Element, Value};
        fn put_elements(out: &mut Out, list: &[Element]) {
            out.word(list.len() as u32);
            for e in list {
                out.word(3);
                out.text(&units(&e.name));
                out.word(e.word_10);
                out.word(e.parameters.len() as u32);
                for p in &e.parameters {
                    out.word(4);
                    out.text(&units(&p.argument));
                    out.text(&units(&p.item));
                    out.byte(p.flag);
                    match &p.value {
                        Value::Empty => {}
                        Value::Word(w) => out.word(*w),
                        Value::Position(pos) => pos.iter().for_each(|&w| out.word(w)),
                        Value::Text(t) => out.text(t),
                        Value::Localized { key, inline } => {
                            out.text(key);
                            if !key.is_empty() {
                                out.text(inline.as_deref().unwrap_or_default());
                            }
                        }
                    }
                }
            }
        }
        let mut out = Out::default();
        out.word(5);
        out.word(m.next_id);
        out.word(m.triggers.len() as u32);
        for t in &m.triggers {
            out.word(4);
            out.word(t.id);
            out.word(t.mode);
            out.byte(t.enabled);
            out.byte(t.repeat);
            out.word(t.activation_bits);
            out.text(&t.name);
            out.text(&t.description);
            out.word(t.word_2c);
            put_elements(&mut out, &t.events);
            put_elements(&mut out, &t.conditions);
            put_elements(&mut out, &t.actions);
        }
        out.word(m.variables.len() as u32);
        for v in &m.variables {
            out.text(&v.name);
            out.word(v.bits);
        }
        out.word(m.strings.len() as u32);
        for s in &m.strings {
            out.text(s);
        }
        out.0
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let manager = aa_triggers::decode::SavedManager::decode(
            bytes,
            aa_triggers::decode::Localization::Inline,
            1 << 30,
        )
        .ok()?;
        Some(Self { manager, raw: bytes.to_vec() })
    }

    pub fn encode(&self) -> Vec<u8> {
        self.raw.clone()
    }

    /// Update each trigger's `enabled` byte (`Trigger +12` inside its span) from live
    /// `crate::triggers::trigger_states(world)` while preserving all untouched bytes.
    pub fn of_world(&self, world: &crate::world::World) -> Self {
        let mut out = self.clone();
        let live = crate::triggers::trigger_states(world);
        if live.is_empty() {
            return out;
        }
        for (id, _, enabled) in live {
            if let Some(t) = out.manager.triggers.iter_mut().find(|t| t.id == id) {
                let flag = u8::from(enabled);
                if (t.enabled != 0) != enabled {
                    t.enabled = flag;
                    let enabled_at = t.source.offset + 12;
                    if let Some(slot) = out.raw.get_mut(enabled_at) {
                        *slot = flag;
                    }
                }
            }
        }
        out
    }
}

/// One entry of the native `DENIZEN_GROUPS` chunk (`0x56A2A0`, deployed aircraft/denizen
/// mission groups linked from `AircraftComponent` +0xA8/+0xAC).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedDenizenGroup {
    pub id: u32,
    pub version: u32,
    pub members: Vec<u32>,
    pub offset_bits: [u32; 3],
    pub mode: u32,
    pub base_gtid: u32,
    pub linked_group: u32,
    pub word_2c: u32,
    pub word_30: u32,
}

/// Native `DENIZEN_GROUPS` chunk (`0x56A2A0`): leading count word followed by group records
/// until EOF (native saves append linked escort groups after the primary `header_count`
/// entries, so `groups.len() >= header_count`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DenizenGroupsChunk {
    pub header_count: u32,
    pub groups: Vec<SavedDenizenGroup>,
}

impl DenizenGroupsChunk {
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let mut at = 0usize;
        let word = |at: &mut usize| -> Option<u32> {
            let end = at.checked_add(4)?;
            let w = u32::from_le_bytes(bytes.get(*at..end)?.try_into().ok()?);
            *at = end;
            Some(w)
        };
        let header_count = word(&mut at)?;
        let mut groups = Vec::new();
        while at < bytes.len() {
            let id = word(&mut at)?;
            let version = word(&mut at)?;
            if version != 2 {
                return None;
            }
            let member_count = word(&mut at)? as usize;
            let mut members = Vec::with_capacity(member_count.min(256));
            for _ in 0..member_count {
                members.push(word(&mut at)?);
            }
            let offset_bits = [word(&mut at)?, word(&mut at)?, word(&mut at)?];
            let mode = word(&mut at)?;
            let base_gtid = word(&mut at)?;
            let linked_group = word(&mut at)?;
            let word_2c = word(&mut at)?;
            let word_30 = word(&mut at)?;
            groups.push(SavedDenizenGroup {
                id,
                version,
                members,
                offset_bits,
                mode,
                base_gtid,
                linked_group,
                word_2c,
                word_30,
            });
        }
        (at == bytes.len() && groups.len() >= header_count as usize).then_some(Self { header_count, groups })
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Out::default();
        out.word(self.header_count);
        for g in &self.groups {
            out.word(g.id);
            out.word(g.version);
            out.words(&g.members);
            g.offset_bits.iter().for_each(|&w| out.word(w));
            out.word(g.mode);
            out.word(g.base_gtid);
            out.word(g.linked_group);
            out.word(g.word_2c);
            out.word(g.word_30);
        }
        out.0
    }

    /// Encode all live denizen groups (`world.books.groups`) into the native `DENIZEN_GROUPS` chunk.
    pub fn of_world(world: &crate::world::World) -> Self {
        let mut groups = Vec::with_capacity(world.books.groups.len());
        for m in world.books.groups.values() {
            let members: Vec<u32> = m
                .members
                .iter()
                .filter_map(|&a| world.ids.actor(a).map(|g| g.raw()))
                .collect();
            let base_gtid = world.ids.actor(m.base).map_or(0, |g| g.raw());
            groups.push(SavedDenizenGroup {
                id: m.id,
                version: 2,
                members,
                offset_bits: m.offset.map(f32::to_bits),
                mode: m.mode,
                base_gtid,
                linked_group: m.escort.unwrap_or(0),
                word_2c: 0,
                word_30: u32::MAX,
            });
        }
        Self { header_count: groups.len() as u32, groups }
    }
}

/// Native `SUN` chunk (`4EDBD0`, 134 bytes at version 2): sun direction, current and
/// target diffuse/ambient/specular colors, dimmer transition, and version >= 1 tail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SunChunk {
    pub version: u32,
    pub updatable_version: u32,
    pub saved_updatable: Option<i32>,
    pub direction: [u32; 3],
    pub current_colors: [[u32; 3]; 3],
    pub target_colors: [[u32; 3]; 3],
    pub color_duration: u32,
    pub current_dimmer: u32,
    pub target_dimmer: u32,
    pub dimmer_duration: u32,
    pub start_time: u32,
    pub v1_tail: Option<(u8, u32, u32, u8, u32, u32)>,
}

impl Default for SunChunk {
    fn default() -> Self {
        Self {
            version: 2,
            updatable_version: 1,
            saved_updatable: None,
            direction: [0, 0, 0x3f80_0000],
            current_colors: [[0; 3]; 3],
            target_colors: [[0; 3]; 3],
            color_duration: 0,
            current_dimmer: 0,
            target_dimmer: 0,
            dimmer_duration: 0,
            start_time: 0xbf80_0000,
            v1_tail: Some((0, 0, 0, 0, 0, 0)),
        }
    }
}

impl SunChunk {
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let mut at = 0usize;
        let word = |at: &mut usize| -> Option<u32> {
            let end = at.checked_add(4)?;
            let w = u32::from_le_bytes(bytes.get(*at..end)?.try_into().ok()?);
            *at = end;
            Some(w)
        };
        let byte = |at: &mut usize| -> Option<u8> {
            let b = *bytes.get(*at)?;
            *at += 1;
            Some(b)
        };
        let triple = |at: &mut usize| -> Option<[u32; 3]> {
            Some([word(at)?, word(at)?, word(at)?])
        };
        let version = word(&mut at)?;
        if version > 2 {
            return None;
        }
        let updatable_version = word(&mut at)?;
        if updatable_version > 1 {
            return None;
        }
        let saved_updatable = if updatable_version >= 1 {
            let id = word(&mut at)? as i32;
            (id >= 0).then_some(id)
        } else {
            None
        };
        let direction = triple(&mut at)?;
        let current_colors = [triple(&mut at)?, triple(&mut at)?, triple(&mut at)?];
        let target_colors = [triple(&mut at)?, triple(&mut at)?, triple(&mut at)?];
        let color_duration = word(&mut at)?;
        let current_dimmer = word(&mut at)?;
        let target_dimmer = word(&mut at)?;
        let dimmer_duration = word(&mut at)?;
        let start_time = word(&mut at)?;
        let v1_tail = if version >= 1 {
            Some((
                byte(&mut at)?,
                word(&mut at)?,
                word(&mut at)?,
                byte(&mut at)?,
                word(&mut at)?,
                word(&mut at)?,
            ))
        } else {
            None
        };
        (at == bytes.len()).then_some(Self {
            version,
            updatable_version,
            saved_updatable,
            direction,
            current_colors,
            target_colors,
            color_duration,
            current_dimmer,
            target_dimmer,
            dimmer_duration,
            start_time,
            v1_tail,
        })
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Out::default();
        out.word(self.version);
        out.word(self.updatable_version);
        if self.updatable_version >= 1 {
            out.word(self.saved_updatable.unwrap_or(-1) as u32);
        }
        self.direction.iter().for_each(|&w| out.word(w));
        for c in &self.current_colors {
            c.iter().for_each(|&w| out.word(w));
        }
        for c in &self.target_colors {
            c.iter().for_each(|&w| out.word(w));
        }
        out.word(self.color_duration);
        out.word(self.current_dimmer);
        out.word(self.target_dimmer);
        out.word(self.dimmer_duration);
        out.word(self.start_time);
        if self.version >= 1
            && let Some((b70, w74, w78, b7c, w80, w84)) = self.v1_tail
        {
            out.byte(b70);
            out.word(w74);
            out.word(w78);
            out.byte(b7c);
            out.word(w80);
            out.word(w84);
        }
        out.0
    }

    /// Update sun colors and dimmer from live `crate::triggers::sun(world)` when
    /// changed, keeping untouched bytes identical to `base`.
    pub fn of_world(world: &crate::world::World, base: Option<&Self>) -> Self {
        let mut out = base.cloned().unwrap_or_default();
        if let Some((colors, dimmer)) = crate::triggers::sun(world) {
            let live_colors = colors.map(|row| row.map(f32::to_bits));
            let live_dimmer = dimmer.to_bits();
            if out.current_colors != live_colors {
                out.current_colors = live_colors;
                out.target_colors = live_colors;
                out.color_duration = 0;
            }
            if out.current_dimmer != live_dimmer {
                out.current_dimmer = live_dimmer;
                out.target_dimmer = live_dimmer;
                out.dimmer_duration = 0;
            }
        }
        out
    }
}

/// The class word of a KINGDOMS record.
pub const KINGDOM_CLASS: u32 = 4;

impl Out {
    fn counted<T>(&mut self, list: &CountedList<T>, mut each: impl FnMut(&mut Self, &T)) {
        self.word(list.serialized_count);
        for v in &list.values {
            each(self, v);
        }
    }
    fn reference_word(&mut self, r: &ReferenceWord) {
        self.text(&r.reference_utf16);
        self.word(r.word);
    }
    fn some_word(&mut self, w: Option<u32>) {
        if let Some(w) = w {
            self.word(w);
        }
    }
    fn some_text(&mut self, t: &Option<Vec<u16>>) {
        if let Some(t) = t {
            self.text(t);
        }
    }

    /// GObject's part (the kingdom's, from world version 19): version, scale and the
    /// words its version adds.
    pub fn object(&mut self, o: &ObjectState) {
        self.word(o.version);
        self.word(o.scale_multiplier_bits);
        self.some_word(o.variant_index.map(|v| v as u32));
        self.some_word(o.associated_object_id);
        if let Some(w) = o.legacy_word {
            self.0.extend(w.to_le_bytes());
        }
        self.some_word(o.nested_count);
    }

    pub fn updatable(&mut self, u: &UpdatablePayload) {
        self.word(u.version);
        self.some_word(u.serialized_id.map(|v| v as u32));
    }

    /// GActor's Save as `ActorPayload` reads it, with the Properties component the
    /// only saved one (slot 6; the reader refuses any other).
    pub fn actor(&mut self, a: &ActorPayload) -> Option<()> {
        let (p, t) = (&a.prefix, &a.tail);
        self.word(p.version);
        self.word(p.owner_handle);
        self.word(p.state_low);
        self.some_word(p.state_high);
        self.word(t.default_components_mask);
        self.word(t.saved_components_mask);
        if t.saved_components_mask & !(1 << 6) != 0 {
            return None;
        }
        if t.saved_components_mask & (1 << 6) != 0 {
            let props = t.properties.as_ref()?;
            self.updatable(&props.updatable);
            self.word(props.version);
            self.words(&props.property_classes);
        }
        self.actor_tail_end(t);
        Some(())
    }

    /// GActor's Save after its components, what `ActorTail` reads after them: the
    /// current component, +158, the words and texts its version adds, the four lists
    /// and +174.
    pub fn actor_tail_end(&mut self, t: &ActorTail) {
        self.word(t.current_component as u32);
        self.some_word(t.word_158);
        self.some_word(t.legacy_word_15c);
        if let Some(s) = &t.word_160_source {
            self.byte(s.presence);
            self.some_text(&s.utf16);
        }
        if let Some(w) = &t.word_164 {
            self.byte(w.presence);
            self.some_word(w.value);
        }
        self.some_text(&t.localized_name_key_utf16);
        self.some_text(&t.localized_name_text_utf16);
        self.some_word(t.word_168);
        self.some_word(t.word_16c);
        self.some_word(t.word_170);
        if let Some(l) = &t.lists {
            for list in [&l.list_118, &l.list_120, &l.list_128] {
                self.counted(list, |o, v| o.word(v[0]));
            }
            self.counted(&l.list_130, |o, v| v.iter().for_each(|&w| o.word(w)));
        }
        self.some_word(t.word_174);
    }

    fn recruitment(&mut self, r: &Recruitment) {
        self.word(r.version);
        self.word(r.serialized_count);
        for item in &r.items {
            self.word(u32::from(matches!(item.state, ItemState::Group { .. })));
            self.word(item.base.version);
            self.text(&item.base.property_id);
            self.byte(item.base.enabled);
            match &item.state {
                ItemState::Group { version, word_0c } => {
                    self.word(*version);
                    self.word(*word_0c);
                }
                ItemState::Single(s) => {
                    self.word(s.version);
                    self.word(s.word_0c);
                    if s.version > 0 {
                        self.word(s.word_10);
                    }
                    self.word(s.word_14);
                    if let Some(b) = s.legacy_v0_byte {
                        self.byte(b);
                    }
                    self.word(s.word_1c);
                    if s.version >= 2 {
                        self.word(s.word_18);
                    }
                }
            }
        }
        self.some_word(r.word_24);
    }

    fn ability(&mut self, a: &AbilityState) {
        self.word(a.version);
        self.word(a.word_0c);
        self.word(a.word_10);
        self.word(a.word_14);
        self.byte(a.byte_18);
        if let Some(w) = &a.words {
            self.counted(w, |o, &v| o.word(v));
        }
    }

    fn commander(&mut self, c: &Commander) {
        if let Some(p) = c.presence {
            self.byte(p);
        }
        self.some_text(&c.reference_utf16);
        if let Some(s) = &c.state {
            self.word(s.version);
            self.word(s.word_0c);
            self.counted(&s.abilities, Self::ability);
        }
    }

    fn property(&mut self, p: &PropertyState) {
        self.word(p.version);
        self.word(p.word_04);
        self.some_word(p.word_08);
        self.text(&p.reference_utf16);
        if let Some(b) = p.byte_10 {
            self.byte(b);
        }
        self.some_word(p.word_14);
    }

    fn strategic(&mut self, s: &StrategicState) {
        self.word(s.version);
        s.words.iter().for_each(|&w| self.word(w));
    }

    /// The kingdom's own Save, what `KingdomPayload` reads (`saved`: the display text
    /// follows a non-empty key).
    pub fn kingdom(&mut self, k: &KingdomPayload) {
        self.word(k.version);
        self.word(k.word_188);
        self.word(k.word_18c);
        self.word(k.word_190);
        self.text(&k.display_key_utf16);
        self.some_text(&k.display_text_utf16);
        self.text(&k.color_reference_utf16);
        self.counted(&k.words_1d0, |o, &v| o.word(v));
        self.counted(&k.resources_1c4, Self::reference_word);
        self.some_word(k.team_handle);
        if let Some(l) = &k.words_1dc {
            self.counted(l, |o, &v| o.word(v));
        }
        if let Some(b) = k.byte_23a {
            self.byte(b);
        }
        if let Some(r) = &k.recruitment {
            self.recruitment(r);
        }
        if let Some(c) = &k.commander {
            self.commander(c);
        }
        self.some_text(&k.nation_reference_utf16);
        if let Some(l) = &k.named_words {
            self.counted(l, Self::reference_word);
        }
        self.some_word(k.word_19c);
        if let Some(l) = &k.references_24c {
            self.counted(l, |o, t| o.text(t));
        }
        if let Some(l) = &k.properties {
            self.counted(l, Self::property);
        }
        if let Some(b) = k.bytes_23b_23c {
            self.0.extend(b);
        }
        self.some_text(&k.string_240_utf16);
        self.some_text(&k.string_348_utf16);
        if let Some(ai) = &k.ai {
            if let Some(t) = &ai.tactical {
                self.word(t.version);
                for g in &t.definition_groups {
                    self.counted(g, Self::reference_word);
                }
                for g in &t.handle_groups {
                    self.counted(g, |o, v| v.iter().for_each(|&w| o.word(w)));
                }
            }
            if k.version > 10 {
                self.strategic(&ai.strategic);
            }
            self.counted(&ai.entries, |o, e| {
                o.word(e.version);
                o.strategic(&e.state);
                e.words_10c.iter().for_each(|&w| o.word(w));
            });
            if k.version <= 10 {
                self.strategic(&ai.strategic);
            }
            self.word(ai.word_334);
        }
        if let Some(n) = k.named_states_count {
            self.word(n);
            for s in &k.named_states {
                self.word(s.version);
                self.text(&s.name_utf16);
                self.text(&s.text_utf16);
                self.words(&s.members);
                self.byte(s.byte_18);
                self.word(s.word_1c);
            }
        }
        if let Some(l) = &k.references_35c {
            self.counted(l, Self::reference_word);
        }
        if let Some(l) = &k.words_36c {
            self.counted(l, |o, &v| o.word(v));
        }
        for b in [k.byte_238, k.byte_239, k.byte_314].into_iter().flatten() {
            self.byte(b);
        }
        if let Some(l) = &k.resources_258 {
            self.counted(l, Self::reference_word);
        }
    }
}

/// The `KINGDOMS` chunk: the word +158 (the major kingdoms), the count +14C, then for
/// each kingdom a presence byte and, when it is set, 0x4F1B90's record: the head,
/// GThing, from world version 19 GObject and GActor, above 21 the Updatable, then
/// the kingdom's own Save. What `aa_mapworld`'s KINGDOMS reader keeps is all of it.
#[derive(Clone, Debug)]
pub struct KingdomsChunk(pub Kingdoms);

impl KingdomsChunk {
    /// A saved game's KINGDOMS (`world_version` from its GWORLD).
    pub fn decode(chunk: &Chunk, world_version: u32) -> Option<Self> {
        Kingdoms::decode_stream(chunk, world_version, true).ok().map(Self)
    }

    /// The kingdoms of `world` as they stand, `self` the KINGDOMS of the saved game the
    /// battle was restored from (`crate::saved_world::restore`, which numbers the
    /// kingdoms as here: the majors, +190 == 0, in slot order, then the others). What
    /// `aa-play` keeps of a kingdom is written into its record, the rest is the record
    /// as loaded:
    /// - each stockpile of the list +1C4, from `KingdomBooks::stockpiled` (the restore
    ///   takes it from there);
    /// - the byte +23B stays as loaded: 0x4E6DB0 sets it to 1 at mission start and
    ///   every kingdom record of the original's saves has 1, beaten ones included;
    /// - the word +0x19C (0 playing, 1 won, 2 defeated) follows `world.kingdoms[k].defeated`
    ///   and `world.winner` when the kingdom's state changed since load;
    /// - researched technologies (kind 1..=3 properties) are updated in place while
    ///   preserving structure `TechnologyProperty` entries (kind = 0xa) and untouched
    ///   entries verbatim;
    /// - the Commander's balance +0xC and each ability's last use +10 (-FLT_MAX for
    ///   never, 0x4C8650), from `special_ops::Commander`.
    ///
    /// `Err` when the world holds what the record cannot say yet: a general the loaded
    /// record has no state for.
    pub fn of_world(&self, world: &crate::world::World) -> Result<Self, String> {
        let mut out = self.clone();
        let majors = out.0.slots.iter().filter_map(|s| s.record.as_ref()).filter(|r| r.payload.word_190 == 0).count();
        let (mut major, mut other) = (0u32, majors as u32);
        let data = world.data.clone();
        for slot in &mut out.0.slots {
            let Some(r) = slot.record.as_mut() else { continue };
            let k = if r.payload.word_190 == 0 {
                major += 1;
                major - 1
            } else {
                other += 1;
                other - 1
            };
            let name = String::from_utf16_lossy(&r.thing.name_utf16);
            let wk = world.kingdoms.get(k as usize).filter(|w| w.id == k).ok_or_else(|| format!("kingdom {name}: not in the world"))?;
            if let Some(w19c) = r.payload.word_19c.as_mut() {
                if wk.defeated {
                    *w19c = 2;
                } else if !wk.independent && world.winner.is_some_and(|w| w == wk.team) {
                    *w19c = 1;
                } else if *w19c == 1 || *w19c == 2 {
                    *w19c = 0;
                }
            }
            let books = world.books.kingdom(k);
            for res in &mut r.payload.resources_1c4.values {
                let id = String::from_utf16_lossy(&res.reference_utf16);
                if let (Some(i), Some(b)) = (data.resource_index(&id), books)
                    && let Some(v) = b.stockpiled.get(i)
                {
                    res.word = v.to_bits();
                }
            }
            // Keep kind=0xa structure TechnologyProperty entries untouched and reconcile
            // kind=1..=3 kingdom properties against `books.technologies` (skipping any
            // entry sourced solely from a live structure actor).
            let mut desired: Vec<String> = Vec::new();
            if let Some(b) = books {
                if !b.technology_sources.is_empty() {
                    for (t, src) in &b.technology_sources {
                        if src.is_none()
                            && data.property(t).is_some()
                            && !desired.iter().any(|d| d.eq_ignore_ascii_case(t))
                        {
                            desired.push(t.clone());
                        }
                    }
                } else {
                    for t in &b.technologies {
                        if data.property(t).is_some()
                            && !desired.iter().any(|d| d.eq_ignore_ascii_case(t))
                        {
                            desired.push(t.clone());
                        }
                    }
                }
            }
            let existing_saved: Vec<String> = r
                .payload
                .properties
                .iter()
                .flat_map(|l| l.values.iter())
                .filter(|p| p.word_08.is_some_and(|k| matches!(k, 1..=3)))
                .map(|p| String::from_utf16_lossy(&p.reference_utf16))
                .filter(|p| data.property(p).is_some())
                .collect();
            let same_techs = desired.len() == existing_saved.len()
                && desired.iter().all(|a| existing_saved.iter().any(|b| a.eq_ignore_ascii_case(b)))
                && existing_saved.iter().all(|b| desired.iter().any(|a| a.eq_ignore_ascii_case(b)));
            if !same_techs {
                let template = r
                    .payload
                    .properties
                    .as_ref()
                    .and_then(|l| l.values.first())
                    .map(|p| (p.version, p.byte_10, p.word_14))
                    .unwrap_or((3, Some(0), Some(0)));
                let list = r.payload.properties.get_or_insert_with(|| CountedList { serialized_count: 0, values: Vec::new() });
                list.values.retain(|p| {
                    if !p.word_08.is_some_and(|k| matches!(k, 1..=3)) {
                        return true;
                    }
                    let id = String::from_utf16_lossy(&p.reference_utf16);
                    desired.iter().any(|d| d.eq_ignore_ascii_case(&id))
                });
                for tech in &desired {
                    let present = list.values.iter().any(|p| {
                        p.word_08.is_some_and(|k| matches!(k, 1..=3))
                            && String::from_utf16_lossy(&p.reference_utf16).eq_ignore_ascii_case(tech)
                    });
                    if !present {
                        list.values.push(PropertyState {
                            version: template.0,
                            word_04: 0,
                            word_08: Some(1),
                            reference_utf16: units(tech),
                            byte_10: template.1,
                            word_14: template.2,
                        });
                    }
                }
                list.serialized_count = list.values.len() as u32;
            }
            if let Some(c) = world.special_ops.commanders.get(k as usize).filter(|c| c.general.is_some()) {
                let state = r.payload.commander.as_mut().and_then(|c| c.state.as_mut()).ok_or_else(|| format!("kingdom {name}: a general without a saved Commander"))?;
                state.word_0c = c.experience.to_bits();
                for (a, last) in state.abilities.values.iter_mut().zip(&c.last_use) {
                    a.word_10 = last.map_or((-f32::MAX).to_bits(), f32::to_bits);
                }
            }
            // Sync Kingdom +0x35C name_counts when changed since load.
            if let Some(b) = books
                && !b.name_counts.is_empty()
            {
                let mut desired_counts: Vec<(String, u32)> = b
                    .name_counts
                    .iter()
                    .filter(|(_, count)| **count > 0)
                    .filter_map(|(&def_id, &count)| {
                        data.defs.get(def_id as usize).map(|d| (d.id.clone(), count))
                    })
                    .collect();
                desired_counts.sort_by(|a, b| a.0.cmp(&b.0));
                let saved_counts_match = r.payload.references_35c.as_ref().is_some_and(|list| {
                    list.values.len() == desired_counts.len()
                        && desired_counts.iter().all(|(id, count)| {
                            list.values.iter().any(|rw| {
                                rw.word == *count
                                    && String::from_utf16_lossy(&rw.reference_utf16).eq_ignore_ascii_case(id)
                            })
                        })
                });
                if !saved_counts_match {
                    let list = r
                        .payload
                        .references_35c
                        .get_or_insert_with(|| CountedList { serialized_count: 0, values: Vec::new() });
                    // Update existing entries in place to preserve original ordering where possible.
                    for (id, count) in &desired_counts {
                        if let Some(rw) = list.values.iter_mut().find(|rw| {
                            String::from_utf16_lossy(&rw.reference_utf16).eq_ignore_ascii_case(id)
                        }) {
                            rw.word = *count;
                        } else {
                            list.values.push(ReferenceWord { reference_utf16: units(id), word: *count });
                        }
                    }
                    list.values.retain(|rw| {
                        let id = String::from_utf16_lossy(&rw.reference_utf16);
                        desired_counts.iter().any(|(d, _)| d.eq_ignore_ascii_case(&id))
                    });
                    list.serialized_count = list.values.len() as u32;
                }
            }
            // Sync GKingdom +0x32C/+0x334/+0x338/+0x340 kingdom statistics (`payload.ai`)
            // only when live values differ from the saved record (keeping untouched saves exact).
            if let Some(b) = books
                && let Some(active) = b.statistics.objects.active.as_ref()
            {
                let live_words = |prod: &[aa_economy::F32Bits], scores: &[aa_economy::F32Bits]| -> Vec<u32> {
                    let mut w = vec![0u32; 66];
                    for (i, v) in prod.iter().take(10).enumerate() {
                        w[i] = v.0;
                    }
                    for (i, v) in scores.iter().take(56).enumerate() {
                        w[10 + i] = v.0;
                    }
                    w
                };
                let target_active = live_words(&active.production, &active.scores);
                let live_snaps = &b.statistics.snapshots;
                let live_timer = b.statistics.timer;
                let ai_matches = r.payload.ai.as_ref().is_some_and(|ai| {
                    let strat_ok = ai.strategic.words.len() == 66 && ai.strategic.words == target_active;
                    let timer_ok = ai.word_334 == live_timer;
                    let snaps_ok = ai.entries.values.len() == live_snaps.len()
                        && ai.entries.values.iter().zip(live_snaps.iter()).all(|(e, s)| {
                            let mut sw = vec![0u32; 66];
                            for (i, v) in s.production.iter().take(10).enumerate() {
                                sw[i] = v.to_bits();
                            }
                            for (i, v) in s.scores.iter().take(56).enumerate() {
                                sw[10 + i] = v.to_bits();
                            }
                            let mut w10c = vec![0u32; 21];
                            for (i, v) in s.rates.iter().take(10).enumerate() {
                                w10c[i] = v.to_bits();
                            }
                            w10c[10] = s.word_134.to_bits();
                            for (i, v) in s.derived.iter().take(10).enumerate() {
                                w10c[11 + i] = v.to_bits();
                            }
                            e.state.words == sw && e.words_10c == w10c
                        });
                    strat_ok && timer_ok && snaps_ok
                });
                let has_nonzero_live = target_active.iter().any(|&w| w != 0)
                    || !live_snaps.is_empty()
                    || live_timer != 0
                    || b.statistics
                        .objects
                        .relations
                        .as_ref()
                        .is_some_and(|rel| rel.entries.iter().any(|e| !e.values.is_empty()));
                if !ai_matches && (r.payload.ai.is_some() || has_nonzero_live) {
                    let ai = r.payload.ai.get_or_insert_with(|| AiState {
                        tactical: Some(TacticalState {
                            version: 2,
                            definition_groups: vec![CountedList { serialized_count: 0, values: Vec::new() }; 5],
                            handle_groups: vec![CountedList { serialized_count: 0, values: Vec::new() }; 5],
                        }),
                        strategic: StrategicState { version: 1, words: vec![0; 66] },
                        entries: CountedList { serialized_count: 0, values: Vec::new() },
                        word_334: 0,
                    });
                    if ai.strategic.words.len() == 66 {
                        ai.strategic.words = target_active;
                    } else if ai.strategic.words.len() == 60 {
                        ai.strategic.words.copy_from_slice(&target_active[..60]);
                    }
                    ai.word_334 = live_timer;
                    let mut entries = Vec::with_capacity(live_snaps.len());
                    for s in live_snaps {
                        let mut sw = vec![0u32; 66];
                        for (i, v) in s.production.iter().take(10).enumerate() {
                            sw[i] = v.to_bits();
                        }
                        for (i, v) in s.scores.iter().take(56).enumerate() {
                            sw[10 + i] = v.to_bits();
                        }
                        let mut w10c = vec![0u32; 21];
                        for (i, v) in s.rates.iter().take(10).enumerate() {
                            w10c[i] = v.to_bits();
                        }
                        w10c[10] = s.word_134.to_bits();
                        for (i, v) in s.derived.iter().take(10).enumerate() {
                            w10c[11 + i] = v.to_bits();
                        }
                        entries.push(StrategicEntry {
                            version: 0,
                            state: StrategicState { version: 1, words: sw },
                            words_10c: w10c,
                        });
                    }
                    ai.entries = CountedList { serialized_count: entries.len() as u32, values: entries };
                    if let Some(rel) = b.statistics.objects.relations.as_ref()
                        && let Some(tactical) = ai.tactical.as_mut()
                    {
                        for (slot, dst) in tactical.definition_groups.iter_mut().enumerate() {
                            if let Some(entry) = rel.entries.get(slot) {
                                let live_vals: Vec<ReferenceWord> = entry
                                    .values
                                    .iter()
                                    .filter_map(|(&key, &val)| {
                                        let def = key.checked_sub(1)? as usize;
                                        let id = &data.defs.get(def)?.id;
                                        Some(ReferenceWord { reference_utf16: units(id), word: val.0 })
                                    })
                                    .collect();
                                let same = dst.values.len() == live_vals.len()
                                    && live_vals.iter().all(|lv| {
                                        dst.values.iter().any(|sv| {
                                            sv.word == lv.word
                                                && String::from_utf16_lossy(&sv.reference_utf16)
                                                    .eq_ignore_ascii_case(&String::from_utf16_lossy(&lv.reference_utf16))
                                        })
                                    });
                                if !same && (!live_vals.is_empty() || !dst.values.is_empty()) {
                                    dst.serialized_count = live_vals.len() as u32;
                                    dst.values = live_vals;
                                }
                            }
                        }
                        for (slot, dst) in tactical.handle_groups.iter_mut().enumerate() {
                            if let Some(entry) = rel.entries.get(5 + slot) {
                                let live_vals: Vec<[u32; 2]> = entry
                                    .values
                                    .iter()
                                    .filter_map(|(&key, &val)| {
                                        let other_k = key.checked_sub(1)?;
                                        let map_slot = world.ids.kingdom_slot(other_k)?;
                                        let gtid = world.map.slots.get(map_slot)?.serialized_id?;
                                        Some([gtid, val.0])
                                    })
                                    .collect();
                                let same = dst.values.len() == live_vals.len()
                                    && live_vals.iter().all(|lv| dst.values.contains(lv));
                                if !same && (!live_vals.is_empty() || !dst.values.is_empty()) {
                                    dst.serialized_count = live_vals.len() as u32;
                                    dst.values = live_vals;
                                }
                            }
                        }
                    }
                }
            }
        }
        Ok(out)
    }

    /// `None` for a kingdom the writer cannot write yet (a saved component other
    /// than Properties, which the reader refuses too).
    pub fn encode(&self) -> Option<Vec<u8>> {
        let k = &self.0;
        let mut out = Out::default();
        out.word(k.major_count);
        out.word(k.slots.len() as u32);
        for slot in &k.slots {
            out.byte(slot.source_presence_byte);
            let Some(r) = &slot.record else { continue };
            out.record_head(&r.definition_id_utf16, KINGDOM_CLASS, r.serialized_id);
            out.thing(&r.thing);
            if k.world_version >= 19 {
                out.object(r.object.as_ref()?);
                out.actor(r.actor.as_ref()?)?;
            }
            if k.world_version > 21 {
                out.updatable(r.updatable.as_ref()?);
            }
            out.kingdom(&r.payload);
        }
        Some(out.0)
    }
}

impl Out {
    /// A thing record as `aa_mapworld`'s inventory frames it: the head, GThing, the
    /// GObject part (classes 2, 3, 6, 7, 9 and a group), the GActor prefix, then the
    /// rest of the thing's Save, still as the saved bytes.
    pub fn placement(&mut self, p: &Placement) {
        self.record_head(&p.thing_id_utf16, p.class_code, p.serialized_id);
        self.thing(&p.thing);
        if let Some(o) = &p.object {
            self.object(o);
        }
        if let Some(a) = &p.actor {
            self.word(a.version);
            self.word(a.owner_handle);
            self.word(a.state_low);
            self.some_word(a.state_high);
        }
        self.0.extend(&p.opaque_tail);
    }
}

/// `DYNAMIC_THINGS` and `DYNAMIC_THINGS_INDEX` as 0x4F24C0 writes them: the chunk's
/// word 0 and version word (11 on the original's saves), the records one after the
/// other, then the index's word 0, the count and each record's length. Each record
/// is written back from `aa_mapworld`'s inventory frame ([`Out::placement`]); the
/// part after the GActor prefix (the components, the Mind) is still the saved
/// bytes, and a record the inventory does not frame is its saved bytes whole.
#[derive(Clone, Debug)]
pub struct ThingsChunk(pub Inventory);

impl ThingsChunk {
    pub fn decode(archive: &MapArchive) -> Option<Self> {
        Inventory::decode(archive, 1 << 30).ok().map(Self)
    }

    /// The chunk and its index.
    pub fn encode(&self) -> (Vec<u8>, Vec<u8>) {
        let mut records: Vec<(usize, Vec<u8>)> = self
            .0
            .placements
            .iter()
            .map(|p| {
                let mut out = Out::default();
                out.placement(p);
                (p.record_ordinal, out.0)
            })
            .chain(self.0.unsupported.iter().map(|u| (u.record_ordinal, u.raw.clone())))
            .collect();
        records.sort_by_key(|r| r.0);
        let (mut data, mut index) = (Out::default(), Out::default());
        data.word(0);
        data.word(self.0.data_header_word);
        index.word(0);
        index.word(records.len() as u32);
        for (_, bytes) in &records {
            index.word(bytes.len() as u32);
            data.0.extend(bytes);
        }
        (data.0, index.0)
    }
}

/// `DYNAMIC_THINGS` and its index written from a world ([`ThingsChunk::of_world`]),
/// with what was not.
#[derive(Clone, Debug, Default)]
pub struct WrittenThings {
    pub data: Vec<u8>,
    pub index: Vec<u8>,
    /// Records whose thing has left the world's GTID manager (and organization members
    /// that have), left out: 0x4F24C0 writes the live things of the manager.
    pub dropped: usize,
    /// Newly-created live actors and organizations synthesized into native records.
    pub synthesized: usize,
    /// Organizations whose tail is not written yet, by GTID with [`thing_tail`]'s
    /// reason: their members stand where the save had them.
    pub members_as_saved: Vec<(u32, String)>,
    /// Live actors and organizations that could not be written (e.g., invalid def).
    pub not_written: Vec<u32>,
}

const STATE_OUT_OF_SUPPLY: u32 = 1 << 19;
const STATE_UNDER_SIEGE: u32 = 1 << 20;
const STATE_CONSTRUCTION: u32 = 1 << 21;
const STATE_ENTRENCHED: u32 = 1 << 22;
const STATE_PACKING: u32 = 1 << 25;
const STATE_UNPACKING: u32 = 1 << 26;
const STATE_HIGH_ACTIVE_CONSTRUCTION: u32 = 1 << (aa_production::construction::STATE_RECENTLY_STARTED - 32);
const STATE_HIGH_DISABLED: u32 = 1 << (39 - 32);

fn owner_handle_for(world: &crate::world::World, kingdom: Option<u32>) -> u32 {
    kingdom
        .and_then(|k| world.ids.kingdom_slot(k))
        .and_then(|slot| world.map.slots.get(slot))
        .and_then(|s| s.serialized_id)
        .unwrap_or(0)
}

fn live_actor_state_bits(world: &crate::world::World, a: u32, base_low: u32, base_high: u32, preserve_supplier_oos: bool) -> (u32, u32) {
    let mut low = base_low;
    let mut high = base_high;
    let Some(b) = world.books.actor(a) else {
        return (low, high);
    };
    let set = |w: &mut u32, mask: u32, on: bool| {
        if on {
            *w |= mask;
        } else {
            *w &= !mask;
        }
    };
    // `supply::init_loaded` evaluates `SupplyComponent::InitExisting(0.0)` in load order
    // before all suppliers exist, transiently flagging `out_of_supply` on restored relays;
    // their actual supply state is carried by `SupplyComponent` (`supply_stock`, `supply_relay`).
    let is_supplier = world.actors.get(a as usize).is_some_and(|act| world.data.def(act.def).has_supply);
    if !(preserve_supplier_oos && is_supplier) {
        set(&mut low, STATE_OUT_OF_SUPPLY, b.out_of_supply);
    }
    set(&mut low, STATE_UNDER_SIEGE, b.saved_siege);
    set(&mut low, STATE_CONSTRUCTION, b.constructing);
    set(
        &mut low,
        STATE_PACKING,
        matches!(b.deploy.as_ref().map(|d| d.kind), Some(crate::books::DeployKind::Packing)),
    );
    set(
        &mut low,
        STATE_UNPACKING,
        matches!(b.deploy.as_ref().map(|d| d.kind), Some(crate::books::DeployKind::Unpacking)),
    );
    set(&mut high, STATE_HIGH_ACTIVE_CONSTRUCTION, b.active_construction);
    if b.deploy.is_none() {
        set(&mut high, STATE_HIGH_DISABLED, b.disabled);
    }
    (low, high)
}

fn sync_thing_pose(world: &crate::world::World, thing: crate::ids::Thing, state: &mut ThingState) {
    use crate::ids::Thing;
    match thing {
        Thing::Actor(a) => {
            let actor = &world.actors[a as usize];
            state.position_bits[0] = actor.pos.x.to_bits();
            state.position_bits[1] = actor.pos.y.to_bits();
            let flags = world.data.def(actor.def).thing_flags;
            if (flags & (1 << 12) != 0) || (flags & (1 << 21) != 0) || world.books.actor(a).is_some_and(|b| b.aircraft.is_some()) {
                if (actor.pos.z - f32::from_bits(state.position_bits[2])).abs() > 1e-4 {
                    state.position_bits[2] = actor.pos.z.to_bits();
                }
            }
            let saved_fx = f32::from_bits(state.facing_bits[0]);
            let saved_fy = f32::from_bits(state.facing_bits[1]);
            let saved_yaw = if saved_fx != 0.0 || saved_fy != 0.0 {
                aa_numeric::math::atan2(saved_fy, saved_fx)
            } else {
                -std::f32::consts::FRAC_PI_2
            };
            let delta = actor.facing - saved_yaw;
            let diff = aa_numeric::math::atan2(aa_numeric::math::sin(delta), aa_numeric::math::cos(delta)).abs();
            if diff > 1e-3 {
                state.facing_bits[0] = aa_numeric::math::cos(actor.facing).to_bits();
                state.facing_bits[1] = aa_numeric::math::sin(actor.facing).to_bits();
                state.facing_bits[2] = 0;
            }
        }
        Thing::Org(o) => {
            let org = &world.orgs[o as usize];
            state.position_bits[0] = org.anchor.x.to_bits();
            state.position_bits[1] = org.anchor.y.to_bits();
        }
        _ => {}
    }
}

fn sync_actor_prefix(world: &crate::world::World, thing: crate::ids::Thing, prefix: &mut ActorPrefix) {
    use crate::ids::Thing;
    match thing {
        Thing::Actor(a) => {
            let (low, high) = live_actor_state_bits(world, a, prefix.state_low, prefix.state_high.unwrap_or(0), true);
            prefix.state_low = low;
            if let Some(sh) = prefix.state_high.as_mut() {
                *sh = high;
            }
        }
        Thing::Org(o) => {
            if let Some(ob) = world.books.orgs.get(o as usize) {
                if ob.out_of_supply {
                    prefix.state_low |= STATE_OUT_OF_SUPPLY;
                } else {
                    prefix.state_low &= !STATE_OUT_OF_SUPPLY;
                }
            }
            if let Some(oc) = world.combat.orgs.get(o as usize) {
                if oc.entrenched {
                    prefix.state_low |= STATE_ENTRENCHED;
                } else {
                    prefix.state_low &= !STATE_ENTRENCHED;
                }
            }
        }
        _ => {}
    }
}

fn build_saved_queue_items(world: &crate::world::World, a: u32) -> Vec<SavedQueueItem> {
    let Some(b) = world.books.actor(a) else {
        return Vec::new();
    };
    b.queue
        .items
        .iter()
        .map(|item| {
            let (kind, actor, research, location) = if let Some(ref prop) = item.research {
                (1u32, None, Some(prop.clone()), None)
            } else if let Some(loc) = item.location {
                (2u32, Some(world.data.def(item.def).id.clone()), None, Some(loc.map(f32::to_bits)))
            } else {
                (0u32, Some(world.data.def(item.def).id.clone()), None, None)
            };
            SavedQueueItem {
                id: Some(item.id),
                kind,
                actor,
                research,
                layout: None,
                location,
                paid: item.paid.iter().map(|v| v.to_bits()).collect(),
                requested: item.requested_upkeep.iter().map(|v| v.to_bits()).collect(),
                current: item.current_upkeep.iter().map(|v| v.to_bits()).collect(),
            }
        })
        .collect()
}

/// Sync live actor components (`Body`, `Supply`, `Structure`, `MobileDeployment`, `Aircraft`)
/// into a walked `SavedThing`. Returns `true` iff at least one field differed from saved.
fn sync_walked_actor(world: &crate::world::World, a: u32, walked: &mut SavedThing) -> bool {
    let mut dirty = false;
    let actor = &world.actors[a as usize];
    let def = world.data.def(actor.def);
    let max = world
        .combat
        .actors
        .get(a as usize)
        .filter(|c| c.max_health > 0.0)
        .map_or_else(|| crate::production::max_health(world, actor.kingdom, actor.def), |c| c.max_health);
    let ab = world.books.actor(a);

    for (slot, comp) in &mut walked.components {
        match (*slot, comp) {
            (0, SavedComponent::Body(body)) => {
                if max > 0.0 && def.health > 0.0 {
                    let expected_loaded = (f64::from(f32::from_bits(body.health_multiplier_bits)) * f64::from(def.health)) as f32;
                    let expected_health = if max == def.health {
                        expected_loaded
                    } else {
                        (f64::from(expected_loaded) / f64::from(def.health) * f64::from(max)) as f32
                    };
                    if (actor.health - expected_health).abs() > 1e-4 {
                        let ratio = (actor.health / max).clamp(0.0, 100.0);
                        body.health_multiplier_bits = ratio.to_bits();
                        dirty = true;
                    }
                }
                if let Some(last) = ab.and_then(|b| b.last_heal_time) {
                    let bits = last.to_bits();
                    if body.last_heal_time_bits.is_some_and(|saved| saved != bits) {
                        body.last_heal_time_bits = Some(bits);
                        dirty = true;
                    }
                }
            }
            (11, SavedComponent::Supply(sup)) => {
                if let Some(b) = ab {
                    if def.supply_relay && def.supply_stockpile_max > 0.0 {
                        let expected_stock = sup.amount_multiplier_bits.map_or(0.0, |w| {
                            (f64::from(def.supply_stockpile_max) * f64::from(f32::from_bits(w))) as f32
                        });
                        if (b.supply_stock - expected_stock).abs() > 1e-3 {
                            sup.amount_multiplier_bits = Some((b.supply_stock / def.supply_stockpile_max).to_bits());
                            dirty = true;
                        }
                    }
                    let relay_gtid = b.supply_relay.and_then(|r| world.ids.actor(r).map(|g| g.raw())).unwrap_or(0);
                    if sup.word_1c.is_some_and(|saved| saved != relay_gtid) {
                        sup.word_1c = Some(relay_gtid);
                        dirty = true;
                    }
                }
            }
            (13, SavedComponent::Structure(s)) => {
                if let Some(b) = ab {
                    let live_items = build_saved_queue_items(world, a);
                    let queue_changed = live_items.len() != walked.queue.len()
                        || live_items.iter().zip(walked.queue.iter()).any(|(l, r)| {
                            l.id != r.id
                                || l.kind != r.kind
                                || l.actor != r.actor
                                || l.research != r.research
                                || l.location != r.location
                                || l.paid != r.paid
                                || l.requested != r.requested
                                || l.current != r.current
                        });
                    if queue_changed && walked.queue.iter().all(|q| q.layout.is_none()) {
                        walked.queue = live_items;
                        s.queue_count = Some(walked.queue.len() as u32);
                        dirty = true;
                    }
                    if s.word_20.is_some_and(|w| w != b.queue.deadline.to_bits()) {
                        s.word_20 = Some(b.queue.deadline.to_bits());
                        dirty = true;
                    }
                    if s.word_2c.is_some_and(|w| w != b.queue.duration.to_bits()) {
                        s.word_2c = Some(b.queue.duration.to_bits());
                        dirty = true;
                    }
                    let live_paused = b.queue.paused_at.map_or(f32::MAX.to_bits(), f32::to_bits);
                    let saved_paused = s.word_24.map(f32::from_bits).filter(|t| *t >= 0.0);
                    if saved_paused.map(f32::to_bits) != b.queue.paused_at.map(f32::to_bits) {
                        s.word_24 = Some(live_paused);
                        s.word_28 = Some(match b.queue.pause_reason {
                            Some(crate::books::PauseReason::LimitedResource) => 0,
                            Some(crate::books::PauseReason::Supply) => 1,
                            Some(crate::books::PauseReason::Disabled) => 2,
                            None => u32::MAX,
                        });
                        dirty = true;
                    }
                }
            }
            (19, SavedComponent::MobileDeployment { word_14, .. }) => {
                if let Some(dep) = ab.and_then(|b| b.deploy.as_ref()) {
                    let bits = dep.done_at.to_bits();
                    if *word_14 != Some(bits) {
                        *word_14 = Some(bits);
                        dirty = true;
                    }
                }
            }
            _ => {}
        }
    }
    if let (Some(air_books), Some(saved_air)) = (ab.and_then(|b| b.aircraft.as_ref()), walked.aircraft.as_mut())
        && saved_air.segments == 0
    {
        let speed_frac = if def.speed_max > 0.0 {
            (air_books.flight.cruise_speed / def.speed_max).to_bits()
        } else {
            saved_air.speed_fraction_bits
        };
        let groups = [
            air_books.flight.group_a.map_or(0, |g| g.0),
            air_books.flight.group_b.map_or(0, |g| g.0),
            air_books.flight.group_c.map_or(0, |g| g.0),
        ];
        if saved_air.byte_10 != air_books.flight.on_ground
            || saved_air.byte_90 != air_books.flight.circling
            || saved_air.speed_fraction_bits != speed_frac
            || saved_air.position_bits[2] != air_books.flight.cruise_altitude.to_bits()
            || saved_air.groups != groups
        {
            saved_air.byte_10 = air_books.flight.on_ground;
            saved_air.byte_90 = air_books.flight.circling;
            saved_air.speed_fraction_bits = speed_frac;
            saved_air.position_bits[2] = air_books.flight.cruise_altitude.to_bits();
            saved_air.groups = groups;
            dirty = true;
        }
    }
    dirty
}

/// Sync live organization state (`Organization` morale/efficiency/formation/anchor, `Experience`)
/// into a walked organization `SavedThing`. Returns `true` iff any field differed from saved.
fn sync_walked_org(world: &crate::world::World, o: u32, walked: &mut SavedThing) -> bool {
    let mut dirty = false;
    let org = &world.orgs[o as usize];
    if let Some(saved_org) = walked.organization.as_mut() {
        if let Some(oc) = world.combat.orgs.get(o as usize) {
            if oc.morale_max > 0.0 {
                let expected = oc.morale_max * f32::from_bits(saved_org.morale_bits);
                if (org.morale - expected).abs() > 1e-3 {
                    saved_org.morale_bits = (org.morale / oc.morale_max).to_bits();
                    dirty = true;
                }
            }
            if saved_org.word_84.is_some_and(|w| (f32::from_bits(w) - oc.attack_efficiency).abs() > 1e-4) {
                saved_org.word_84 = Some(oc.attack_efficiency.to_bits());
                dirty = true;
            }
            if !oc.eff_actual_locked
                && saved_org.word_88.is_some_and(|w| (f32::from_bits(w) - oc.attack_efficiency_desired).abs() > 1e-4)
            {
                saved_org.word_88 = Some(oc.attack_efficiency_desired.to_bits());
                dirty = true;
            }
        }
        if let Some(desired) = crate::player_orders::desired_formation(world, o) {
            let f = desired as i32;
            if saved_org.formation >= 0 && saved_org.formation != f {
                saved_org.formation = f;
                dirty = true;
            }
        }
        let anchor_bits = [org.anchor.x.to_bits(), org.anchor.y.to_bits()];
        if saved_org.position_bits.is_some_and(|p| p != anchor_bits) {
            saved_org.position_bits = Some(anchor_bits);
            dirty = true;
        }
    }
    for (slot, comp) in &mut walked.components {
        if *slot == 17
            && let SavedComponent::Experience { word_08, .. } = comp
            && *word_08 != org.experience.to_bits()
        {
            *word_08 = org.experience.to_bits();
            dirty = true;
        }
    }
    dirty
}

fn empty_actor_tail(saved_mask: u32, name_number: u32) -> ActorTail {
    ActorTail {
        saved_components_mask: saved_mask,
        default_components_mask: 0,
        properties: None,
        properties_span: None,
        current_component: -1,
        word_158: Some(0),
        legacy_word_15c: None,
        word_160_source: Some(PresentString { presence: 0, utf16: None }),
        word_164: Some(PresentWord { presence: 0, value: None }),
        localized_name_key_utf16: Some(Vec::new()),
        localized_name_text_utf16: None,
        word_168: Some(0),
        word_16c: Some(0),
        word_170: Some(name_number),
        lists: Some(ActorLists {
            list_118: CountedList { serialized_count: 0, values: Vec::new() },
            list_120: CountedList { serialized_count: 0, values: Vec::new() },
            list_128: CountedList { serialized_count: 0, values: Vec::new() },
            list_130: CountedList { serialized_count: 0, values: Vec::new() },
        }),
        word_174: Some(0),
    }
}

fn build_synth_actor_thing(world: &crate::world::World, a: u32, gtid: u32) -> Option<SavedThing> {
    let actor = world.actors.get(a as usize)?;
    if !actor.alive || actor.removed {
        return None;
    }
    let def = world.data.defs.get(actor.def as usize)?;
    let ab = world.books.actor(a);
    let (state_low, state_high) = live_actor_state_bits(world, a, 0, 0, false);
    let mut saved_mask = 0u32;
    let mut components = Vec::new();
    let mut queue = Vec::new();
    let mut aircraft = None;
    let max = world
        .combat
        .actors
        .get(a as usize)
        .filter(|c| c.max_health > 0.0)
        .map_or_else(|| crate::production::max_health(world, actor.kingdom, actor.def), |c| c.max_health);
    if def.components & (1 << 0) != 0 {
        saved_mask |= 1 << 0;
        let ratio = if max > 0.0 { (actor.health / max).clamp(0.0, 100.0) } else { 1.0 };
        components.push((
            0u8,
            SavedComponent::Body(BodyPayload {
                version: 4,
                updatable: Some(UpdatablePayload { version: 1, serialized_id: Some(-1) }),
                dying_started_bits: Some((-1.0f32).to_bits()),
                health_multiplier_bits: ratio.to_bits(),
                sink_duration_bits: Some(0),
                last_heal_time_bits: Some(ab.and_then(|b| b.last_heal_time).unwrap_or(-1.0).to_bits()),
            }),
        ));
    }
    if def.components & (1 << 11) != 0 {
        saved_mask |= 1 << 11;
        let frac = if def.supply_relay && def.supply_stockpile_max > 0.0 {
            ab.map_or(0.0, |b| b.supply_stock / def.supply_stockpile_max)
        } else {
            0.0
        };
        let relay = ab
            .and_then(|b| b.supply_relay)
            .and_then(|r| world.ids.actor(r).map(|g| g.raw()))
            .unwrap_or(0);
        components.push((
            11u8,
            SavedComponent::Supply(SupplyPayload {
                version: 2,
                updatable: Some(UpdatablePayload { version: 1, serialized_id: Some(-1) }),
                amount_multiplier_bits: Some(frac.to_bits()),
                word_1c: Some(relay),
            }),
        ));
    }
    if def.components & (1 << 13) != 0 {
        saved_mask |= 1 << 13;
        queue = build_saved_queue_items(world, a);
        let (deadline, duration, paused_at, pause_reason) = ab.map_or((0.0, 0.0, None, None), |b| {
            (b.queue.deadline, b.queue.duration, b.queue.paused_at, b.queue.pause_reason)
        });
        let block_of = ab
            .and_then(|b| b.block_of)
            .and_then(|c| world.ids.actor(c).map(|g| g.raw()))
            .unwrap_or(0);
        components.push((
            13u8,
            SavedComponent::Structure(StructurePayload {
                version: 13,
                updatable: Some(UpdatablePayload { version: 1, serialized_id: Some(-1) }),
                discarded_object_handle: 0,
                legacy_reference_count: None,
                queue_count: Some(queue.len() as u32),
                word_20: Some(deadline.to_bits()),
                word_2c: Some(duration.to_bits()),
                word_24: Some(paused_at.map_or(f32::MAX.to_bits(), f32::to_bits)),
                word_28: Some(match pause_reason {
                    Some(crate::books::PauseReason::LimitedResource) => 0,
                    Some(crate::books::PauseReason::Supply) => 1,
                    Some(crate::books::PauseReason::Disabled) => 2,
                    None => u32::MAX,
                }),
                word_34: Some(block_of),
            }),
        ));
    }
    if let Some(dep) = ab.and_then(|b| b.deploy.as_ref()) {
        saved_mask |= 1 << 19;
        components.push((
            19u8,
            SavedComponent::MobileDeployment {
                updatable: UpdatablePayload { version: 1, serialized_id: Some(-1) },
                version: 2,
                word_10: 0,
                word_14: Some(dep.done_at.to_bits()),
                discarded_resources: Some(Vec::new()),
            },
        ));
    }
    if let Some(air) = ab.and_then(|b| b.aircraft.as_ref()) {
        saved_mask |= 1 << 23;
        let speed_frac = if def.speed_max > 0.0 { air.flight.cruise_speed / def.speed_max } else { 1.0 };
        aircraft = Some(SavedAircraft {
            version: 3,
            byte_10: air.flight.on_ground,
            speed_fraction_bits: speed_frac.to_bits(),
            turn_fraction_bits: 1.0f32.to_bits(),
            position_bits: [actor.pos.x.to_bits(), actor.pos.y.to_bits(), air.flight.cruise_altitude.to_bits()],
            segments: 0,
            path_words: vec![0; 5],
            byte_90: air.flight.circling,
            groups: [
                air.flight.group_a.map_or(0, |g| g.0),
                air.flight.group_b.map_or(0, |g| g.0),
                air.flight.group_c.map_or(0, |g| g.0),
            ],
            updatable: UpdatablePayload { version: 1, serialized_id: Some(-1) },
        });
    }
    let scale = ab.and_then(|b| b.aircraft.as_ref()).map_or(1.0, |a| a.scale);
    let record = Placement {
        record_ordinal: 0,
        source_span: ByteSpan { offset: 0, length: 0 },
        thing_id_utf16: units(&def.id),
        class_code: 3,
        serialized_id: gtid,
        thing: ThingState {
            version: 2,
            name_utf16: Vec::new(),
            word_1c: 0,
            position_bits: [actor.pos.x.to_bits(), actor.pos.y.to_bits(), actor.pos.z.to_bits()],
            facing_bits: [aa_numeric::math::cos(actor.facing).to_bits(), aa_numeric::math::sin(actor.facing).to_bits(), 0],
            serialized_flags: 0,
            legacy_version_one_word: None,
        },
        object: Some(ObjectState {
            version: 5,
            scale_multiplier_bits: scale.to_bits(),
            variant_index: Some(-1),
            associated_object_id: Some(0),
            legacy_word: Some(0),
            nested_count: Some(0),
        }),
        actor: Some(ActorPrefix {
            version: 14,
            owner_handle: owner_handle_for(world, actor.kingdom),
            state_low,
            state_high: Some(state_high),
        }),
        opaque_tail_span: ByteSpan { offset: 0, length: 0 },
        opaque_tail: Vec::new(),
    };
    Some(SavedThing {
        record,
        tail: Some(empty_actor_tail(saved_mask, 0)),
        components,
        organization: None,
        mind: None,
        properties: Vec::new(),
        element_history: Vec::new(),
        queue,
        denizen_commands: Vec::new(),
        aircraft,
        group_members: Vec::new(),
        sightings: Vec::new(),
        updatables: Vec::new(),
        partial: None,
        consumed: 0,
    })
}

fn synthesize_actor_record(world: &crate::world::World, a: u32, gtid: u32) -> Option<Vec<u8>> {
    let thing = build_synth_actor_thing(world, a, gtid)?;
    let mut out = Out::default();
    out.walked_record(&thing, GWORLD_VERSION).ok()?;
    Some(out.0)
}

fn synthesize_org_record(
    world: &crate::world::World,
    o: u32,
    gtid: u32,
    written: &mut std::collections::BTreeSet<u32>,
) -> Option<Vec<u8>> {
    let org = world.orgs.get(o as usize)?;
    if !org.alive {
        return None;
    }
    let def = world.data.defs.get(org.def as usize)?;
    let slot_count = def.slots.len().max(org.members.len());
    let mut members: Vec<(i32, SavedThing)> = Vec::new();
    let mut member_gtids = Vec::new();
    for (idx, &a) in org.members.iter().enumerate() {
        let Some(m_gtid) = world.ids.actor(a).map(|g| g.raw()) else { continue };
        let Some(mt) = build_synth_actor_thing(world, a, m_gtid) else { continue };
        let slot = world.actors.get(a as usize).and_then(|act| act.slot).map_or(idx as i32, i32::from);
        if slot >= 0 && (slot as usize) < slot_count && !members.iter().any(|(s, _)| *s == slot) {
            members.push((slot, mt));
            member_gtids.push(m_gtid);
        }
    }
    members.sort_by_key(|(s, _)| *s);
    let oc = world.combat.orgs.get(o as usize);
    let morale_ratio = oc
        .filter(|c| c.morale_max > 0.0)
        .map_or(1.0, |c| (org.morale / c.morale_max).clamp(0.0, 2.0));
    let formation = crate::player_orders::desired_formation(world, o).map_or(-1, |f| f as i32);
    let ob = world.books.orgs.get(o as usize);
    let mut state_low = 0u32;
    if ob.is_some_and(|b| b.out_of_supply) {
        state_low |= STATE_OUT_OF_SUPPLY;
    }
    if oc.is_some_and(|c| c.entrenched) {
        state_low |= STATE_ENTRENCHED;
    }
    let saved_org = SavedOrganization {
        version: 10,
        updatable_id: Some(-1),
        layout: def.id.clone(),
        parameters: Vec::new(),
        slots: slot_count as u32,
        members,
        recruit_singles: vec![String::new(); slot_count],
        leader: def.leader_slot.map_or(-1, |l| l as i32),
        morale_bits: morale_ratio.to_bits(),
        formation,
        secondary_formation: Some(-1),
        offsets: vec![[0, 0]; slot_count],
        words_50: vec![0; slot_count],
        word_84: Some(oc.map_or(1.0f32, |c| c.attack_efficiency).to_bits()),
        bytes_8c: Some([0, 0]),
        damage: Some((0, 0, String::new(), 0, 0)),
        word_a4: Some(0),
        word_a8: Some(0),
        word_88: Some(oc.map_or(1.0f32, |c| c.attack_efficiency_desired).to_bits()),
        created_at_bits: Some(world.time.to_bits()),
        position_bits: Some([org.anchor.x.to_bits(), org.anchor.y.to_bits()]),
        word_d0: Some(0),
        word_d4: Some(0),
    };
    let saved_mask = (1 << 7) | (1 << 17);
    let name_number = ob.map_or(0, |b| b.name_number);
    let z = world.map.height_at(org.anchor);
    let record = Placement {
        record_ordinal: 0,
        source_span: ByteSpan { offset: 0, length: 0 },
        thing_id_utf16: units(&def.id),
        class_code: 3,
        serialized_id: gtid,
        thing: ThingState {
            version: 2,
            name_utf16: Vec::new(),
            word_1c: 0,
            position_bits: [org.anchor.x.to_bits(), org.anchor.y.to_bits(), z.to_bits()],
            facing_bits: [aa_numeric::math::cos(org.heading).to_bits(), aa_numeric::math::sin(org.heading).to_bits(), 0],
            serialized_flags: 0,
            legacy_version_one_word: None,
        },
        object: Some(ObjectState {
            version: 5,
            scale_multiplier_bits: 1.0f32.to_bits(),
            variant_index: Some(-1),
            associated_object_id: Some(0),
            legacy_word: Some(0),
            nested_count: Some(0),
        }),
        actor: Some(ActorPrefix {
            version: 14,
            owner_handle: owner_handle_for(world, Some(org.kingdom)),
            state_low,
            state_high: Some(0),
        }),
        opaque_tail_span: ByteSpan { offset: 0, length: 0 },
        opaque_tail: Vec::new(),
    };
    let thing = SavedThing {
        record,
        tail: Some(empty_actor_tail(saved_mask, name_number)),
        components: vec![(
            17u8,
            SavedComponent::Experience { version: 0, word_08: org.experience.to_bits() },
        )],
        organization: Some(Box::new(saved_org)),
        mind: None,
        properties: Vec::new(),
        element_history: Vec::new(),
        queue: Vec::new(),
        denizen_commands: Vec::new(),
        aircraft: None,
        group_members: Vec::new(),
        sightings: Vec::new(),
        updatables: Vec::new(),
        partial: None,
        consumed: 0,
    };
    let mut out = Out::default();
    out.walked_record(&thing, GWORLD_VERSION).ok()?;
    for g in member_gtids {
        written.insert(g);
    }
    Some(out.0)
}

impl ThingsChunk {
    /// The things of `world` as they stand, `self` the DYNAMIC_THINGS of the saved
    /// game it was restored from (`crate::saved_world::restore`, which gives each
    /// restored thing its record's GTID). Each record whose GTID is still live is
    /// written again with live position, facing, actor state bits, and modified
    /// component state (`Body` health/last_heal_time, `Supply` stock/relay,
    /// `Structure` queue & pause, `Organization` morale/efficiency/formation/anchor,
    /// `Experience`, `MobileDeployment` deadline, zero-segment `Aircraft`). Unchanged
    /// records stay byte-for-byte identical to the saved bytes, and newly-created live
    /// actors and organizations are synthesized as native records (`synthesized`).
    pub fn of_world(&self, world: &crate::world::World, world_version: u32) -> WrittenThings {
        use crate::ids::Thing;
        let mut out = WrittenThings::default();
        let mut written = std::collections::BTreeSet::new();
        let mut records: Vec<(usize, Vec<u8>)> = Vec::new();
        let mut max_ordinal = 0usize;
        for p in &self.0.placements {
            max_ordinal = max_ordinal.max(p.record_ordinal + 1);
            let Some(thing) = world.ids.thing(p.serialized_id) else {
                out.dropped += 1;
                continue;
            };
            written.insert(p.serialized_id);
            let mut p = p.clone();
            sync_thing_pose(world, thing, &mut p.thing);
            if let Some(a) = p.actor.as_mut() {
                sync_actor_prefix(world, thing, a);
            }
            let mut bytes = Out::default();
            let whole = match thing {
                Thing::Org(o) => Some((|| -> Result<Out, String> {
                    let mut t = aa_mapworld::saved_world::walk(p.clone(), world_version, 1, &mut crate::saved_world::Minds).map_err(|e| e.to_string())?;
                    if let Some(e) = &t.partial {
                        return Err(e.clone());
                    }
                    sync_walked_org(world, o, &mut t);
                    // A member that has left the world is written as an empty slot.
                    for (_, m) in t.organization.iter_mut().flat_map(|org| org.members.iter_mut()) {
                        match world.ids.thing(m.record.serialized_id) {
                            Some(member) => {
                                written.insert(m.record.serialized_id);
                                sync_thing_pose(world, member, &mut m.record.thing);
                                if let Some(ap) = m.record.actor.as_mut() {
                                    sync_actor_prefix(world, member, ap);
                                }
                                if let Thing::Actor(ma) = member {
                                    sync_walked_actor(world, ma, m);
                                }
                            }
                            None => out.dropped += 1,
                        }
                    }
                    let mut b = Out::default();
                    b.record_head(&p.thing_id_utf16, p.class_code, p.serialized_id);
                    b.thing(&p.thing);
                    if let Some(obj) = &p.object {
                        b.object(obj);
                    }
                    let drained = t.record.opaque_tail_span.offset - p.opaque_tail_span.offset;
                    if drained > 0 {
                        b.0.extend(&p.opaque_tail[..drained]);
                    } else {
                        let a = p.actor.as_ref().ok_or("no GActor prefix")?;
                        b.word(a.version);
                        b.word(a.owner_handle);
                        b.word(a.state_low);
                        b.some_word(a.state_high);
                    }
                    let keep = |m: &SavedThing| world.ids.thing(m.record.serialized_id).is_some();
                    b.0.extend(thing_tail_over(&t, world_version, Over { saved: p.opaque_tail.get(drained..), keep: &keep })?);
                    Ok(b)
                })()),
                Thing::Actor(a) => {
                    // Only rewrite a standalone actor's tail when live component state actually
                    // diverged from the saved bytes (keeps unmodified saves byte-exact).
                    (|| -> Option<Result<Out, String>> {
                        let mut t = aa_mapworld::saved_world::walk(p.clone(), world_version, 1, &mut crate::saved_world::Minds).ok()?;
                        if t.partial.is_some() {
                            return None;
                        }
                        if !sync_walked_actor(world, a, &mut t) {
                            return None;
                        }
                        let drained = t.record.opaque_tail_span.offset - p.opaque_tail_span.offset;
                        let tail = thing_tail_over(&t, world_version, Over { saved: p.opaque_tail.get(drained..), keep: &keep_all }).ok()?;
                        let mut b = Out::default();
                        b.record_head(&p.thing_id_utf16, p.class_code, p.serialized_id);
                        b.thing(&p.thing);
                        if let Some(obj) = &p.object {
                            b.object(obj);
                        }
                        if drained > 0 {
                            b.0.extend(&p.opaque_tail[..drained]);
                        } else {
                            let ap = p.actor.as_ref()?;
                            b.word(ap.version);
                            b.word(ap.owner_handle);
                            b.word(ap.state_low);
                            b.some_word(ap.state_high);
                        }
                        b.0.extend(tail);
                        Some(Ok(b))
                    })()
                }
                _ => None,
            };
            match whole {
                Some(Ok(b)) => bytes = b,
                Some(Err(e)) => {
                    out.members_as_saved.push((p.serialized_id, e));
                    bytes.placement(&p);
                }
                None => bytes.placement(&p),
            }
            records.push((p.record_ordinal, bytes.0));
        }
        for u in &self.0.unsupported {
            max_ordinal = max_ordinal.max(u.record_ordinal + 1);
            // A group or a record the inventory does not frame, as saved while its
            // thing lives.
            let gtid = aa_mapworld::inventory::decode_group_record(&u.raw, u.record_ordinal).ok().map(|g| g.serialized_id);
            if gtid.is_some_and(|g| world.ids.thing(g).is_none()) {
                out.dropped += 1;
                continue;
            }
            written.extend(gtid);
            records.push((u.record_ordinal, u.raw.clone()));
        }
        // Synthesize native records for newly-created live organizations first (so their
        // members are embedded inside the organization record), then standalone actors.
        let new_orgs: Vec<(u32, u32)> = world
            .ids
            .iter()
            .filter_map(|(id, thing)| match thing {
                Thing::Org(o) if !written.contains(&id.raw()) => Some((id.raw(), o)),
                _ => None,
            })
            .collect();
        for (gtid, o) in new_orgs {
            if let Some(rec) = synthesize_org_record(world, o, gtid, &mut written) {
                written.insert(gtid);
                records.push((max_ordinal, rec));
                max_ordinal += 1;
                out.synthesized += 1;
            } else {
                out.not_written.push(gtid);
            }
        }
        let new_actors: Vec<(u32, u32)> = world
            .ids
            .iter()
            .filter_map(|(id, thing)| match thing {
                Thing::Actor(a) if !written.contains(&id.raw()) && world.actors.get(a as usize).is_some_and(|act| act.org.is_none()) => {
                    Some((id.raw(), a))
                }
                _ => None,
            })
            .collect();
        for (gtid, a) in new_actors {
            if let Some(rec) = synthesize_actor_record(world, a, gtid) {
                written.insert(gtid);
                records.push((max_ordinal, rec));
                max_ordinal += 1;
                out.synthesized += 1;
            } else {
                out.not_written.push(gtid);
            }
        }
        // Record any remaining unwritten org members (e.g. from an org whose tail was not rewritten).
        for (id, thing) in world.ids.iter() {
            if matches!(thing, Thing::Actor(_) | Thing::Org(_)) && !written.contains(&id.raw()) && !out.not_written.contains(&id.raw()) {
                out.not_written.push(id.raw());
            }
        }
        records.sort_by_key(|r| r.0);
        let (mut data, mut index) = (Out::default(), Out::default());
        data.word(0);
        data.word(self.0.data_header_word);
        index.word(0);
        index.word(records.len() as u32);
        for (_, bytes) in &records {
            index.word(bytes.len() as u32);
            data.0.extend(bytes);
        }
        (out.data, out.index) = (data.0, index.0);
        out
    }
}

/// The order GActor's Load 0x4D8CF0 reads the saved components in (`ActorTail`):
/// slot 15, the others up from 0, the Mind (slot 4) last.
pub fn component_order() -> impl Iterator<Item = u8> {
    std::iter::once(15).chain((0..31).filter(|s| *s != 15 && *s != 4)).chain(std::iter::once(4))
}

fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

impl Out {
    /// A saved component as `SavedComponent::decode_prefix` reads it, each word where
    /// that reader takes it. `None` for what that reader refuses too: a Properties
    /// component with property objects, an Element with a damage history, a
    /// Structure with a queue, a Denizen with commands (the walk's own readers keep
    /// those: [`thing_tail`]). The Mind, the Transport, the Organization and the HQ are
    /// their saved bytes.
    pub fn component(&mut self, c: &SavedComponent) -> Option<()> {
        match c {
            SavedComponent::Hq(v) => self.0.extend(&v.bytes),
            SavedComponent::Mind(v) => self.0.extend(&v.bytes),
            SavedComponent::Transport(v) => self.0.extend(&v.bytes),
            SavedComponent::Organization(v) => self.0.extend(&v.bytes),
            SavedComponent::Body(b) => {
                self.word(b.version);
                if let Some(u) = &b.updatable {
                    self.updatable(u);
                }
                self.some_word(b.dying_started_bits);
                self.word(b.health_multiplier_bits);
                self.some_word(b.sink_duration_bits);
                self.some_word(b.last_heal_time_bits);
            }
            SavedComponent::Character(v) => {
                self.updatable(&v.updatable);
                self.word(v.version);
                self.word(v.word_28);
                self.some_word(v.legacy_word);
                self.word(v.animation_kind as u32);
                self.word(v.animation_index as u32);
                self.word(v.animation_version);
                self.word(v.elapsed_bits);
                self.word(v.resumed_at_bits);
                self.word(v.rate_bits);
                self.byte(v.active_byte);
                self.some_word(v.variant.map(|w| w as u32));
            }
            SavedComponent::Construction(v) => {
                self.updatable(&v.updatable);
                self.word(v.version);
                self.counted(&v.words_10, |o, &w| o.word(w));
                if let Some(l) = &v.words_1c {
                    self.counted(l, |o, &w| o.word(w));
                }
                self.some_text(&v.reference_28_utf16);
                for w in v.legacy_upgrade_words.iter().flatten() {
                    self.word(*w);
                }
            }
            SavedComponent::Performer(v) => {
                self.updatable(&v.updatable);
                self.word(v.version);
                self.word(v.word_10);
                self.word(v.multiplier_20);
                self.word(v.word_28);
                v.words_2c_30.iter().for_each(|&w| self.word(w));
                self.word(v.ability_index as u32);
                v.words_3c_40.iter().for_each(|&w| self.word(w));
                self.counted(&v.states, |o, s| {
                    s.words_00_04.iter().for_each(|&w| o.word(w));
                    o.some_word(s.word_08);
                    if let Some(b) = s.present_byte {
                        o.byte(b);
                    }
                    for w in s.words_10_14.iter().flatten() {
                        o.word(*w);
                    }
                    o.some_word(s.word_18);
                });
                self.word(v.word_58);
                self.some_word(v.word_44);
                self.counted(&v.abilities, Self::ability);
                if let Some(b) = v.byte_5c {
                    self.byte(b);
                }
            }
            SavedComponent::Mover(v) => {
                self.updatable(&v.updatable);
                self.word(v.version);
                v.vector_10.iter().for_each(|&w| self.word(w));
                self.word(v.word_20);
                self.word(v.word_24);
                self.some_word(v.speed_multiplier_bits);
                for w in v.legacy_vector.iter().flatten() {
                    self.word(*w);
                }
                self.word(v.word_44);
                self.word(v.word_48);
                for b in [v.byte_4c, v.byte_54].into_iter().flatten() {
                    self.byte(b);
                }
                for w in v.vector_38.iter().flatten() {
                    self.word(*w);
                }
                self.some_word(v.word_50);
                if let Some(b) = v.byte_56 {
                    self.byte(b);
                }
                self.some_word(v.word_58);
                if let Some(b) = v.byte_5c {
                    self.byte(b);
                }
                for w in v.vector_60.iter().flatten() {
                    self.word(*w);
                }
                if let Some(b) = v.byte_6c {
                    self.byte(b);
                }
                for w in v.vector_70.iter().chain(&v.vector_7c).flatten() {
                    self.word(*w);
                }
            }
            SavedComponent::Denizen(v) => {
                if v.command_count.is_some_and(|n| n as i32 > 0) {
                    return None;
                }
                self.updatable(&v.updatable);
                self.word(v.version);
                for b in [v.byte_20, v.byte_21].into_iter().flatten() {
                    self.byte(b);
                }
                if let Some(l) = &v.occupants {
                    self.counted(l, |o, p| p.iter().for_each(|&w| o.word(w)));
                }
                self.some_word(v.word_34);
                if let Some(l) = &v.handles {
                    self.counted(l, |o, &w| o.word(w));
                }
                self.some_word(v.command_count);
            }
            SavedComponent::Supply(v) => {
                self.word(v.version);
                if let Some(u) = &v.updatable {
                    self.updatable(u);
                }
                self.some_word(v.amount_multiplier_bits);
                self.some_word(v.word_1c);
            }
            SavedComponent::Recruit(v) => {
                self.updatable(&v.updatable);
                self.word(v.version);
                if let Some(b) = v.byte_1c {
                    self.byte(b);
                }
                for w in v.words_14.iter().flatten() {
                    self.word(*w);
                }
                if let Some(l) = &v.legacy {
                    self.word(l.serialized_count);
                    for (name, flag) in &l.items {
                        self.text(name);
                        self.byte(*flag);
                    }
                    self.word(l.word_after);
                    if let Some(b) = l.byte_v2 {
                        self.byte(b);
                    }
                }
            }
            SavedComponent::Defender(v) => {
                self.updatable(&v.updatable);
                self.word(v.version);
                if let Some(l) = &v.abilities {
                    self.counted(l, Self::ability);
                }
                if let Some(l) = &v.pairs {
                    self.counted(l, |o, p| p.iter().for_each(|&w| o.word(w)));
                }
            }
            SavedComponent::Research(v) => {
                self.updatable(&v.updatable);
                self.word(v.version);
                self.counted(&v.references, |o, t| o.text(t));
            }
            SavedComponent::Lair { updatable, version, words, word_1c, word_20 } => {
                self.updatable(updatable);
                self.word(*version);
                self.counted(words, |o, &w| o.word(w));
                self.word(*word_1c);
                self.word(*word_20);
            }
            SavedComponent::City { updatable, version, words } => {
                self.updatable(updatable);
                self.word(*version);
                if let Some(l) = words {
                    self.counted(l, |o, &w| o.word(w));
                }
            }
            SavedComponent::Structure(v) => return self.structure(v, &[]).ok(),
            SavedComponent::Properties(v) => return self.properties(v, &[]).ok(),
            SavedComponent::UpdatableOnly { updatable, version } => {
                self.updatable(updatable);
                self.word(*version);
            }
            SavedComponent::Experience { version, word_08 } => {
                self.word(*version);
                self.word(*word_08);
            }
            SavedComponent::Element { .. } => return self.element(c, &[], GWORLD_VERSION).ok(),
            SavedComponent::MobileDeployment { updatable, version, word_10, word_14, discarded_resources } => {
                self.updatable(updatable);
                self.word(*version);
                self.word(*word_10);
                self.some_word(*word_14);
                if let Some(v) = discarded_resources {
                    self.resources(v);
                }
            }
        }
        Some(())
    }

    /// A saved AircraftComponent (slot 23, `55FEE0`), the inverse of
    /// `aa_mapworld::saved_world::aircraft`. Supports zero-segment paths (path version 1,
    /// five words) and matches the wire layout for version 0..=3.
    pub fn aircraft(&mut self, a: &aa_mapworld::saved_world::SavedAircraft) -> Result<(), String> {
        self.word(a.version);
        if a.version > 0 {
            if a.segments != 0 {
                return Err("slot 23: non-empty aircraft path segments require raw bytes".into());
            }
            if a.path_words.len() != 5 {
                return Err(format!("slot 23: expected 5 path words, got {}", a.path_words.len()));
            }
            self.byte(a.byte_10);
            self.word(a.speed_fraction_bits);
            self.word(a.turn_fraction_bits);
            a.position_bits.iter().for_each(|&w| self.word(w));
            self.word(1); // path version 1
            self.word(0); // 0 segments
            a.path_words.iter().for_each(|&w| self.word(w));
            self.byte(a.byte_90);
            if a.version < 2 {
                self.word(0);
            }
            a.groups.iter().for_each(|&w| self.word(w));
            if a.version < 3 {
                self.byte(0);
                self.byte(0);
            }
        }
        self.updatable(&a.updatable);
        Ok(())
    }

    /// A ResourceVector (4CD3F0): version 0, the count, the values.
    fn resources(&mut self, v: &[u32]) {
        self.word(0);
        self.words(v);
    }

    /// The Properties component (581AE0) with its property objects (503B10, and a
    /// version 0 word more of a class 1 object from version 3, 503BC0), what the walk
    /// reads: a class word each, -1 for none.
    pub fn properties(&mut self, p: &PropertiesPayload, objects: &[SavedProperty]) -> Result<(), String> {
        self.updatable(&p.updatable);
        self.word(p.version);
        self.word(p.property_classes.len() as u32);
        let mut objects = objects.iter();
        for &class in &p.property_classes {
            self.word(class);
            if class == u32::MAX {
                continue;
            }
            let o = objects.next().filter(|o| o.class == class).ok_or("slot 6: a property class without its object")?;
            self.property(&o.state);
            if class == 1 && o.state.version > 2 {
                self.word(0);
                self.word(o.word_18.ok_or("slot 6: a modifier property without its word")?);
            }
        }
        if objects.next().is_some() {
            return Err("slot 6: more property objects than classes".into());
        }
        Ok(())
    }

    /// A damage record (4C0BA0) at world version 20 or later (below that a byte or a
    /// word the walk passes over).
    fn damage(&mut self, words: [u32; 2], damage_type: &str, more: [u32; 2], word_14: Option<u32>, word_18: Option<u32>, world_version: u32) -> Result<(), String> {
        if world_version < 0x14 {
            return Err(format!("a damage record of world version {world_version}"));
        }
        words.iter().for_each(|&w| self.word(w));
        self.text(&units(damage_type));
        more.iter().for_each(|&w| self.word(w));
        self.word(word_14.ok_or("a damage record without +14")?);
        self.word(word_18.ok_or("a damage record without +18")?);
        Ok(())
    }

    /// The Element component (570FA0) with its damage history.
    pub fn element(&mut self, c: &SavedComponent, history: &[DamageRecord], world_version: u32) -> Result<(), String> {
        let SavedComponent::Element { version, updatable, legacy_byte, history_count } = c else {
            return Err("slot 8: not an Element".into());
        };
        self.word(*version);
        if let Some(u) = updatable {
            self.updatable(u);
        }
        if let Some(b) = legacy_byte {
            self.byte(*b);
        }
        if let Some(n) = history_count {
            if (*n as i32).max(0) as usize != history.len() {
                return Err("slot 8: the history is not the saved count".into());
            }
            self.word(*n);
            for d in history {
                self.damage([d.word_00, d.word_04], &d.damage_type, [d.word_0c, d.word_10], d.word_14, d.word_18, world_version)?;
            }
        }
        Ok(())
    }

    /// The Structure component (58A770) with its queue items (58A470): the item's id
    /// from version 13, its kind, the recruit's ActorData or the research's property,
    /// the location of kind 2, then what was paid, asked and held.
    pub fn structure(&mut self, s: &StructurePayload, queue: &[SavedQueueItem]) -> Result<(), String> {
        self.structure_over(s, queue, None)
    }

    /// [`Out::structure`] over its saved bytes (`saved`, from the component's start):
    /// the 4C3050 reference before an item's own layout, which the walk passes over,
    /// is the saved one.
    pub fn structure_over(&mut self, s: &StructurePayload, queue: &[SavedQueueItem], saved: Option<&[u8]>) -> Result<(), String> {
        let start = self.0.len();
        self.word(s.version);
        if let Some(u) = &s.updatable {
            self.updatable(u);
        }
        self.word(s.discarded_object_handle);
        if let Some(n) = s.legacy_reference_count {
            if n as i32 > 0 {
                return Err("slot 13: a version 0 reference list (the walk passes over it)".into());
            }
            self.word(n);
        }
        if let Some(n) = s.queue_count {
            if (n as i32).max(0) as usize != queue.len() {
                return Err("slot 13: the queue is not the saved count".into());
            }
            self.word(n);
        }
        for item in queue {
            if s.version == 9 {
                return Err("slot 13: a version 9 queue item (its last word is passed over)".into());
            }
            if s.version > 12 {
                self.word(item.id.ok_or("slot 13: an item without its id")?);
            }
            self.word(item.kind);
            match item.kind {
                0 | 2 => {
                    self.text(&units(item.actor.as_deref().ok_or("slot 13: a recruit without its ActorData")?));
                    match &item.layout {
                        None => self.byte(0),
                        Some((id, parameters)) => {
                            let saved = saved.ok_or("slot 13: an item with its own layout (the walk keeps no reference)")?;
                            // The saved presence byte and reference.
                            let at = self.0.len() - start;
                            let n = saved.get(at + 1..at + 3).map(|b| usize::from(u16::from_le_bytes([b[0], b[1]]))).ok_or("slot 13: the saved reference")?;
                            self.0.extend(saved.get(at..at + 3 + n * 2).ok_or("slot 13: the saved reference")?);
                            // The layout's Load 4C3180: version 0, its IDS, the parameters.
                            self.word(0);
                            self.text(&units(id));
                            self.word(parameters.len() as u32);
                            for p in parameters {
                                self.text(&units(p));
                            }
                        }
                    }
                    if item.kind == 2 {
                        item.location.ok_or("slot 13: a kind 2 item without a location")?.iter().for_each(|&w| self.word(w));
                    }
                }
                1 => self.text(&units(item.research.as_deref().ok_or("slot 13: research without its property")?)),
                k => return Err(format!("slot 13: item kind {k}")),
            }
            if s.version > 3 {
                self.resources(&item.paid);
                self.resources(&item.requested);
            }
            if s.version > 7 {
                self.resources(&item.current);
            }
        }
        for w in [s.word_20, s.word_2c, s.word_24, s.word_28, s.word_34].into_iter().flatten() {
            self.word(w);
        }
        Ok(())
    }

    /// An Organization (57D130): its Updatable, version, layout (4C3180), the slots
    /// with each member's record, then its words. The walk keeps a member's slot word
    /// and passes over an empty slot's; each slot is written as its index, or -1 when
    /// empty (on the original's saves every organization reads back so:
    /// `tests::original_saved_things_re_encode_from_the_walk`).
    pub fn organization(&mut self, o: &SavedOrganization, world_version: u32) -> Result<(), String> {
        self.organization_over(o, world_version, Over::walk()).map(|_| ())
    }

    /// [`Out::organization`] over its saved bytes (`over.saved`, from the
    /// Organization's start): a member's part the walk does not keep is taken from
    /// there, and a member `over.keep` refuses is written as an empty slot. Returns how
    /// many bytes further on the saved Organization ends than the written one.
    pub fn organization_over(&mut self, o: &SavedOrganization, world_version: u32, over: Over<'_>) -> Result<isize, String> {
        let start = self.0.len();
        let mut shift = 0isize;
        match o.updatable_id {
            Some(id) => {
                self.word(1);
                self.word(id as u32);
            }
            None => self.word(0),
        }
        self.word(o.version);
        self.word(0);
        self.text(&units(&o.layout));
        self.word(o.parameters.len() as u32);
        for p in &o.parameters {
            self.text(&units(p));
        }
        self.word(o.slots);
        let mut members = o.members.iter().peekable();
        for i in 0..o.slots as i32 {
            match members.peek() {
                Some((slot, _)) if *slot == i => {
                    let (_, m) = members.next().ok_or("slot 7: member")?;
                    if !(over.keep)(m) {
                        // The saved slot word and record, written as an empty slot.
                        self.word(u32::MAX);
                        shift += m.consumed as isize;
                        continue;
                    }
                    self.word(i as u32);
                    let at = (self.0.len() - start) as isize + shift;
                    let saved = over.saved.and_then(|s| s.get(at as usize..));
                    let before = self.0.len();
                    self.walked_record_over(m, world_version, Over { saved, keep: over.keep })?;
                    shift += m.consumed as isize - (self.0.len() - before) as isize;
                }
                _ => self.word(u32::MAX),
            }
        }
        if members.next().is_some() {
            return Err("slot 7: a member whose slot word is not its index".into());
        }
        if (2..=6).contains(&o.version) || o.version == 0 {
            return Err(format!("slot 7: organization version {} (the walk passes over words)", o.version));
        }
        for s in &o.recruit_singles {
            self.text(&units(s));
        }
        self.word(o.leader as u32);
        self.word(o.morale_bits);
        self.word(o.formation as u32);
        self.some_word(o.secondary_formation.map(|w| w as u32));
        for off in &o.offsets {
            off.iter().for_each(|&w| self.word(w));
        }
        for &w in &o.words_50 {
            self.word(w);
        }
        if o.version >= 4 {
            self.word(o.word_84.ok_or("slot 7: no +84")?);
            self.0.extend(o.bytes_8c.ok_or("slot 7: no +8C")?);
            let (w90, w94, ids, w9c, wa0) = o.damage.as_ref().ok_or("slot 7: no damage record")?;
            self.damage([*w90, *w94], ids, [*w9c, *wa0], o.word_a4, o.word_a8, world_version)?;
        }
        self.some_word(o.word_88);
        self.some_word(o.created_at_bits);
        for w in o.position_bits.iter().flatten() {
            self.word(*w);
        }
        self.some_word(o.word_d0);
        self.some_word(o.word_d4);
        Ok(shift)
    }

    /// A walked record whole (an organization's member, or a top-level record): the
    /// head, GThing, GObject, an all-absent list of the kingdoms' memories (one 0 byte
    /// each from object version 5), the GActor prefix, then [`thing_tail`].
    pub fn walked_record(&mut self, t: &SavedThing, world_version: u32) -> Result<(), String> {
        self.walked_record_over(t, world_version, Over::walk())
    }

    /// [`Out::walked_record`] of an organization's member over its saved bytes
    /// (`over.saved`, from the member's start, where the walk counts its spans from):
    /// what the walk reads past the object, the kingdoms' memories of it and its
    /// GActor prefix, is written as saved, and its tail by [`thing_tail_over`].
    pub fn walked_record_over(&mut self, t: &SavedThing, world_version: u32, over: Over<'_>) -> Result<(), String> {
        let p = &t.record;
        let start = self.0.len();
        self.record_head(&p.thing_id_utf16, p.class_code, p.serialized_id);
        self.thing(&p.thing);
        if let Some(o) = &p.object {
            self.object(o);
        }
        let head = self.0.len() - start;
        if let Some(o) = p.object.as_ref().filter(|o| o.nested_count.is_some_and(|n| n != 0)) {
            if let Some(saved) = over.saved {
                let drained = p.opaque_tail_span.offset.checked_sub(head).ok_or("the memories' span")?;
                self.0.extend(saved.get(head..head + drained).ok_or("the saved memories")?);
                let tail = thing_tail_over(t, world_version, Over { saved: saved.get(head + drained..), keep: over.keep })?;
                self.0.extend(tail);
                return Ok(());
            }
            if !t.sightings.is_empty() {
                return Err("the kingdoms' memories of it (the walk passes over two words of each)".into());
            }
            if o.version < 5 {
                return Err(format!("a memory list of object version {}", o.version));
            }
            self.0.extend(std::iter::repeat_n(0u8, (o.nested_count.unwrap_or(0) as i32).max(0) as usize));
        }
        let a = p.actor.as_ref().ok_or("no GActor prefix")?;
        self.word(a.version);
        self.word(a.owner_handle);
        self.word(a.state_low);
        self.some_word(a.state_high);
        let at = self.0.len() - start;
        let tail = thing_tail_over(t, world_version, Over { saved: over.saved.and_then(|s| s.get(at..)), keep: over.keep })?;
        self.0.extend(tail);
        Ok(())
    }
}

/// What [`thing_tail_over`] may take from the saved bytes it writes again.
#[derive(Clone, Copy)]
pub struct Over<'a> {
    /// The saved bytes the thing was walked from, from where the writing starts.
    pub saved: Option<&'a [u8]>,
    /// Whether an organization's member is written; one that is not is written as an
    /// empty slot (-1).
    pub keep: &'a dyn Fn(&SavedThing) -> bool,
}

fn keep_all(_: &SavedThing) -> bool {
    true
}

impl Over<'static> {
    /// Nothing but what the walk keeps, every member.
    pub fn walk() -> Self {
        Over { saved: None, keep: &keep_all }
    }
}

/// A walked thing's GActor tail (`aa_mapworld::saved_world::walk`): the two masks,
/// each saved component in [`component_order`], then [`Out::actor_tail_end`]. `Err`
/// names what the walk does not keep: a Denizen's (slot 10), an aircraft's (23) or a
/// Transport's (24) words, or a part the component writers refuse.
pub fn thing_tail(t: &SavedThing, world_version: u32) -> Result<Vec<u8>, String> {
    thing_tail_over(t, world_version, Over::walk())
}

/// [`thing_tail`] over the saved tail (`over.saved`, from the tail's start): a
/// Denizen (slot 10) is read there with `SavedComponent::decode_prefix` and written
/// again, a Structure item's layout reference is the saved one
/// ([`Out::structure_over`]), and an organization's members are written by
/// [`Out::organization_over`].
pub fn thing_tail_over(t: &SavedThing, world_version: u32, over: Over<'_>) -> Result<Vec<u8>, String> {
    let tail = t.tail.as_ref().ok_or("no GActor tail")?;
    let mut out = Out::default();
    let mut shift = 0isize;
    out.word(tail.default_components_mask);
    out.word(tail.saved_components_mask);
    let mut components = t.components.iter();
    for slot in component_order() {
        if tail.saved_components_mask & (1 << slot) == 0 {
            continue;
        }
        let saved = over.saved.and_then(|s| s.get((out.0.len() as isize + shift) as usize..));
        match slot {
            4 => out.0.extend(t.mind.as_ref().ok_or("slot 4: no Mind")?),
            7 => shift += out.organization_over(t.organization.as_ref().ok_or("slot 7: no Organization")?, world_version, Over { saved, keep: over.keep })?,
            10 if saved.is_some() => {
                let s = saved.unwrap_or_default();
                let (c, n) = SavedComponent::decode_prefix(10, s).map_err(|e| format!("slot 10: {e}"))?;
                let before = out.0.len();
                out.component(&c).ok_or("slot 10: refused")?;
                if out.0[before..] != s[..n] {
                    return Err("slot 10: not written as saved".into());
                }
            }
            10 | 24 => return Err(format!("slot {slot}: the walk keeps only part of it")),
            23 => match &t.aircraft {
                Some(a) if a.segments == 0 => out.aircraft(a)?,
                _ => return Err("slot 23: the walk keeps only part of it".into()),
            },
            _ => {
                let (s, c) = components.next().ok_or_else(|| format!("slot {slot}: not walked"))?;
                if *s != slot {
                    return Err(format!("slot {slot}: the walk holds slot {s}"));
                }
                match c {
                    SavedComponent::Properties(p) => out.properties(p, &t.properties)?,
                    SavedComponent::Element { .. } => out.element(c, &t.element_history, world_version)?,
                    SavedComponent::Structure(s) => out.structure_over(s, &t.queue, saved)?,
                    _ => out.component(c).ok_or_else(|| format!("slot {slot}: refused"))?,
                }
            }
        }
    }
    out.actor_tail_end(tail);
    Ok(out.0)
}

/// One world queue as its Save writes it: version 0, the current bucket, the bucket
/// count, then per bucket its count word and that many (Updatable table id, data)
/// pairs. A bucket keeps its count word as saved (a negative count is an empty one).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueueWords {
    pub current: u32,
    pub buckets: Vec<(u32, Vec<[u32; 2]>)>,
}

/// The `UPDATABLES` chunk 4F2DB0 writes: the count of the Updatable table (the word
/// at `*(+280)`), then the queues +1E8 and +208 (the deferred queues 3 and 4) and
/// +1AC, +1C0, +1D4 (the periodic queues 0, 1, 2), what aa-runtime's
/// `saved_queues::decode` and `map::saved_periodic` read. Written again from a decoded
/// chunk; `crate::scheduler`'s queues are not written into it yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdatablesChunk {
    pub table_count: u32,
    /// In file order: 3, 4, 0, 1, 2.
    pub queues: Vec<QueueWords>,
}

impl UpdatablesChunk {
    /// A world version 22 or later chunk (five queues); `None` unless it ends
    /// exactly after the last.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let mut at = 0usize;
        let mut word = || -> Option<u32> {
            let w = u32::from_le_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?);
            at += 4;
            Some(w)
        };
        let table_count = word()?;
        let mut queues = Vec::new();
        for _ in 0..5 {
            (word()? == 0).then_some(())?;
            let current = word()?;
            let count = word()? as i32;
            (count > 0 && (current as i32) >= 0 && (current as i32) < count).then_some(())?;
            let mut buckets = Vec::new();
            for _ in 0..count {
                let n = word()?;
                let mut pairs = Vec::new();
                for _ in 0..(n as i32).max(0) {
                    pairs.push([word()?, word()?]);
                }
                buckets.push((n, pairs));
            }
            queues.push(QueueWords { current, buckets });
        }
        (at == bytes.len()).then_some(Self { table_count, queues })
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Out::default();
        out.word(self.table_count);
        for q in &self.queues {
            out.word(0);
            out.word(q.current);
            out.word(q.buckets.len() as u32);
            for (n, pairs) in &q.buckets {
                out.word(*n);
                pairs.iter().flatten().for_each(|&w| out.word(w));
            }
        }
        out.0
    }

    /// Encode the live scheduler queues (`world.sched.queues`) in the native five-queue
    /// `UPDATABLES` file order (`DEFERRED`, `THINK`, `EVERY_TICK`, `EVERY_SECOND`,
    /// `EVERY_FIVE_SECONDS`). Existing `Owner::Saved(id)` entries retain their table ids;
    /// other owners receive deterministic sequential ids.
    pub fn of_world(world: &crate::world::World, base_table_count: u32) -> Self {
        use std::collections::BTreeMap;
        let snaps = world.sched.queues.snapshot();
        let mut map: BTreeMap<u64, u32> = BTreeMap::new();
        let mut next_id = base_table_count.max(1);
        for snap in &snaps {
            for bucket in &snap.buckets {
                for &(owner_key, _) in bucket {
                    if let Some(crate::scheduler::Owner::Saved(id)) = crate::scheduler::Owner::from_key(owner_key) {
                        map.entry(owner_key).or_insert(id);
                        next_id = next_id.max(id.saturating_add(1));
                    }
                }
            }
        }
        let order = [
            crate::scheduler::DEFERRED,
            crate::scheduler::THINK,
            crate::scheduler::EVERY_TICK,
            crate::scheduler::EVERY_SECOND,
            crate::scheduler::EVERY_FIVE_SECONDS,
        ];
        let mut queues = Vec::with_capacity(order.len());
        for qid in order {
            let Some(snap) = snaps.iter().find(|s| s.id == qid) else {
                queues.push(QueueWords { current: 0, buckets: vec![(0, Vec::new())] });
                continue;
            };
            let mut buckets = Vec::with_capacity(snap.buckets.len());
            for bucket in &snap.buckets {
                let mut pairs = Vec::with_capacity(bucket.len());
                for &(owner_key, data) in bucket {
                    let id = *map.entry(owner_key).or_insert_with(|| {
                        let assigned = next_id;
                        next_id = next_id.saturating_add(1);
                        assigned
                    });
                    pairs.push([id, data]);
                }
                buckets.push((pairs.len() as u32, pairs));
            }
            queues.push(QueueWords { current: snap.current as u32, buckets });
        }
        Self { table_count: next_id, queues }
    }
}

// ---------------------------------------------------------------------------
// Full TGCK v2 .RSG battle save writer and AA_STATE exact continuation chunk

/// Name of the optional OpenAllies full-state chunk appended inside a saved `.RSG`
/// (TGCK v2) archive so mid-battle saves round-trip every live system (aircraft
/// sorties, projectiles, transports, fog bitmaps, triggers, queues, combat,
/// economy, and RNG) with bit-exact `step()` continuation while keeping all 21
/// standard original `.RSG` chunks intact.
pub const AA_STATE_CHUNK: &str = "AA_STATE";

/// Format version of [`LiveBattleState`].
pub const AA_STATE_VERSION: u32 = 1;

/// Write a TGCK version 2 chunk archive from `(name, raw_bytes)` entries.
pub fn write_tgck(chunks: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend(b"TGCK");
    out.extend(2u32.to_le_bytes());
    out.extend((chunks.len() as u32).to_le_bytes());
    let mut rows = Vec::with_capacity(chunks.len());
    for (name, bytes) in chunks {
        rows.push((name, out.len() as u64, bytes.len() as u64));
        out.extend(bytes);
    }
    for (name, offset, len) in rows {
        let mut field = [0u16; 32];
        for (i, u) in name.encode_utf16().take(32).enumerate() {
            field[i] = u;
        }
        out.extend(field.iter().flat_map(|u| u.to_le_bytes()));
        for w in [offset, len, 0, len] {
            out.extend(w.to_le_bytes());
        }
    }
    out
}

/// Bit-exact representation of a live `World` stored in the [`AA_STATE_CHUNK`] chunk.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct LiveBattleState {
    pub version: u32,
    pub session_started: bool,
    pub tick: u64,
    pub time_bits: u32,
    /// `[tick, begin_bits, end_bits, step_bits]`.
    pub clock: [u32; 4],
    pub rng_state: u32,
    pub winner: Option<u32>,
    pub events: Vec<crate::world::Event>,
    pub sai_orders: Vec<crate::world::Command>,
    pub kingdoms: Vec<crate::world::Kingdom>,
    pub actors: Vec<crate::world::Actor>,
    pub orgs: Vec<crate::world::Organization>,
    pub books: crate::books::Books,
    /// Exact IEEE-754 bits for `books.groups[*].offset` (which may hold native NaN
    /// `0xFFC00000` for groups without formation positions, serialized as 0.0 in JSON).
    #[serde(default)]
    pub group_offset_bits: Vec<(u32, [u32; 3])>,
    pub doodad_breakable: Vec<(u32, [u32; 6])>,
    pub combat: CombatSnapshot,
    pub fog: FogSnapshot,
    pub queues: Vec<QueueSnapshotMirror>,
    pub special_ops: SpecialOpsSnapshot,
    pub orders: OrdersSnapshot,
    pub player_orders: PlayerOrdersSnapshot,
    pub triggers: TriggersSnapshot,
    pub ids: IdsSnapshot,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct TargetRefSnapshot {
    pub org: bool,
    pub id: u32,
}

impl From<crate::combat::TargetRef> for TargetRefSnapshot {
    fn from(t: crate::combat::TargetRef) -> Self {
        match t {
            crate::combat::TargetRef::Org(o) => Self { org: true, id: o },
            crate::combat::TargetRef::Actor(a) => Self { org: false, id: a },
        }
    }
}

impl TargetRefSnapshot {
    pub fn into_target(self) -> crate::combat::TargetRef {
        if self.org { crate::combat::TargetRef::Org(self.id) } else { crate::combat::TargetRef::Actor(self.id) }
    }
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct ProjectileSnapshot {
    pub event_kind: u32,
    pub shooter: u32,
    pub weapon: usize,
    pub target: Option<u32>,
    pub origin_bits: [u32; 2],
    pub launched_tick: u32,
    pub point_bits: [u32; 2],
    pub remaining_bits: u32,
    pub gtid: Option<u32>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct TurretSnapshot {
    pub yaw_bits: u32,
    pub prev_bits: u32,
    pub last_used_bits: u32,
    pub active: bool,
    pub aim_bits: Option<[u32; 2]>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct PerformerSnapshot {
    pub state: Option<aa_combat::performer::Performer>,
    pub current: bool,
    pub last_ability: Option<usize>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct DefenderSnapshot {
    pub intruders: Vec<TargetRefSnapshot>,
    pub targets: Vec<(usize, Option<u32>)>,
    pub engaged: Vec<(u32, TargetRefSnapshot)>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct BombardTargetSnapshot {
    pub target: TargetRefSnapshot,
    pub at_bits: u32,
    pub timeout_bits: u32,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct TaskSnapshot {
    pub kind: u8,
    pub actor_target: Option<u32>,
    pub point_bits: Option<[u32; 2]>,
    pub def: Option<u32>,
    pub facing_bits: Option<u32>,
}

impl From<&crate::combat::tasks::Task> for TaskSnapshot {
    fn from(t: &crate::combat::tasks::Task) -> Self {
        use crate::combat::tasks::Task;
        use crate::world::AbilityTarget;
        match *t {
            Task::Bombard(AbilityTarget::Point(p)) => Self { kind: 0, actor_target: None, point_bits: Some([p.x.to_bits(), p.y.to_bits()]), def: None, facing_bits: None },
            Task::Bombard(AbilityTarget::Actor(a)) => Self { kind: 1, actor_target: Some(a), point_bits: None, def: None, facing_bits: None },
            Task::Repair(a) => Self { kind: 2, actor_target: Some(a), point_bits: None, def: None, facing_bits: None },
            Task::Construct { def, at, facing } => Self { kind: 3, actor_target: None, point_bits: Some([at.x.to_bits(), at.y.to_bits()]), def: Some(def), facing_bits: Some(facing.to_bits()) },
        }
    }
}

impl TaskSnapshot {
    pub fn into_task(self) -> Option<crate::combat::tasks::Task> {
        use crate::combat::tasks::Task;
        use crate::world::AbilityTarget;
        use glam::Vec2;
        match self.kind {
            0 => {
                let p = self.point_bits?;
                Some(Task::Bombard(AbilityTarget::Point(Vec2::new(f32::from_bits(p[0]), f32::from_bits(p[1])))))
            }
            1 => Some(Task::Bombard(AbilityTarget::Actor(self.actor_target?))),
            2 => Some(Task::Repair(self.actor_target?)),
            3 => {
                let p = self.point_bits?;
                Some(Task::Construct {
                    def: self.def?,
                    at: Vec2::new(f32::from_bits(p[0]), f32::from_bits(p[1])),
                    facing: f32::from_bits(self.facing_bits?),
                })
            }
            _ => None,
        }
    }
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct AimSnapshot {
    pub kind: u8,
    pub actor: Option<u32>,
    pub point_bits: Option<[u32; 2]>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct OrgCombatSnapshot {
    pub initialized: bool,
    pub or_list_gtids: Vec<u32>,
    pub or_list_refreshed_bits: u32,
    pub saved_morale_living: Option<i32>,
    pub destroyed: bool,
    pub engage: Vec<(TargetRefSnapshot, i32)>,
    pub explicit: Option<TargetRefSnapshot>,
    pub kill_is_move: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resumed_kill_is_move: Option<bool>,
    pub move_is_kill: bool,
    pub saved_order: Option<crate::world::Order>,
    pub auto_order: Option<crate::world::Order>,
    pub pending_targets: Vec<TargetRefSnapshot>,
    pub seen_order: Option<crate::world::Order>,
    pub previous_order: crate::world::Order,
    pub next_think_bits: u32,
    pub next_sleep_think_bits: u32,
    pub position_bits: [u32; 2],
    pub living: i32,
    pub slots: i32,
    pub current_combat_value_bits: u32,
    pub maximum_combat_value_bits: u32,
    pub engaged_by: Vec<u32>,
    pub defended_by: Vec<u32>,
    pub behavior_8d: bool,
    pub rescan_8e: bool,
    pub zoc_rescan: bool,
    pub pending_rout: Option<bool>,
    pub bombarding: Vec<BombardTargetSnapshot>,
    pub attacked_by: Vec<TargetRefSnapshot>,
    pub morale_max_bits: u32,
    pub breakpoint_bits: u32,
    pub engaged_latch: bool,
    pub engage_latch: bool,
    pub attack_efficiency_bits: u32,
    pub attack_efficiency_desired_bits: u32,
    pub eff_actual_locked: bool,
    pub actual_eff_state: bool,
    pub exhausted: bool,
    pub targeted_state: bool,
    pub routing: Option<(u32, Option<[u32; 2]>, u32)>,
    pub reform: Option<(u32, u32)>,
    pub exhausted_state: bool,
    pub level: usize,
    pub rest_since_bits: Option<u32>,
    pub entrenched: bool,
    pub last_hit: Option<(u32, u32)>,
    pub action_mask_morale_bits: Option<u32>,
    pub task: Option<TaskSnapshot>,
    pub task_order: Option<crate::world::Order>,
    pub task_think_bits: u32,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct ActorCombatSnapshot {
    pub initialized: bool,
    pub max_health_bits: u32,
    pub last_hit: Option<(u32, u32)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kingdom_hit_at_bits: Option<u32>,
    pub ready_at_bits: u32,
    pub next_think_bits: u32,
    pub queued_death: bool,
    pub died_at_bits: Option<u32>,
    pub dead_at_bits: u32,
    pub remove_at_bits: u32,
    pub last_damage: Option<(u32, Option<u32>)>,
    pub death_clip: Option<usize>,
    pub targeted: bool,
    pub defended_by: Vec<u32>,
    pub defender: DefenderSnapshot,
    pub performer_value_bits: u32,
    pub bombarding: Vec<BombardTargetSnapshot>,
    pub attacked_by: Vec<TargetRefSnapshot>,
    pub history: Vec<(u32, u32)>,
    pub roe_retry_at_bits: u32,
    pub turrets: Vec<TurretSnapshot>,
    pub performer: PerformerSnapshot,
    pub engage_target: Option<TargetRefSnapshot>,
    pub task: Option<TaskSnapshot>,
    pub task_order: Option<crate::world::Order>,
    pub task_think_bits: u32,
    pub aim: Option<AimSnapshot>,
    pub recharge_tick: Vec<u32>,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct CombatSnapshot {
    pub projectiles: Vec<ProjectileSnapshot>,
    /// Source, truck carrying the trailer, last-hit time and timeout bits.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub trailer_bombards: Vec<(TargetRefSnapshot, u32, u32, u32)>,
    pub orgs: Vec<OrgCombatSnapshot>,
    pub actors: Vec<ActorCombatSnapshot>,
}

/// Clone/serde mirror of `aa_world::queues::QueueSnapshot`.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct QueueSnapshotMirror {
    pub id: u8,
    pub deferred: bool,
    pub current: usize,
    pub last_end_bits: u32,
    pub buckets: Vec<Vec<(u64, u32)>>,
}

/// Bit-exact serde mirror of `crate::zones::Memory`.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MemorySnapshot {
    pub def: u32,
    pub pos_bits: [u32; 3],
    pub facing_bits: u32,
    pub kingdom: Option<u32>,
    pub health_bits: u32,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct FogSnapshot {
    pub mode: Option<u8>,
    pub width: i32,
    pub height: i32,
    pub tile_bits: u32,
    pub revision: u64,
    pub fog_on: bool,
    /// Per-tile fog word: bits 0..15 explored per kingdom, bits 16..31 visible per kingdom.
    pub tiles: Vec<u32>,
    /// Per-kingdom fog memory ghost records (`(actor_id, MemorySnapshot)`).
    pub memory: Vec<Vec<(u32, MemorySnapshot)>>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct SummonedSnapshot {
    pub org: bool,
    pub id: u32,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct CommanderSnapshot {
    pub general: Option<usize>,
    pub experience_bits: u32,
    pub maximum_bits: u32,
    pub last_use_bits: Vec<Option<u32>>,
    pub summoned: Vec<Vec<SummonedSnapshot>>,
    pub use_count: Vec<u32>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct EnchantmentSourceSnapshot {
    pub special_op: Option<(usize, usize, usize)>,
    pub weapon: Option<crate::special_ops::Enchantment>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct EnchantedSnapshot {
    pub target_org: bool,
    pub target_id: u32,
    pub kingdom: Option<u32>,
    pub source: EnchantmentSourceSnapshot,
    pub created_bits: u32,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct PendingOpSnapshot {
    pub kingdom: u32,
    pub general: usize,
    pub ability: usize,
    pub at_bits: u32,
    pub center_bits: [u32; 2],
    pub target: Option<(bool, u32)>,
    /// Projectile GTID, launch tick, and remaining lifetime in binary32.
    /// Older AA_STATE files carry just the absolute impact deadline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flight: Option<(u32, u32, u32)>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct ModsSnapshot {
    pub av_bits: u32,
    pub av_melee_bits: u32,
    pub av_ranged_bits: u32,
    pub dv_bits: u32,
    pub health_bits: u32,
    pub speed_bits: u32,
    pub recharge_bits: u32,
    pub resupply_bits: u32,
    pub resist_bits: Vec<u32>,
    pub immune: Vec<Option<String>>,
    pub ability_effects: Vec<(String, crate::special_ops::OpEffect)>,
    pub periodic_damage: Vec<(u32, u32)>,
    pub periodic_heal_bits: u32,
    pub periodic_heals_bits: Vec<u32>,
    pub flags: Vec<String>,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct SpecialOpsSnapshot {
    pub commanders: Vec<CommanderSnapshot>,
    pub enchantments: Vec<EnchantedSnapshot>,
    pub pending: Vec<PendingOpSnapshot>,
    pub mods: Vec<ModsSnapshot>,
    pub org_mods: Vec<ModsSnapshot>,
    pub uncontrollable: Vec<u32>,
    pub starting_experience_bits: Option<u32>,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct OrdersSnapshot {
    pub orgs: Vec<(u32, u8, Option<crate::world::Order>)>,
    pub next_aux_bits: Option<[u32; 2]>,
    pub move_onto: Vec<u32>,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct PlayerOrdersSnapshot {
    pub desired_formations: Vec<(u32, Option<usize>)>,
    pub current_formation: Vec<(u32, Option<usize>)>,
    pub rally_points: Vec<(u32, [u32; 2])>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct ObjectiveSnapshot {
    pub id: String,
    pub text: String,
    pub state: u32,
    pub primary: bool,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct TriggersSnapshot {
    pub mission_results: Vec<(u32, u32)>,
    pub trigger_states: Vec<(u32, String, bool)>,
    pub objectives: Vec<(u32, Vec<ObjectiveSnapshot>)>,
    pub counter_bits: Option<[u32; 2]>,
    pub cutscene: bool,
    pub weather: Option<String>,
    pub sun: Option<([[u32; 3]; 3], u32)>,
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct IdsSnapshot {
    pub next_slot: u16,
    pub highest_slot: i32,
    pub generations: Vec<u16>,
    pub kingdom_slots: Vec<(u32, usize)>,
    pub placed_gtids: Vec<(usize, u32)>,
    pub actor_gtids: Vec<(u32, u32)>,
    /// Absent from older AA_STATE files, where trailer lifetime was inferred.
    #[serde(default)]
    pub trailer_gtids: Option<Vec<(u32, u32)>>,
    pub org_gtids: Vec<(u32, u32)>,
    pub transient_gtids: Vec<(u32, u32)>,
}

fn snapshot_mods(m: &crate::special_ops::Mods) -> ModsSnapshot {
    ModsSnapshot {
        av_bits: m.av.to_bits(),
        av_melee_bits: m.av_melee.to_bits(),
        av_ranged_bits: m.av_ranged.to_bits(),
        dv_bits: m.dv.to_bits(),
        health_bits: m.health.to_bits(),
        speed_bits: m.speed.to_bits(),
        recharge_bits: m.recharge.to_bits(),
        resupply_bits: m.resupply.to_bits(),
        resist_bits: m.resist.iter().map(|v| v.to_bits()).collect(),
        immune: m.immune.clone(),
        ability_effects: m.ability_effects.clone(),
        periodic_damage: m.periodic_damage.iter().map(|&(t, v)| (t, v.to_bits())).collect(),
        periodic_heal_bits: m.periodic_heal.to_bits(),
        periodic_heals_bits: m.periodic_heals.iter().map(|v| v.to_bits()).collect(),
        flags: m.flags.clone(),
    }
}

impl LiveBattleState {
    /// Capture the full live state of `world` into a deterministic serializable snapshot.
    pub fn from_world(world: &crate::world::World) -> Self {
        let projectiles = world
            .combat
            .projectiles
            .iter()
            .map(|p| ProjectileSnapshot {
                event_kind: p.event_kind,
                shooter: p.shooter,
                weapon: p.weapon,
                target: p.target,
                origin_bits: [p.origin.x.to_bits(), p.origin.y.to_bits()],
                launched_tick: p.launched_tick,
                point_bits: [p.point.x.to_bits(), p.point.y.to_bits()],
                remaining_bits: p.remaining.to_bits(),
                gtid: p.thing.map(|g| g.raw()),
            })
            .collect();
        let org_combat = world
            .combat
            .orgs
            .iter()
            .map(|o| OrgCombatSnapshot {
                initialized: o.initialized,
                or_list_gtids: o.or_list.gtids.clone(),
                or_list_refreshed_bits: o.or_list.refreshed_bits,
                saved_morale_living: o.saved_morale_living,
                destroyed: o.destroyed,
                engage: o.engage.iter().map(|e| (e.target.into(), e.priority)).collect(),
                explicit: o.explicit.map(Into::into),
                kill_is_move: o.kill_is_move,
                resumed_kill_is_move: o.resumed_kill_is_move,
                move_is_kill: o.move_is_kill,
                saved_order: o.saved_order.clone(),
                auto_order: o.auto_order.clone(),
                pending_targets: o.pending_targets.iter().copied().map(Into::into).collect(),
                seen_order: o.seen_order.clone(),
                previous_order: o.previous_order.clone(),
                next_think_bits: o.next_think.to_bits(),
                next_sleep_think_bits: o.next_sleep_think.to_bits(),
                position_bits: [o.position.x.to_bits(), o.position.y.to_bits()],
                living: o.living,
                slots: o.slots,
                current_combat_value_bits: o.current_combat_value.to_bits(),
                maximum_combat_value_bits: o.maximum_combat_value.to_bits(),
                engaged_by: o.engaged_by.clone(),
                defended_by: o.defended_by.clone(),
                behavior_8d: o.behavior_8d,
                rescan_8e: o.rescan_8e,
                zoc_rescan: o.zoc_rescan,
                pending_rout: o.pending_rout,
                bombarding: o
                    .bombarding
                    .iter()
                    .map(|b| BombardTargetSnapshot { target: b.target.into(), at_bits: b.at.to_bits(), timeout_bits: b.timeout.to_bits() })
                    .collect(),
                attacked_by: o.attacked_by.iter().copied().map(Into::into).collect(),
                morale_max_bits: o.morale_max.to_bits(),
                breakpoint_bits: o.breakpoint.to_bits(),
                engaged_latch: o.engaged_latch,
                engage_latch: o.engage_latch,
                attack_efficiency_bits: o.attack_efficiency.to_bits(),
                attack_efficiency_desired_bits: o.attack_efficiency_desired.to_bits(),
                eff_actual_locked: o.eff_actual_locked,
                actual_eff_state: o.actual_eff_state,
                exhausted: o.exhausted,
                targeted_state: o.targeted_state,
                routing: o.routing.as_ref().map(|r| (r.since.to_bits(), r.destination.map(|d| [d.x.to_bits(), d.y.to_bits()]), r.next_think.to_bits())),
                reform: o.reform.as_ref().map(|r| (r.since.to_bits(), r.next_think.to_bits())),
                exhausted_state: o.exhausted_state,
                level: o.level,
                rest_since_bits: o.rest_since.map(f32::to_bits),
                entrenched: o.entrenched,
                last_hit: o.last_hit.map(|(a, t)| (a, t.to_bits())),
                action_mask_morale_bits: o.action_mask_morale.map(f32::to_bits),
                task: o.task.as_ref().map(Into::into),
                task_order: o.task_order.clone(),
                task_think_bits: o.task_think.to_bits(),
            })
            .collect();
        let actor_combat = world
            .combat
            .actors
            .iter()
            .map(|a| ActorCombatSnapshot {
                initialized: a.initialized,
                max_health_bits: a.max_health.to_bits(),
                last_hit: a.last_hit.map(|(s, t)| (s, t.to_bits())),
                kingdom_hit_at_bits: a.kingdom_hit_at.map(f32::to_bits),
                ready_at_bits: a.ready_at.to_bits(),
                next_think_bits: a.next_think.to_bits(),
                queued_death: a.queued_death,
                died_at_bits: a.died_at.map(f32::to_bits),
                dead_at_bits: a.dead_at.to_bits(),
                remove_at_bits: a.remove_at.to_bits(),
                last_damage: a.last_damage.map(|(amt, dt)| (amt.to_bits(), dt)),
                death_clip: a.death_clip,
                targeted: a.targeted,
                defended_by: a.defended_by.clone(),
                defender: DefenderSnapshot {
                    intruders: a.defender.intruders.iter().copied().map(Into::into).collect(),
                    targets: a.defender.targets.clone(),
                    engaged: a.defender.engaged.iter().map(|&(id, t)| (id, t.into())).collect(),
                },
                performer_value_bits: a.performer_value.to_bits(),
                bombarding: a
                    .bombarding
                    .iter()
                    .map(|b| BombardTargetSnapshot { target: b.target.into(), at_bits: b.at.to_bits(), timeout_bits: b.timeout.to_bits() })
                    .collect(),
                attacked_by: a.attacked_by.iter().copied().map(Into::into).collect(),
                history: a.history.iter().map(|&(t, amt)| (t.to_bits(), amt.to_bits())).collect(),
                roe_retry_at_bits: a.roe_retry_at.to_bits(),
                turrets: a
                    .turrets
                    .iter()
                    .map(|t| TurretSnapshot {
                        yaw_bits: t.yaw.to_bits(),
                        prev_bits: t.prev.to_bits(),
                        last_used_bits: t.last_used.to_bits(),
                        active: t.active,
                        aim_bits: t.aim.map(|p| [p.x.to_bits(), p.y.to_bits()]),
                    })
                    .collect(),
                performer: PerformerSnapshot {
                    state: a.performer.state.clone(),
                    current: a.performer.current,
                    last_ability: a.performer.last_ability,
                },
                engage_target: a.engage_target.map(Into::into),
                task: a.task.as_ref().map(Into::into),
                task_order: a.task_order.clone(),
                task_think_bits: a.task_think.to_bits(),
                aim: a.aim.map(|aim| match aim {
                    crate::combat::tasks::Aim::Point(p) => AimSnapshot { kind: 0, actor: None, point_bits: Some([p.x.to_bits(), p.y.to_bits()]) },
                    crate::combat::tasks::Aim::Actor(id) => AimSnapshot { kind: 1, actor: Some(id), point_bits: None },
                    crate::combat::tasks::Aim::Repair(id) => AimSnapshot { kind: 2, actor: Some(id), point_bits: None },
                }),
                recharge_tick: a.recharge_tick.clone(),
            })
            .collect();
        let fog = FogSnapshot {
            mode: world.fog.mode.map(|m| match m {
                crate::fog::FogMode::None => 0,
                crate::fog::FogMode::Explored => 1,
                crate::fog::FogMode::Full => 2,
            }),
            width: world.fog.width,
            height: world.fog.height,
            tile_bits: world.fog.tile.to_bits(),
            revision: world.fog.revision,
            fog_on: world.fog.engine.as_ref().is_none_or(|e| e.parts.fog_on),
            tiles: world.fog.engine.as_ref().map_or_else(Vec::new, |e| e.map.tiles.iter().map(|t| t.fog).collect()),
            memory: world
                .fog
                .engine
                .as_ref()
                .map_or_else(Vec::new, |e| {
                    e.parts
                        .memory
                        .iter()
                        .map(|m| {
                            m.iter()
                                .map(|(&a, mem)| {
                                    (
                                        a,
                                        MemorySnapshot {
                                            def: mem.def,
                                            pos_bits: [mem.pos.x.to_bits(), mem.pos.y.to_bits(), mem.pos.z.to_bits()],
                                            facing_bits: mem.facing.to_bits(),
                                            kingdom: mem.kingdom,
                                            health_bits: mem.health.to_bits(),
                                        },
                                    )
                                })
                                .collect()
                        })
                        .collect()
                }),
        };
        let doodad_breakable = world
            .books
            .doodad_breakable
            .iter()
            .map(|(&idx, bw)| {
                (
                    idx,
                    [
                        bw.state,
                        bw.time.to_bits(),
                        bw.grow_start.to_bits(),
                        bw.direction[0].to_bits(),
                        bw.direction[1].to_bits(),
                        bw.scale.to_bits(),
                    ],
                )
            })
            .collect();
        let special_ops = SpecialOpsSnapshot {
            commanders: world
                .special_ops
                .commanders
                .iter()
                .map(|c| CommanderSnapshot {
                    general: c.general,
                    experience_bits: c.experience.to_bits(),
                    maximum_bits: c.maximum.to_bits(),
                    last_use_bits: c.last_use.iter().map(|t| t.map(f32::to_bits)).collect(),
                    summoned: c
                        .summoned
                        .iter()
                        .map(|list| {
                            list.iter()
                                .map(|s| match *s {
                                    crate::special_ops::Summoned::Actor(a) => SummonedSnapshot { org: false, id: a },
                                    crate::special_ops::Summoned::Org(o) => SummonedSnapshot { org: true, id: o },
                                })
                                .collect()
                        })
                        .collect(),
                    use_count: c.use_count.clone(),
                })
                .collect(),
            enchantments: world
                .special_ops
                .enchantments
                .iter()
                .map(|e| {
                    let (target_org, target_id) = match e.target {
                        crate::special_ops::OpTarget::Org(o) => (true, o),
                        crate::special_ops::OpTarget::Actor(a) => (false, a),
                    };
                    let source = match &e.source {
                        crate::special_ops::EnchantmentSource::SpecialOp { general, ability, effect } => {
                            EnchantmentSourceSnapshot { special_op: Some((*general, *ability, *effect)), weapon: None }
                        }
                        crate::special_ops::EnchantmentSource::Weapon(enc) => {
                            EnchantmentSourceSnapshot { special_op: None, weapon: Some((**enc).clone()) }
                        }
                    };
                    EnchantedSnapshot { target_org, target_id, kingdom: e.kingdom, source, created_bits: e.created.to_bits() }
                })
                .collect(),
            pending: world
                .special_ops
                .pending
                .iter()
                .map(|p| (p, None))
                .chain(world.special_ops.flights.iter().map(|(&id, f)| {
                    (&f.effect, Some((id, f.launched_tick, f.remaining.to_bits())))
                }))
                .map(|(p, flight)| match *p {
                    crate::special_ops::Pending::Impact { kingdom, general, ability, at, center, target } => PendingOpSnapshot {
                        flight,
                        kingdom,
                        general,
                        ability,
                        at_bits: at.to_bits(),
                        center_bits: [center.x.to_bits(), center.y.to_bits()],
                        target: target.map(|t| match t {
                            crate::special_ops::OpTarget::Org(o) => (true, o),
                            crate::special_ops::OpTarget::Actor(a) => (false, a),
                        }),
                    },
                })
                .collect(),
            mods: world.special_ops.mods.iter().map(snapshot_mods).collect(),
            org_mods: world.special_ops.org_mods.iter().map(snapshot_mods).collect(),
            uncontrollable: world.special_ops.uncontrollable.clone(),
            starting_experience_bits: world.special_ops.starting_experience.map(f32::to_bits),
        };
        let orders = OrdersSnapshot {
            orgs: world
                .orders
                .orgs
                .iter()
                .map(|(&o, m)| match m {
                    crate::orders::MindState::Guard => (o, 0, None),
                    crate::orders::MindState::Retreat { order } => (o, 1, Some(order.clone())),
                    crate::orders::MindState::Explore => (o, 2, None),
                })
                .collect(),
            next_aux_bits: world.orders.next_aux.map(|v| [v.x.to_bits(), v.y.to_bits()]),
            move_onto: world.orders.move_onto.clone(),
        };
        let desired_formations = world
            .orgs
            .iter()
            .filter(|o| o.alive)
            .map(|o| (o.id, crate::player_orders::desired_formation(world, o.id)))
            .collect();
        let current_formation = world.player_orders.current_formation.iter().map(|(&o, &f)| (o, f)).collect();
        let rally_points = world
            .actors
            .iter()
            .filter_map(|a| crate::player_orders::rally_point(world, a.id).map(|p| (a.id, [p.x.to_bits(), p.y.to_bits()])))
            .collect();
        let player_orders = PlayerOrdersSnapshot { desired_formations, current_formation, rally_points };
        let mission_results = world
            .kingdoms
            .iter()
            .map(|k| (k.id, crate::triggers::mission_result(world, k.id)))
            .collect();
        let objectives = world
            .kingdoms
            .iter()
            .map(|k| {
                let list = crate::triggers::objectives(world, k.id)
                    .into_iter()
                    .map(|o| ObjectiveSnapshot { id: o.key, text: o.text, state: o.state, primary: o.primary })
                    .collect();
                (k.id, list)
            })
            .collect();
        let triggers = TriggersSnapshot {
            mission_results,
            trigger_states: crate::triggers::trigger_states(world),
            objectives,
            counter_bits: crate::triggers::counter(world).map(|(a, b)| [a.to_bits(), b.to_bits()]),
            cutscene: crate::triggers::cutscene(world),
            weather: crate::triggers::weather(world),
            sun: crate::triggers::sun(world).map(|(c, a)| (c.map(|row| row.map(f32::to_bits)), a.to_bits())),
            notes: world.triggers.notes.clone(),
        };
        let highest = world.ids.highest_slot().max(0) as u32;
        let generations = (0..highest).map(|s| world.ids.generation_at(s as u16)).collect();
        let kingdom_slots = world
            .kingdoms
            .iter()
            .filter_map(|k| world.ids.kingdom_slot(k.id).map(|s| (k.id, s)))
            .collect();
        let mut placed_gtids = Vec::new();
        let mut actor_gtids = Vec::new();
        let mut trailer_gtids = Vec::new();
        let mut org_gtids = Vec::new();
        let mut transient_gtids = Vec::new();
        for (gtid, thing) in world.ids.iter() {
            match thing {
                crate::ids::Thing::Placed(i) => placed_gtids.push((i, gtid.raw())),
                crate::ids::Thing::Actor(a) => actor_gtids.push((a, gtid.raw())),
                crate::ids::Thing::Trailer(a) => trailer_gtids.push((a, gtid.raw())),
                crate::ids::Thing::Org(o) => org_gtids.push((o, gtid.raw())),
                crate::ids::Thing::Transient(def) => transient_gtids.push((gtid.raw(), def)),
                _ => {}
            }
        }
        let ids = IdsSnapshot {
            next_slot: world.ids.next_slot(),
            highest_slot: world.ids.highest_slot(),
            generations,
            kingdom_slots,
            placed_gtids,
            actor_gtids,
            trailer_gtids: Some(trailer_gtids),
            org_gtids,
            transient_gtids,
        };
        let mut books = world.books.clone();
        let group_offset_bits: Vec<(u32, [u32; 3])> = books
            .groups
            .iter_mut()
            .map(|(&id, m)| {
                let bits = m.offset.map(f32::to_bits);
                for v in &mut m.offset {
                    if !v.is_finite() {
                        *v = 0.0;
                    }
                }
                (id, bits)
            })
            .collect();
        for kb in &mut books.kingdoms {
            for snap in &mut kb.statistics.snapshots {
                for v in snap
                    .production
                    .iter_mut()
                    .chain(&mut snap.scores)
                    .chain(&mut snap.rates)
                    .chain(&mut snap.derived)
                    .chain(std::iter::once(&mut snap.word_134))
                {
                    if !v.is_finite() {
                        *v = 0.0;
                    }
                }
            }
        }
        Self {
            version: AA_STATE_VERSION,
            session_started: world.session_started,
            tick: world.tick,
            time_bits: world.time.to_bits(),
            clock: [world.clock.tick, world.clock.begin.0, world.clock.end.0, world.clock.step.0],
            rng_state: world.native_rng.state,
            winner: world.winner,
            events: world.events.clone(),
            sai_orders: world.sai_orders.clone(),
            kingdoms: world.kingdoms.clone(),
            actors: world.actors.clone(),
            orgs: world.orgs.clone(),
            books,
            group_offset_bits,
            doodad_breakable,
            combat: CombatSnapshot {
                projectiles,
                trailer_bombards: world.combat.trailer_bombards.iter().map(|e| (e.source.into(), e.truck, e.at.to_bits(), e.timeout.to_bits())).collect(),
                orgs: org_combat,
                actors: actor_combat,
            },
            fog,
            queues: world
                .sched
                .queues
                .snapshot()
                .into_iter()
                .map(|q| QueueSnapshotMirror {
                    id: q.id,
                    deferred: matches!(q.kind, aa_world::queues::Kind::Deferred),
                    current: q.current,
                    last_end_bits: q.last_end_bits,
                    buckets: q.buckets,
                })
                .collect(),
            special_ops,
            orders,
            player_orders,
            triggers,
            ids,
        }
    }

    pub fn encode(&self) -> Result<Vec<u8>, String> {
        serde_json::to_vec(self).map_err(|e| format!("encode AA_STATE: {e}"))
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        let state: Self = serde_json::from_slice(bytes).map_err(|e| format!("decode AA_STATE: {e}"))?;
        if state.version != AA_STATE_VERSION {
            return Err(format!("unsupported AA_STATE version {} (expected {AA_STATE_VERSION})", state.version));
        }
        Ok(state)
    }
}

/// Save a live battle `world` into a complete TGCK v2 `.RSG` archive, updating 14 live
/// native chunks (`GWORLD`, `TERRAIN`, `HEIGHT_MAP`, `MOUNTAIN_HEIGHT_MAP`, `IDMGR`,
/// `TEAMS`, `OBJECTIVES`, `KINGDOMS`, `DYNAMIC_THINGS`, `DYNAMIC_THINGS_INDEX`,
/// `TRIGGERS`, `DENIZEN_GROUPS`, `SUN`, `UPDATABLES`) from the world while preserving
/// the remaining static/map chunks from `base_rsg`, and appending the [`AA_STATE_CHUNK`]
/// chunk for full deterministic continuation across save -> load -> `step()`.
pub fn save_rsg(world: &crate::world::World, base_rsg: &[u8]) -> Result<Vec<u8>, String> {
    let archive = MapArchive::from_bytes(base_rsg.to_vec()).map_err(|e| format!("base RSG: {e}"))?;
    let loaded_gworld = archive
        .decode_chunk("GWORLD", 1 << 30)
        .ok()
        .and_then(|c| WorldState::decode(&c).ok())
        .and_then(|s| GworldWords::of_state(&s))
        .unwrap_or(GworldWords {
            stream: world.native_rng.state,
            tick: world.clock.tick,
            begin: world.clock.begin.0,
            end: world.clock.end.0,
            step: world.clock.step.0,
            next_gplayer_id: 0,
            next_camera_id: 0,
            next_area_id: 0,
            next_structure_queue_item_id: world.books.next_item,
            map_status: 2,
            mission_state: if world.winner.is_some() {
                MISSION_ENDED
            } else if world.session_started {
                MISSION_RUNNING
            } else {
                0
            },
        });
    let gworld = GworldWords::of_world(world, &loaded_gworld).encode();
    let terrain = archive
        .decode_chunk("TERRAIN", 1 << 30)
        .ok()
        .and_then(|c| TerrainChunkWriter::decode(&c))
        .and_then(|t| t.of_world(world).encode());
    let base_hm = archive
        .decode_chunk("HEIGHT_MAP", 1 << 30)
        .ok()
        .and_then(|c| HeightMapChunk::decode(&c.bytes));
    let height_map = HeightMapChunk::of_world(world, base_hm.as_ref(), false).encode();
    let base_mhm = archive
        .decode_chunk("MOUNTAIN_HEIGHT_MAP", 1 << 30)
        .ok()
        .and_then(|c| HeightMapChunk::decode(&c.bytes));
    let mountain_height_map = HeightMapChunk::of_world(world, base_mhm.as_ref(), true).encode();
    let idmgr = IdmgrWords::of_world(world).encode().ok_or("IDMGR generation count mismatch")?;
    let teams = archive
        .decode_chunk("TEAMS", 1 << 30)
        .ok()
        .and_then(|c| TeamsChunk::decode(&c))
        .map(|t| t.of_world(world).encode());
    let base_obj = archive
        .decode_chunk("OBJECTIVES", 1 << 30)
        .ok()
        .and_then(|c| ObjectivesChunk::decode(&c.bytes));
    let objectives = ObjectivesChunk::of_world(world, base_obj.as_ref()).encode();
    let kingdoms = archive
        .decode_chunk("KINGDOMS", 1 << 30)
        .ok()
        .and_then(|c| KingdomsChunk::decode(&c, GWORLD_VERSION))
        .and_then(|k| k.of_world(world).ok())
        .and_then(|k| k.encode());
    let things = ThingsChunk::decode(&archive).map(|t| t.of_world(world, GWORLD_VERSION));
    let triggers = archive
        .decode_chunk("TRIGGERS", 1 << 30)
        .ok()
        .and_then(|c| TriggersChunk::decode(&c.bytes))
        .map(|t| t.of_world(world).encode());
    let denizen_groups = DenizenGroupsChunk::of_world(world).encode();
    let base_sun = archive
        .decode_chunk("SUN", 1 << 30)
        .ok()
        .and_then(|c| SunChunk::decode(&c.bytes));
    let sun = SunChunk::of_world(world, base_sun.as_ref()).encode();
    let base_table = archive
        .decode_chunk("UPDATABLES", 1 << 30)
        .ok()
        .and_then(|c| UpdatablesChunk::decode(&c.bytes))
        .map_or(1, |u| u.table_count);
    let updatables = UpdatablesChunk::of_world(world, base_table).encode();

    let mut chunks = Vec::with_capacity(CHUNKS.len() + 1);
    for (name, _) in CHUNKS {
        let bytes = match name {
            "GWORLD" => gworld.clone(),
            "TERRAIN" if terrain.is_some() => terrain.clone().unwrap_or_default(),
            "HEIGHT_MAP" if height_map.is_some() => height_map.clone().unwrap_or_default(),
            "MOUNTAIN_HEIGHT_MAP" if mountain_height_map.is_some() => mountain_height_map.clone().unwrap_or_default(),
            "IDMGR" => idmgr.clone(),
            "TEAMS" if teams.is_some() => teams.clone().unwrap_or_default(),
            "OBJECTIVES" => objectives.clone(),
            "KINGDOMS" if kingdoms.is_some() => kingdoms.clone().unwrap_or_default(),
            "DYNAMIC_THINGS" if things.is_some() => things.as_ref().map(|t| t.data.clone()).unwrap_or_default(),
            "DYNAMIC_THINGS_INDEX" if things.is_some() => things.as_ref().map(|t| t.index.clone()).unwrap_or_default(),
            "TRIGGERS" if triggers.is_some() => triggers.clone().unwrap_or_default(),
            "DENIZEN_GROUPS" => denizen_groups.clone(),
            "SUN" => sun.clone(),
            "UPDATABLES" => updatables.clone(),
            _ => archive.decode_chunk(name, 1 << 30).map(|c| c.bytes).unwrap_or_default(),
        };
        chunks.push((name.to_string(), bytes));
    }
    let aa_state = LiveBattleState::from_world(world).encode()?;
    chunks.push((AA_STATE_CHUNK.to_string(), aa_state));
    Ok(write_tgck(&chunks))
}

/// Save a live battle `world` (including synthetic test worlds that have no base `.RMP`
/// / `.RSG` archive) into a valid TGCK v2 `.RSG` archive containing 11 native live
/// chunks (`GWORLD`, `TERRAIN`, `HEIGHT_MAP`, `MOUNTAIN_HEIGHT_MAP`, `IDMGR`, `TEAMS`,
/// `OBJECTIVES`, `TRIGGERS`, `DENIZEN_GROUPS`, `SUN`, `UPDATABLES`) plus [`AA_STATE_CHUNK`].
pub fn save_rsg_minimal(world: &crate::world::World) -> Result<Vec<u8>, String> {
    let gworld = GworldWords {
        stream: world.native_rng.state,
        tick: world.clock.tick,
        begin: world.clock.begin.0,
        end: world.clock.end.0,
        step: world.clock.step.0,
        next_gplayer_id: 0,
        next_camera_id: 0,
        next_area_id: 0,
        next_structure_queue_item_id: world.books.next_item,
        map_status: 2,
        mission_state: if world.winner.is_some() {
            MISSION_ENDED
        } else if world.session_started {
            MISSION_RUNNING
        } else {
            0
        },
    }
    .encode();
    let terrain = TerrainChunkWriter::from_world(world).encode().ok_or("TERRAIN encode failed")?;
    let height_map = HeightMapChunk::of_world(world, None, false).encode().ok_or("HEIGHT_MAP encode failed")?;
    let mountain_height_map = HeightMapChunk::of_world(world, None, true).encode().ok_or("MOUNTAIN_HEIGHT_MAP encode failed")?;
    let idmgr = IdmgrWords::of_world(world).encode().ok_or("IDMGR generation count mismatch")?;
    let teams = TeamsChunk::from_world(world).encode();
    let objectives = ObjectivesChunk::of_world(world, None).encode();
    let triggers = TriggersChunk::empty().encode();
    let denizen_groups = DenizenGroupsChunk::of_world(world).encode();
    let sun = SunChunk::of_world(world, None).encode();
    let updatables = UpdatablesChunk::of_world(world, 1).encode();
    let aa_state = LiveBattleState::from_world(world).encode()?;
    Ok(write_tgck(&[
        ("GWORLD".to_string(), gworld),
        ("TERRAIN".to_string(), terrain),
        ("HEIGHT_MAP".to_string(), height_map),
        ("MOUNTAIN_HEIGHT_MAP".to_string(), mountain_height_map),
        ("IDMGR".to_string(), idmgr),
        ("TEAMS".to_string(), teams),
        ("OBJECTIVES".to_string(), objectives),
        ("TRIGGERS".to_string(), triggers),
        ("DENIZEN_GROUPS".to_string(), denizen_groups),
        ("SUN".to_string(), sun),
        ("UPDATABLES".to_string(), updatables),
        (AA_STATE_CHUNK.to_string(), aa_state),
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use aa_mapworld::{Chunk, ChunkDirectory, MapArchive, SourceIdentity, archive::Encoding};

    fn chunk(name: &str, bytes: Vec<u8>) -> Chunk {
        Chunk {
            map_source: SourceIdentity::of(&[]),
            directory: ChunkDirectory {
                name: name.into(),
                directory_ordinal: 0,
                packed_offset: 12,
                packed_bytes: bytes.len() as u64,
                source_timestamp: 0,
                decoded_bytes: bytes.len() as u64,
            },
            payload_source: SourceIdentity::of(&bytes),
            encoding: Encoding::Raw,
            bytes,
        }
    }

    fn sample() -> GworldWords {
        GworldWords {
            stream: 0x9ea4_d5b9,
            tick: 0x0001_45a0,
            begin: 0x45a2_cf80,
            end: 0x45a2_d000,
            step: 0x3d80_0000,
            next_gplayer_id: 0,
            next_camera_id: 0,
            next_area_id: 0,
            next_structure_queue_item_id: 0x2bc,
            map_status: 2,
            mission_state: MISSION_RUNNING,
        }
    }

    /// What is written reads back with the loader's port as the same words.
    #[test]
    fn gworld_reads_back() {
        let words = sample();
        let bytes = words.encode();
        assert_eq!(bytes.len(), 48);
        let state = WorldState::decode(&chunk("GWORLD", bytes)).unwrap();
        assert_eq!(state.version, GWORLD_VERSION);
        assert!(state.trailing.is_empty());
        assert_eq!(GworldWords::of_state(&state), Some(words));
    }

    #[test]
    fn idmgr_reads_back() {
        let words = IdmgrWords { next_slot: 0x1e01, highest_slot: 3, generations: vec![0, 2, 0] };
        let state = IdManagerState::decode(&chunk("IDMGR", words.encode().unwrap())).unwrap();
        assert_eq!(state.capacity, IDMGR_CAPACITY);
        assert_eq!(IdmgrWords::of_state(&state), words);
        let short = IdmgrWords { generations: vec![0, 2], ..words };
        assert_eq!(short.encode(), None);
    }

    #[test]
    fn misc_data_reads_back() {
        let units = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        let data = MiscData {
            entries: vec![(units("namelist_northafrica"), 72), (units("namelist_northafrica"), 63)],
            word_278: 5,
            text_290: units("x"),
            texts_294: vec![units("a"), Vec::new()],
            pair_27c: Some([1, 2]),
        };
        let bytes = data.encode();
        assert_eq!(MiscData::decode(&bytes), Some(data));
        assert_eq!(MiscData::decode(&bytes[..bytes.len() - 1]), None);
        let empty = MiscData::default().encode();
        assert_eq!(empty, [0u8; 15]);
        assert_eq!(MiscData::decode(&empty), Some(MiscData::default()));
    }

    #[test]
    fn height_maps_terrain_objectives_triggers_denizen_groups_and_sun_read_back() {
        // HEIGHT_MAP + MOUNTAIN_HEIGHT_MAP
        let hm = HeightMapChunk {
            version: 1,
            minimum_bits: (-10.0f32).to_bits(),
            maximum_bits: 50.0f32.to_bits(),
            default_bits: 0,
            resolution_bits: 2,
            heights: vec![0.0f32.to_bits(), 1.5f32.to_bits(), (-2.0f32).to_bits(), 3.25f32.to_bits()],
            sample_flags: vec![0, 1, 0, 255],
            trailing: vec![1],
        };
        let enc = hm.encode().unwrap();
        assert_eq!(HeightMapChunk::decode(&enc), Some(hm));

        // TERRAIN v7
        let terrain = TerrainChunkWriter {
            version: 7,
            resolution_bits: 2,
            biome_utf16: units("temperate_grassland"),
            palette_utf16: vec![units("grass_a"), units("road_b")],
            tile_count: 2,
            serialized_stride: 8,
            serialized_tile_bytes: vec![0, 0, 0x05, 0x00, 0, 0, 0, 0, 1, 0, 0x03, 0x00, 0, 0, 1, 0],
            pending_auxiliary_bytes: vec![0xAA, 0xBB],
        };
        let tbytes = terrain.encode().unwrap();
        assert_eq!(TerrainChunkWriter::decode(&chunk("TERRAIN", tbytes)), Some(terrain));

        // OBJECTIVES
        let obj = ObjectivesChunk {
            entries: vec![
                SavedObjective {
                    version: 0,
                    name: units("obj_hold_berlin"),
                    display_key: units("obj_key_1"),
                    display_text: Some(units("Hold Berlin")),
                    flag_10: 1,
                },
                SavedObjective {
                    version: 0,
                    name: units("obj_hidden"),
                    display_key: Vec::new(),
                    display_text: None,
                    flag_10: 0,
                },
            ],
            word_25c: 7,
        };
        let obytes = obj.encode();
        assert_eq!(ObjectivesChunk::decode(&obytes), Some(obj));

        // TRIGGERS (empty v5 & populated v5)
        let trig = TriggersChunk::from_manager(aa_triggers::decode::SavedManager {
            next_id: 2,
            triggers: vec![aa_triggers::decode::Trigger {
                source: aa_triggers::decode::Span { offset: 0, length: 0 },
                id: 1,
                mode: 0,
                enabled: 1,
                repeat: 0,
                activation_bits: 0,
                name: units("Intro"),
                description: Vec::new(),
                word_2c: 0,
                events: Vec::new(),
                conditions: Vec::new(),
                actions: Vec::new(),
            }],
            variables: vec![aa_triggers::decode::Variable {
                name: units("flag_a"),
                bits: 1.0f32.to_bits(),
            }],
            strings: vec![units("hello")],
        });
        let trbytes = trig.encode();
        assert_eq!(TriggersChunk::decode(&trbytes), Some(trig));

        // DENIZEN_GROUPS (including extra linked escort group beyond header_count)
        let dg = DenizenGroupsChunk {
            header_count: 1,
            groups: vec![
                SavedDenizenGroup {
                    id: 0x100,
                    version: 2,
                    members: vec![0x1001, 0x1002],
                    offset_bits: [1.0f32.to_bits(), (-1.0f32).to_bits(), 0],
                    mode: 0x10,
                    base_gtid: 0x55,
                    linked_group: 0x200,
                    word_2c: 0,
                    word_30: u32::MAX,
                },
                SavedDenizenGroup {
                    id: 0x200,
                    version: 2,
                    members: Vec::new(),
                    offset_bits: [0xFFC0_0000; 3],
                    mode: 0x80,
                    base_gtid: 0x55,
                    linked_group: 0x100,
                    word_2c: 0,
                    word_30: u32::MAX,
                },
            ],
        };
        let dgbytes = dg.encode();
        assert_eq!(DenizenGroupsChunk::decode(&dgbytes), Some(dg));

        // SUN (v2 134 bytes)
        let sun = SunChunk {
            direction: [0x3f00_0000, 0xbf00_0000, 0x3f80_0000],
            current_colors: [[0x3f80_0000; 3], [0x3f00_0000; 3], [0x3e80_0000; 3]],
            target_colors: [[0x3f80_0000; 3], [0x3f00_0000; 3], [0x3e80_0000; 3]],
            current_dimmer: 0x3f40_0000,
            target_dimmer: 0x3f40_0000,
            ..SunChunk::default()
        };
        let sbytes = sun.encode();
        assert_eq!(sbytes.len(), 134);
        assert_eq!(SunChunk::decode(&sbytes), Some(sun));
    }

    /// Every component writer against `aa_mapworld`'s reader of the same slot, at the
    /// newest version the reader takes (where the most optional words are present) and
    /// at an older one where a version adds or drops words.
    #[test]
    fn components_read_back() {
        use aa_mapworld::saved_components::*;
        let u = |id| UpdatablePayload { version: 1, serialized_id: Some(id) };
        let words = |v: &[u32]| CountedList { serialized_count: v.len() as u32, values: v.to_vec() };
        let ability = aa_mapworld::kingdoms::AbilityState { version: 1, word_0c: 1, word_10: 0xff7f_ffff, word_14: 3, byte_18: 1, words: Some(words(&[7, 8])) };
        let cases: Vec<(u8, SavedComponent)> = vec![
            (0, SavedComponent::Body(BodyPayload { version: 4, updatable: Some(u(9)), dying_started_bits: Some(0xbf80_0000), health_multiplier_bits: 0x3f40_0000, sink_duration_bits: Some(5), last_heal_time_bits: Some(6) })),
            (0, SavedComponent::Body(BodyPayload { version: 1, updatable: None, dying_started_bits: Some(1), health_multiplier_bits: 0x3f80_0000, sink_duration_bits: None, last_heal_time_bits: None })),
            (
                3,
                SavedComponent::Mover(MoverPayload {
                    updatable: u(3),
                    version: 8,
                    vector_10: [1, 2, 3],
                    word_20: 4,
                    word_24: 5,
                    speed_multiplier_bits: Some(0x3f80_0000),
                    legacy_vector: None,
                    word_44: 6,
                    word_48: 7,
                    byte_4c: None,
                    byte_54: Some(1),
                    vector_38: Some([8, 9, 10]),
                    word_50: Some(11),
                    byte_56: Some(0),
                    word_58: Some(12),
                    byte_5c: Some(1),
                    vector_60: Some([13, 14, 15]),
                    byte_6c: Some(0),
                    vector_70: Some([16, 17, 18]),
                    vector_7c: Some([19, 20, 21]),
                }),
            ),
            (
                3,
                SavedComponent::Mover(MoverPayload {
                    updatable: UpdatablePayload { version: 0, serialized_id: None },
                    version: 3,
                    vector_10: [1, 2, 3],
                    word_20: 4,
                    word_24: 5,
                    speed_multiplier_bits: None,
                    legacy_vector: Some([6, 7, 8]),
                    word_44: 9,
                    word_48: 10,
                    byte_4c: Some(1),
                    byte_54: Some(0),
                    vector_38: Some([11, 12, 13]),
                    word_50: Some(14),
                    byte_56: None,
                    word_58: None,
                    byte_5c: None,
                    vector_60: None,
                    byte_6c: None,
                    vector_70: None,
                    vector_7c: None,
                }),
            ),
            (
                2,
                SavedComponent::Character(CharacterPayload {
                    updatable: u(4),
                    version: 2,
                    word_28: 1,
                    legacy_word: None,
                    animation_kind: -1,
                    animation_index: 3,
                    animation_version: 0,
                    elapsed_bits: 5,
                    resumed_at_bits: 6,
                    rate_bits: 7,
                    active_byte: 1,
                    variant: Some(-1),
                }),
            ),
            (
                15,
                SavedComponent::Construction(ConstructionPayload {
                    updatable: u(5),
                    version: 1,
                    words_10: words(&[1, 2, 3]),
                    words_1c: Some(words(&[4])),
                    reference_28_utf16: Some(Vec::new()),
                    legacy_upgrade_words: None,
                }),
            ),
            (
                5,
                SavedComponent::Performer(PerformerPayload {
                    updatable: u(6),
                    version: 9,
                    word_10: 1,
                    multiplier_20: 2,
                    word_28: 3,
                    words_2c_30: [4, 5],
                    ability_index: -1,
                    words_3c_40: [6, 7],
                    states: CountedList {
                        serialized_count: 1,
                        values: vec![PerformerStateEntry { words_00_04: [8, 9], word_08: Some(10), present_byte: Some(1), words_10_14: Some([11, 12]), word_18: Some(13) }],
                    },
                    word_58: 14,
                    word_44: Some(15),
                    abilities: CountedList { serialized_count: 1, values: vec![ability.clone()] },
                    byte_5c: Some(0),
                }),
            ),
            (
                10,
                SavedComponent::Denizen(DenizenPayload {
                    updatable: u(7),
                    version: 4,
                    byte_20: Some(1),
                    byte_21: Some(0),
                    occupants: Some(CountedList { serialized_count: 1, values: vec![[1, 2]] }),
                    word_34: Some(3),
                    handles: Some(words(&[4, 5])),
                    command_count: Some(0),
                }),
            ),
            (11, SavedComponent::Supply(SupplyPayload { version: 2, updatable: Some(u(8)), amount_multiplier_bits: Some(0x3f00_0000), word_1c: Some(1) })),
            (11, SavedComponent::Supply(SupplyPayload { version: 0, updatable: None, amount_multiplier_bits: None, word_1c: None })),
            (16, SavedComponent::Recruit(RecruitPayload { updatable: u(9), version: 3, byte_1c: Some(1), words_14: Some([1, 2]), legacy: None })),
            (
                16,
                SavedComponent::Recruit(RecruitPayload {
                    updatable: u(9),
                    version: 2,
                    byte_1c: Some(0),
                    words_14: None,
                    legacy: Some(LegacyRecruitQueue { serialized_count: 1, items: vec![(units("a"), 0)], word_after: 3, byte_v2: Some(1) }),
                }),
            ),
            (
                20,
                SavedComponent::Defender(DefenderPayload {
                    updatable: u(10),
                    version: 2,
                    abilities: Some(CountedList { serialized_count: 1, values: vec![ability] }),
                    pairs: Some(CountedList { serialized_count: 1, values: vec![[1, 2]] }),
                }),
            ),
            (21, SavedComponent::Research(ResearchPayload { updatable: u(11), version: 0, references: CountedList { serialized_count: 1, values: vec![units("prop")] } })),
            (25, SavedComponent::Lair { updatable: u(12), version: 0, words: words(&[1]), word_1c: 2, word_20: 3 }),
            (29, SavedComponent::City { updatable: u(13), version: 1, words: Some(words(&[1, 2])) }),
            (
                13,
                SavedComponent::Structure(StructurePayload {
                    version: 13,
                    updatable: Some(u(14)),
                    discarded_object_handle: 0,
                    legacy_reference_count: None,
                    queue_count: Some(0),
                    word_20: Some(1),
                    word_2c: Some(2),
                    word_24: Some(0x7f7f_ffff),
                    word_28: Some(u32::MAX),
                    word_34: Some(3),
                }),
            ),
            (6, SavedComponent::Properties(PropertiesPayload { updatable: u(15), version: 1, property_classes: vec![u32::MAX, u32::MAX] })),
            (9, SavedComponent::UpdatableOnly { updatable: u(16), version: 0 }),
            (17, SavedComponent::Experience { version: 0, word_08: 0x4000_0000 }),
            (8, SavedComponent::Element { version: 3, updatable: Some(u(17)), legacy_byte: None, history_count: Some(0) }),
            (8, SavedComponent::Element { version: 1, updatable: Some(u(17)), legacy_byte: Some(1), history_count: None }),
            (19, SavedComponent::MobileDeployment { updatable: u(18), version: 2, word_10: 1, word_14: Some(2), discarded_resources: Some(vec![3, 4]) }),
        ];
        for (slot, c) in cases {
            let mut out = Out::default();
            out.component(&c).unwrap_or_else(|| panic!("slot {slot} refused"));
            let (back, n) = SavedComponent::decode_prefix(slot, &out.0).unwrap_or_else(|e| panic!("slot {slot}: {e}"));
            assert_eq!(n, out.0.len(), "slot {slot}");
            assert_eq!(back, c, "slot {slot}");
        }
        // What the reader refuses is refused here too.
        let busy = SavedComponent::Element { version: 3, updatable: None, legacy_byte: None, history_count: Some(1) };
        assert_eq!(Out::default().component(&busy), None);
        assert_eq!(Out::default().component(&SavedComponent::Properties(PropertiesPayload { updatable: u(1), version: 1, property_classes: vec![0] })), None);
    }

    /// A chunk file of uncompressed chunks (delegates to [`write_tgck`]).
    fn container(chunks: &[(String, Vec<u8>)]) -> Vec<u8> {
        write_tgck(chunks)
    }

    /// The game data and an original saved game (`AA_SAVED_GAME`, read only).
    struct Saved {
        data: std::sync::Arc<crate::data::GameData>,
        generals: std::sync::Arc<crate::special_ops::GeneralData>,
        bytes: Vec<u8>,
    }

    impl Saved {
        fn open() -> Self {
            use std::sync::Arc;
            let root = std::path::PathBuf::from(std::env::var_os("AA_GAME_ROOT").expect("AA_GAME_ROOT"));
            let path = std::path::PathBuf::from(std::env::var_os("AA_SAVED_GAME").expect("AA_SAVED_GAME"));
            let bytes = std::fs::read(&path).unwrap();
            let data = Arc::new(crate::data::GameData::load(&root).unwrap());
            let generals = Arc::new(crate::special_ops::GeneralData::load(&root, &data).unwrap());
            Self { data, generals, bytes }
        }

        fn restore(&self, bytes: &[u8]) -> crate::world::World {
            self.try_restore(bytes).unwrap()
        }

        fn try_restore(&self, bytes: &[u8]) -> anyhow::Result<crate::world::World> {
            let human = |_: &str| crate::world::Controller::Human;
            let map = crate::map::GameMap::load_file("saved/round-trip", bytes.to_vec(), &self.data, None)?;
            Ok(crate::saved_world::restore(bytes, self.data.clone(), self.generals.clone(), std::sync::Arc::new(map), &human)?.world)
        }
    }

    fn gworld_of(bytes: &[u8]) -> GworldWords {
        let archive = MapArchive::from_bytes(bytes.to_vec()).unwrap();
        GworldWords::of_state(&WorldState::decode(&archive.decode_chunk("GWORLD", 1 << 30).unwrap()).unwrap()).expect("a version 28 GWORLD")
    }

    fn idmgr_of(bytes: &[u8]) -> Vec<u8> {
        MapArchive::from_bytes(bytes.to_vec()).unwrap().decode_chunk("IDMGR", 1 << 30).unwrap().bytes
    }

    /// A saved game's KINGDOMS, decoded, and its bytes.
    fn kingdoms_of(bytes: &[u8]) -> (KingdomsChunk, Vec<u8>) {
        let chunk = MapArchive::from_bytes(bytes.to_vec()).unwrap().decode_chunk("KINGDOMS", 1 << 30).unwrap();
        (KingdomsChunk::decode(&chunk, GWORLD_VERSION).expect("KINGDOMS"), chunk.bytes)
    }

    /// A general's balance and the last use of each ability, as bits.
    type GeneralBits = Option<(u32, Vec<Option<u32>>)>;

    /// What a restore keeps of each kingdom, as bits: the stockpiles, whether it is out
    /// of the game, its general.
    fn kingdom_state(world: &crate::world::World) -> Vec<(Vec<u32>, bool, GeneralBits)> {
        world
            .kingdoms
            .iter()
            .map(|k| {
                let stock = world.books.kingdom(k.id).map_or_else(Vec::new, |b| b.stockpiled.iter().map(|v| v.to_bits()).collect());
                let general = world
                    .special_ops
                    .commanders
                    .get(k.id as usize)
                    .filter(|c| c.general.is_some())
                    .map(|c| (c.experience.to_bits(), c.last_use.iter().map(|t| t.map(f32::to_bits)).collect()));
                (stock, k.defeated, general)
            })
            .collect()
    }

    /// `bytes`' chunks with `written` in place of the chunks of the same names.
    fn with_chunks(bytes: &[u8], written: &[(&str, Vec<u8>)]) -> Vec<u8> {
        let archive = MapArchive::from_bytes(bytes.to_vec()).unwrap();
        let chunks: Vec<(String, Vec<u8>)> = CHUNKS
            .iter()
            .map(|(name, _)| {
                let b = match written.iter().find(|(n, _)| n == name) {
                    Some((_, b)) => b.clone(),
                    None => archive.decode_chunk(name, 1 << 30).unwrap().bytes,
                };
                (name.to_string(), b)
            })
            .collect();
        container(&chunks)
    }

    /// The GWORLD words that differ, by offset.
    fn differences(a: &GworldWords, b: &GworldWords) -> Vec<String> {
        const NAMES: [&str; 12] = ["version", "+D4", "+DC", "+E0", "+E4", "+E8", "+140", "+184", "+194", "+198", "+44", "+48"];
        let (x, y) = (a.encode(), b.encode());
        let word = |v: &[u8], i: usize| u32::from_le_bytes([v[i * 4], v[i * 4 + 1], v[i * 4 + 2], v[i * 4 + 3]]);
        (0..12).filter(|&i| word(&x, i) != word(&y, i)).map(|i| format!("{} {} vs {}", NAMES[i], word(&x, i), word(&y, i))).collect()
    }

    /// A battle restored from an original saved game and written at once: its IDMGR
    /// is the file's byte for byte, and so is its GWORLD but for the stream +D4 (the
    /// saved one drawn on by the load's record pass) and +198 where the restore does
    /// not put GWORLD's +198 in `Books::next_item` (printed).
    #[test]
    #[ignore = "needs the game data (AA_GAME_ROOT) and an original saved game (AA_SAVED_GAME)"]
    fn a_restored_world_writes_the_saved_words() {
        let saved = Saved::open();
        let world = saved.restore(&saved.bytes);
        let loaded = gworld_of(&saved.bytes);
        assert_eq!(IdmgrWords::of_world(&world).encode().unwrap(), idmgr_of(&saved.bytes), "IDMGR");
        let written = GworldWords::of_world(&world, &loaded);
        // The stream the restore leaves is the saved one after the load's record
        // pass draws (`saved_world`), as the original's load leaves it.
        let pass = draws(loaded.stream, written.stream).expect("the restored stream is the saved one, drawn on");
        let differ = differences(&written, &loaded);
        eprintln!("GWORLD written from the restored world: the stream {pass} draws on; differs in {differ:?}");
        assert!(differ.iter().all(|d| d.starts_with("+198 ") || d.starts_with("+D4 ")), "{differ:?}");
    }

    /// How many draws of the world stream lead from `from` to `to`.
    fn draws(from: u32, to: u32) -> Option<u32> {
        let mut rng = aa_simulation::NativeRng::new(from);
        (0..1u32 << 22).find(|_| {
            let at = rng.state == to;
            rng.next_u32();
            at
        })
    }

    /// A battle restored from an original saved game, played on for 64 ticks, its
    /// GWORLD and IDMGR written and put in place of the saved ones (the other chunks
    /// are the original's): the restore of that file stands at the played clock and
    /// stream, its GTID manager is the played one, and it writes the same IDMGR and
    /// GWORLD again (+198 aside, as above).
    #[test]
    #[ignore = "needs the game data (AA_GAME_ROOT) and an original saved game (AA_SAVED_GAME)"]
    fn a_played_world_written_and_restored_again() {
        let saved = Saved::open();
        let mut world = saved.restore(&saved.bytes);
        let loaded = gworld_of(&saved.bytes);
        for _ in 0..64 {
            world.step(Vec::new());
        }
        let gworld = GworldWords::of_world(&world, &loaded);
        let idmgr = IdmgrWords::of_world(&world);
        let mut chunks = vec![("GWORLD", gworld.encode()), ("IDMGR", idmgr.encode().unwrap())];
        // A kingdom that finished a research since the save holds a property the
        // writer has no record for yet: then the saved KINGDOMS stays (printed).
        let kingdoms = match kingdoms_of(&saved.bytes).0.of_world(&world) {
            Ok(k) => k.encode(),
            Err(e) => {
                eprintln!("KINGDOMS not written from the world: {e}");
                None
            }
        };
        chunks.extend(kingdoms.clone().map(|k| ("KINGDOMS", k)));
        let file = with_chunks(&saved.bytes, &chunks);
        assert_eq!(gworld_of(&file), gworld);
        let restored = saved.restore(&file);
        if let Some(kingdoms) = kingdoms {
            // The kingdoms restore as they were played.
            assert_eq!(kingdom_state(&restored), kingdom_state(&world), "the kingdoms of the written file");
            assert_eq!(kingdoms_of(&file).0.of_world(&restored).unwrap().encode().unwrap(), kingdoms, "KINGDOMS written again");
        }
        assert_eq!(restored.clock, world.clock);
        assert_eq!(restored.tick, world.tick);
        assert_eq!(restored.time.to_bits(), world.time.to_bits());
        assert_eq!(restored.clock.tick, loaded.tick + 64);
        // The restore read the played stream and drew on it as many times as its
        // record pass draws on the original's file (the same things).
        let first = draws(loaded.stream, saved.restore(&saved.bytes).native_rng.state).expect("first pass");
        let pass = draws(world.native_rng.state, restored.native_rng.state).expect("the played stream, drawn on");
        assert_eq!(pass, first);
        assert_eq!(IdmgrWords::of_world(&restored), idmgr);
        let again = GworldWords::of_world(&restored, &gworld_of(&file));
        let differ = differences(&again, &gworld);
        eprintln!(
            "restored at tick {} (saved {}), the stream {pass} draws on, next slot {}, highest {}, {} live ids (played {}); GWORLD differs in {differ:?}",
            restored.clock.tick,
            loaded.tick,
            restored.ids.next_slot(),
            restored.ids.highest_slot(),
            restored.ids.live(),
            world.ids.live()
        );
        assert!(differ.iter().all(|d| d.starts_with("+198 ") || d.starts_with("+D4 ")), "{differ:?}");
    }

    /// Where each thing stands, by GTID: an actor's x and y, an organization's anchor.
    fn positions(world: &crate::world::World) -> std::collections::BTreeMap<u32, [u32; 2]> {
        use crate::ids::Thing;
        world
            .ids
            .iter()
            .filter_map(|(id, thing)| {
                let xy = match thing {
                    Thing::Actor(a) => world.actors[a as usize].pos.truncate(),
                    Thing::Org(o) => world.orgs[o as usize].anchor,
                    _ => return None,
                };
                Some((id.raw(), [xy.x.to_bits(), xy.y.to_bits()]))
            })
            .collect()
    }

    /// A battle restored from an original saved game and played on for 64 ticks, its
    /// GWORLD, IDMGR, KINGDOMS and DYNAMIC_THINGS written from the world: the restore
    /// of that file has every thing the played world has (by GTID) where the played
    /// world has it, the things that moved since the save included.
    #[test]
    #[ignore = "needs the game data (AA_GAME_ROOT) and an original saved game (AA_SAVED_GAME)"]
    fn a_played_world_restores_where_its_things_stood() {
        let saved = Saved::open();
        let start = positions(&saved.restore(&saved.bytes));
        let mut world = saved.restore(&saved.bytes);
        let loaded = gworld_of(&saved.bytes);
        for _ in 0..64 {
            world.step(Vec::new());
        }
        let archive = MapArchive::from_bytes(saved.bytes.clone()).unwrap();
        let things = ThingsChunk::decode(&archive).unwrap().of_world(&world, GWORLD_VERSION);
        let mut chunks = vec![
            ("GWORLD", GworldWords::of_world(&world, &loaded).encode()),
            ("IDMGR", IdmgrWords::of_world(&world).encode().unwrap()),
            ("DYNAMIC_THINGS", things.data.clone()),
            ("DYNAMIC_THINGS_INDEX", things.index.clone()),
        ];
        match kingdoms_of(&saved.bytes).0.of_world(&world) {
            Ok(k) => chunks.push(("KINGDOMS", k.encode().unwrap())),
            Err(e) => eprintln!("KINGDOMS not written from the world: {e}"),
        }
        let file = with_chunks(&saved.bytes, &chunks);
        let restored = saved.restore(&file);
        let (played, back) = (positions(&world), positions(&restored));
        let moved = played.iter().filter(|(id, xy)| start.get(id).is_some_and(|s| s != *xy)).count();
        let differ: Vec<_> = played.iter().filter(|(id, xy)| back.get(id).is_some_and(|b| b != *xy)).map(|(id, _)| format!("{id:#x}")).collect();
        let missing: Vec<_> = played.keys().filter(|id| !back.contains_key(id)).map(|id| format!("{id:#x}")).collect();
        let extra: Vec<_> = back.keys().filter(|id| !played.contains_key(id)).map(|id| format!("{id:#x}")).collect();
        eprintln!(
            "{} things played, {moved} moved since the save; restored: {} differ, {} missing, {} extra; written: {} dropped, {} organizations with members as saved {:?}, {} not written",
            played.len(),
            differ.len(),
            missing.len(),
            extra.len(),
            things.dropped,
            things.members_as_saved.len(),
            things.members_as_saved.iter().take(3).collect::<Vec<_>>(),
            things.not_written.len()
        );
        assert!(differ.is_empty(), "positions differ: {differ:?}");
        let unwritten: Vec<String> = things.not_written.iter().map(|id| format!("{id:#x}")).collect();
        assert!(missing.iter().all(|m| unwritten.contains(m)), "missing {missing:?}, not written {unwritten:?}");
        assert!(extra.is_empty(), "restored but not played: {extra:?}");
    }

    /// What a played world written and restored still lacks, printed, not asserted:
    /// by GTID, the things that stand elsewhere or differ in health from the unsaved
    /// world's, at the restore and after 32 more ticks of both, and the streams.
    #[test]
    #[ignore = "needs the game data (AA_GAME_ROOT) and an original saved game (AA_SAVED_GAME)"]
    fn a_played_world_and_its_restore_played_on() {
        use crate::ids::Thing;
        let saved = Saved::open();
        let mut world = saved.restore(&saved.bytes);
        let loaded = gworld_of(&saved.bytes);
        for _ in 0..64 {
            world.step(Vec::new());
        }
        let archive = MapArchive::from_bytes(saved.bytes.clone()).unwrap();
        let things = ThingsChunk::decode(&archive).unwrap().of_world(&world, GWORLD_VERSION);
        let mut chunks = vec![
            ("GWORLD", GworldWords::of_world(&world, &loaded).encode()),
            ("IDMGR", IdmgrWords::of_world(&world).encode().unwrap()),
            ("DYNAMIC_THINGS", things.data),
            ("DYNAMIC_THINGS_INDEX", things.index),
        ];
        if let Ok(k) = kingdoms_of(&saved.bytes).0.of_world(&world) {
            chunks.push(("KINGDOMS", k.encode().unwrap()));
        }
        let mut restored = saved.restore(&with_chunks(&saved.bytes, &chunks));
        let standing = |w: &crate::world::World| -> std::collections::BTreeMap<u32, ([u32; 2], Option<u32>)> {
            w.ids
                .iter()
                .filter_map(|(id, thing)| match thing {
                    Thing::Actor(a) => {
                        let a = &w.actors[a as usize];
                        Some((id.raw(), ([a.pos.x.to_bits(), a.pos.y.to_bits()], Some(a.health.to_bits()))))
                    }
                    Thing::Org(o) => Some((id.raw(), ([w.orgs[o as usize].anchor.x.to_bits(), w.orgs[o as usize].anchor.y.to_bits()], None))),
                    _ => None,
                })
                .collect()
        };
        let report = |a: &crate::world::World, b: &crate::world::World| {
            let (x, y) = (standing(a), standing(b));
            let elsewhere = x.iter().filter(|(id, s)| y.get(id).is_some_and(|t| t.0 != s.0)).count();
            let health = x.iter().filter(|(id, s)| y.get(id).is_some_and(|t| t.1 != s.1)).count();
            let missing = x.keys().filter(|id| !y.contains_key(id)).count();
            let extra = y.keys().filter(|id| !x.contains_key(id)).count();
            format!(
                "tick {} / {}, streams {}, {} things: {elsewhere} stand elsewhere, {health} differ in health, {missing} missing, {extra} extra",
                a.clock.tick,
                b.clock.tick,
                if a.native_rng.state == b.native_rng.state { "equal" } else { "differ" },
                x.len()
            )
        };
        eprintln!("at the restore: {}", report(&world, &restored));
        for _ in 0..32 {
            world.step(Vec::new());
            restored.step(Vec::new());
        }
        eprintln!("32 ticks on: {}", report(&world, &restored));
    }

    /// Every saved game in `AA_SAVED_GAMES` that `saved_world` restores, written at
    /// once: the IDMGR is the file's byte for byte, and the GWORLD is the file's but
    /// for the stream (the saved one drawn on by the load's record pass) and +198
    /// (which the restore does not take yet; counted).
    #[test]
    #[ignore = "needs the game data (AA_GAME_ROOT) and a folder of the original's saved games (AA_SAVED_GAMES)"]
    fn every_restored_save_writes_its_idmgr_and_gworld() {
        use std::sync::Arc;
        let root = std::path::PathBuf::from(std::env::var_os("AA_GAME_ROOT").expect("AA_GAME_ROOT"));
        let data = Arc::new(crate::data::GameData::load(&root).unwrap());
        let generals = Arc::new(crate::special_ops::GeneralData::load(&root, &data).unwrap());
        let saved = Saved { data, generals, bytes: Vec::new() };
        let folder = std::env::var_os("AA_SAVED_GAMES").expect("AA_SAVED_GAMES");
        let mut files: Vec<_> = std::fs::read_dir(folder)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("RSG")))
            .collect();
        files.sort();
        let (mut restored, mut refused, mut next_item_differs) = (0usize, Vec::new(), 0usize);
        let (mut things_exact, mut things_dropped, mut members_as_saved) = (0usize, 0usize, 0usize);
        for path in &files {
            let bytes = std::fs::read(path).unwrap();
            if MapArchive::from_bytes(bytes.clone()).is_err() {
                continue;
            }
            let world = match saved.try_restore(&bytes) {
                Ok(w) => w,
                Err(e) => {
                    refused.push(format!("{}: {e}", path.display()));
                    continue;
                }
            };
            restored += 1;
            assert_eq!(IdmgrWords::of_world(&world).encode().unwrap(), idmgr_of(&bytes), "{} IDMGR", path.display());
            let loaded = gworld_of(&bytes);
            let written = GworldWords::of_world(&world, &loaded);
            assert!(draws(loaded.stream, written.stream).is_some(), "{} stream", path.display());
            let differ = differences(&written, &loaded);
            assert!(differ.iter().all(|d| d.starts_with("+198 ") || d.starts_with("+D4 ")), "{} {differ:?}", path.display());
            next_item_differs += usize::from(differ.iter().any(|d| d.starts_with("+198 ")));
            let (kingdoms, saved_bytes) = kingdoms_of(&bytes);
            let written = kingdoms.of_world(&world).unwrap_or_else(|e| panic!("{} KINGDOMS: {e}", path.display()));
            assert_eq!(written.encode(), Some(saved_bytes), "{} KINGDOMS from the world", path.display());
            // DYNAMIC_THINGS from the world: the saved chunk but for the records of the
            // things the restore does not make (dropped, counted).
            let archive = MapArchive::from_bytes(bytes.clone()).unwrap();
            let things = ThingsChunk::decode(&archive).unwrap().of_world(&world, GWORLD_VERSION);
            if things.dropped == 0 {
                let orig_dt = archive.decode_chunk("DYNAMIC_THINGS", 1 << 30).unwrap().bytes;
                let orig_dti = archive.decode_chunk("DYNAMIC_THINGS_INDEX", 1 << 30).unwrap().bytes;
                if things.data != orig_dt {
                    let diffs: Vec<(usize, u8, u8)> = things
                        .data
                        .iter()
                        .zip(&orig_dt)
                        .enumerate()
                        .filter(|(_, (a, b))| a != b)
                        .map(|(i, (a, b))| (i, *a, *b))
                        .collect();
                    panic!(
                        "{} DYNAMIC_THINGS differs at {} bytes (written len {} vs orig len {}); first 15: {:?}",
                        path.display(),
                        diffs.len(),
                        things.data.len(),
                        orig_dt.len(),
                        &diffs[..diffs.len().min(15)],
                    );
                }
                assert_eq!(things.index, orig_dti, "{} DYNAMIC_THINGS_INDEX", path.display());
                things_exact += 1;
            }
            things_dropped += things.dropped;
            members_as_saved += things.members_as_saved.len();
        }
        eprintln!(
            "{restored} saved games restored and written: IDMGR and KINGDOMS exact, GWORLD exact but the stream; +198 differs in {next_item_differs}; \
             DYNAMIC_THINGS exact in {things_exact} (the others drop {things_dropped} records of things not restored), {members_as_saved} organizations with members as saved; refused {refused:?}"
        );
        assert!(restored > 0, "no saved game restored");
    }

    fn saved_files() -> Vec<std::path::PathBuf> {
        let folder = std::env::var_os("AA_SAVED_GAMES").expect("AA_SAVED_GAMES");
        let mut files: Vec<_> = std::fs::read_dir(folder)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("RSG")))
            .collect();
        files.sort();
        files
    }

    /// Every DYNAMIC_THINGS record of every saved game in `AA_SAVED_GAMES`, walked
    /// whole (`aa_mapworld::saved_world::walk`, an organization's members inside it)
    /// and written again from what the walk keeps ([`thing_tail`],
    /// [`Out::walked_record`]): each tail the writers take is the saved tail byte for
    /// byte, and each whole record is the saved record. The records they do not take
    /// are counted by the reason.
    #[test]
    #[ignore = "reads the original's saved games: set AA_SAVED_GAMES to a folder of them"]
    fn original_saved_things_re_encode_from_the_walk() {
        let mut reasons: std::collections::BTreeMap<String, usize> = Default::default();
        let mut still: std::collections::BTreeMap<String, usize> = Default::default();
        let (mut files, mut tails, mut records, mut slots, mut over) = (0usize, 0usize, 0usize, [0usize; 31], 0usize);
        for path in saved_files() {
            let Ok(archive) = MapArchive::from_bytes(std::fs::read(&path).unwrap()) else { continue };
            files += 1;
            let version = WorldState::decode(&archive.decode_chunk("GWORLD", 1 << 30).unwrap()).unwrap().version;
            let inventory = Inventory::decode(&archive, 1 << 30).unwrap();
            let groups = inventory.unsupported.iter().filter_map(|u| aa_mapworld::inventory::decode_group_record(&u.raw, u.record_ordinal).ok());
            for p in inventory.placements.iter().cloned().chain(groups) {
                let mut whole = Out::default();
                whole.placement(&p);
                let (raw_tail, raw_offset) = (p.opaque_tail.clone(), p.opaque_tail_span.offset);
                let thing = match aa_mapworld::saved_world::walk(p, version, 1, &mut crate::saved_world::Minds) {
                    Ok(t) => t,
                    Err(e) => {
                        *reasons.entry(format!("walk: {}", e.to_string().chars().take(60).collect::<String>())).or_default() += 1;
                        continue;
                    }
                };
                if let Some(e) = &thing.partial {
                    *reasons.entry(format!("walk: {}", e.chars().take(60).collect::<String>())).or_default() += 1;
                    continue;
                }
                if thing.tail.is_none() {
                    *reasons.entry("no GActor".into()).or_default() += 1;
                    continue;
                }
                match thing_tail(&thing, version) {
                    Ok(tail) => {
                        // A group's own words follow its GActor tail.
                        if thing.record.class_code == 8 {
                            assert!(thing.record.opaque_tail.starts_with(&tail), "{} group {}", path.display(), thing.record.record_ordinal);
                        } else {
                            assert_eq!(tail, thing.record.opaque_tail, "{} record {}", path.display(), thing.record.record_ordinal);
                        }
                        tails += 1;
                        let mask = thing.tail.as_ref().unwrap().saved_components_mask;
                        (0..31).filter(|s| mask & (1 << s) != 0).for_each(|s| slots[s] += 1);
                        if thing.record.class_code != 8 && thing.sightings.is_empty() {
                            let mut again = Out::default();
                            again.walked_record(&thing, version).unwrap();
                            assert_eq!(again.0, whole.0, "{} whole record {}", path.display(), thing.record.record_ordinal);
                            records += 1;
                        }
                    }
                    Err(e) => {
                        *reasons.entry(e).or_default() += 1;
                        // Over the saved tail, as `ThingsChunk::of_world` writes an
                        // organization: what the walk does not keep is taken from it.
                        let drained = thing.record.opaque_tail_span.offset - raw_offset;
                        match thing_tail_over(&thing, version, Over { saved: raw_tail.get(drained..), keep: &keep_all }) {
                            Ok(tail) => {
                                assert!(thing.record.opaque_tail.starts_with(&tail), "{} record {} over the saved tail", path.display(), thing.record.record_ordinal);
                                if thing.record.class_code != 8 {
                                    assert_eq!(tail.len(), thing.record.opaque_tail.len(), "{} record {}", path.display(), thing.record.record_ordinal);
                                }
                                over += 1;
                            }
                            Err(e) => *still.entry(e).or_default() += 1,
                        }
                    }
                }
            }
        }
        eprintln!("{files} saved games: {tails} GActor tails written again exactly ({records} whole records); saved components in them by slot {slots:?}");
        for (why, n) in &reasons {
            eprintln!("  not written: {n} x {why}");
        }
        eprintln!("of those, written over the saved tail exactly: {over}");
        for (why, n) in &still {
            eprintln!("  still not written: {n} x {why}");
        }
        assert!(tails > 0);
    }

    /// Every saved game in `AA_SAVED_GAMES` (a folder of the original's `.RSG`
    /// files, read only): its chunks are [`CHUNKS`] in order with their encodings,
    /// and its GWORLD, IDMGR, TEAMS, KINGDOMS, DYNAMIC_THINGS (with its index),
    /// UPDATABLES and MISC_DATA, read and written again, are the original's bytes. A file whose
    /// directory is not a chunk directory is counted and named, not checked.
    #[test]
    #[ignore = "reads the original's saved games: set AA_SAVED_GAMES to a folder of them"]
    fn original_saved_games_re_encode_exactly() {
        let folder = std::env::var_os("AA_SAVED_GAMES").expect("AA_SAVED_GAMES");
        let mut files: Vec<_> = std::fs::read_dir(folder)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("RSG")))
            .collect();
        files.sort();
        let (mut checked, mut unreadable, mut framed, mut whole) = (0usize, 0usize, 0usize, 0usize);
        for path in &files {
            // A file whose directory is not a chunk directory (a save cut short) is
            // not a saved game the original can open either.
            let Ok(archive) = MapArchive::from_bytes(std::fs::read(path).unwrap()) else {
                eprintln!("not a chunk file: {}", path.display());
                unreadable += 1;
                continue;
            };
            checked += 1;
            let names: Vec<&str> = archive.directory().iter().map(|d| d.name.as_str()).collect();
            let expected: Vec<&str> = CHUNKS.iter().map(|c| c.0).collect();
            assert_eq!(names, expected, "{}", path.display());
            for (name, compressed) in CHUNKS {
                let c = archive.decode_chunk(name, 1 << 30).unwrap();
                assert_eq!(c.encoding == Encoding::Zlib, compressed, "{} {name}", path.display());
            }
            let gworld = archive.decode_chunk("GWORLD", 1 << 30).unwrap();
            let words = GworldWords::of_state(&WorldState::decode(&gworld).unwrap()).expect("a version 28 GWORLD");
            assert_eq!(words.encode(), gworld.bytes, "{} GWORLD", path.display());
            let terrain = archive.decode_chunk("TERRAIN", 1 << 30).unwrap();
            let decoded_terrain = TerrainChunkWriter::decode(&terrain).unwrap_or_else(|| panic!("{} TERRAIN", path.display()));
            assert_eq!(decoded_terrain.encode().as_ref(), Some(&terrain.bytes), "{} TERRAIN", path.display());
            let hm = archive.decode_chunk("HEIGHT_MAP", 1 << 30).unwrap();
            let decoded_hm = HeightMapChunk::decode(&hm.bytes).unwrap_or_else(|| panic!("{} HEIGHT_MAP", path.display()));
            assert_eq!(decoded_hm.encode().as_ref(), Some(&hm.bytes), "{} HEIGHT_MAP", path.display());
            let mhm = archive.decode_chunk("MOUNTAIN_HEIGHT_MAP", 1 << 30).unwrap();
            let decoded_mhm = HeightMapChunk::decode(&mhm.bytes).unwrap_or_else(|| panic!("{} MOUNTAIN_HEIGHT_MAP", path.display()));
            assert_eq!(decoded_mhm.encode().as_ref(), Some(&mhm.bytes), "{} MOUNTAIN_HEIGHT_MAP", path.display());
            let idmgr = archive.decode_chunk("IDMGR", 1 << 30).unwrap();
            let ids = IdmgrWords::of_state(&IdManagerState::decode(&idmgr).unwrap());
            assert_eq!(ids.encode().as_ref(), Some(&idmgr.bytes), "{} IDMGR", path.display());
            let teams = archive.decode_chunk("TEAMS", 1 << 30).unwrap();
            let decoded = TeamsChunk::decode(&teams).unwrap_or_else(|| panic!("{} TEAMS", path.display()));
            assert_eq!(decoded.encode(), teams.bytes, "{} TEAMS", path.display());
            let objectives = archive.decode_chunk("OBJECTIVES", 1 << 30).unwrap();
            let decoded_obj = ObjectivesChunk::decode(&objectives.bytes).unwrap_or_else(|| panic!("{} OBJECTIVES", path.display()));
            assert_eq!(decoded_obj.encode(), objectives.bytes, "{} OBJECTIVES", path.display());
            let kingdoms = archive.decode_chunk("KINGDOMS", 1 << 30).unwrap();
            let decoded = KingdomsChunk::decode(&kingdoms, GWORLD_VERSION).unwrap_or_else(|| panic!("{} KINGDOMS", path.display()));
            assert_eq!(decoded.encode().as_ref(), Some(&kingdoms.bytes), "{} KINGDOMS", path.display());
            let things = ThingsChunk::decode(&archive).unwrap_or_else(|| panic!("{} DYNAMIC_THINGS", path.display()));
            let (data, index) = things.encode();
            assert_eq!(data, archive.decode_chunk("DYNAMIC_THINGS", 1 << 30).unwrap().bytes, "{} DYNAMIC_THINGS", path.display());
            assert_eq!(index, archive.decode_chunk("DYNAMIC_THINGS_INDEX", 1 << 30).unwrap().bytes, "{} DYNAMIC_THINGS_INDEX", path.display());
            framed += things.0.placements.len();
            whole += things.0.unsupported.len();
            let triggers = archive.decode_chunk("TRIGGERS", 1 << 30).unwrap();
            let decoded_trig = TriggersChunk::decode(&triggers.bytes).unwrap_or_else(|| panic!("{} TRIGGERS", path.display()));
            assert_eq!(decoded_trig.encode(), triggers.bytes, "{} TRIGGERS", path.display());
            let dg = archive.decode_chunk("DENIZEN_GROUPS", 1 << 30).unwrap();
            let decoded_dg = DenizenGroupsChunk::decode(&dg.bytes).unwrap_or_else(|| panic!("{} DENIZEN_GROUPS", path.display()));
            assert_eq!(decoded_dg.encode(), dg.bytes, "{} DENIZEN_GROUPS", path.display());
            let sun = archive.decode_chunk("SUN", 1 << 30).unwrap();
            let decoded_sun = SunChunk::decode(&sun.bytes).unwrap_or_else(|| panic!("{} SUN", path.display()));
            assert_eq!(decoded_sun.encode(), sun.bytes, "{} SUN", path.display());
            let updatables = archive.decode_chunk("UPDATABLES", 1 << 30).unwrap();
            let decoded = UpdatablesChunk::decode(&updatables.bytes).unwrap_or_else(|| panic!("{} UPDATABLES", path.display()));
            assert_eq!(decoded.encode(), updatables.bytes, "{} UPDATABLES", path.display());
            let misc = archive.decode_chunk("MISC_DATA", 1 << 30).unwrap();
            let data = MiscData::decode(&misc.bytes).unwrap_or_else(|| panic!("{} MISC_DATA", path.display()));
            assert_eq!(data.encode(), misc.bytes, "{} MISC_DATA", path.display());
        }
        assert!(checked > 0, "no saved games");
        eprintln!(
            "{checked} saved games re-encode exactly ({unreadable} files not chunk files); {framed} thing records framed, {whole} written back whole"
        );
    }
}
