//! Restoring a saved game's world (the world load 0x4FC600 on a `savegame` stream,
//! read by `aa_mapworld::saved_world`), so a film of a saved game has the world it
//! was recorded on. A Load Game can start from [`restore`] too; this module has no
//! UI of its own.
//!
//! The restore is labelled partial ([`Restored::notes`]): what a save holds and
//! `aa-play` has no place for yet is listed there, never dropped silently.
//!
//! Restored from the original's words: the clock, the world stream with the draws of
//! the load's record pass (exact against native traces of two films), the GTIDs, the
//! kingdoms with their stockpiles, relations, generals' experience and properties, the
//! things with their position, facing, health, owner and organization, each
//! organization's members, leader, morale, experience, attack efficiency and layout,
//! the Supply's stock, the production queues and the world queues (UPDATABLES).
//!
//! The Minds go on as saved ([`apply_saved_minds`]): stacks, pending and current commands,
//! the Move state with its path, the Mover's speed and destination, the Character's mode.
//! A rendition, said so in the notes: a Mind on a state `aa-play` does not host yet (lone
//! kill, retreat, explore) has its saved command given again as a new order.
use crate::data::{DefId, GameData};
use crate::map::{GameMap, SavedOwner, SavedPeriodic};
use crate::scheduler::{DEFERRED, Kept, Owner, THINK};
use crate::special_ops::GeneralData;
use crate::world::{Controller, Kingdom, KingdomId, World};
use aa_mapworld::kingdoms::KingdomRecord;
use aa_mapworld::saved_components::SavedComponent;
use aa_mapworld::saved_world::{self, MindDecoder, SavedThing};
use aa_mapworld::{MapArchive, WorldInventory};
use aa_mind::construct::Kind;
use aa_numeric::math;
use std::collections::BTreeMap;
use std::sync::Arc;

/// The concrete Mind a definition's component mask makes (0x4CF480 case 4 takes
/// ActorData+0x174 bit 7, then 23, then 8), read by aa-mind's 536340 and 528C20.
pub(crate) struct Minds;
impl MindDecoder for Minds {
    fn decode_mind(&mut self, mask: u32, bytes: &[u8]) -> aa_mapworld::Result<(usize, Option<i32>)> {
        let kind = if mask & (1 << 7) != 0 {
            Kind::Regiment
        } else if mask & (1 << 23) != 0 {
            Kind::Aircraft
        } else {
            Kind::Element
        };
        let (saved, consumed) = aa_mind::saved_load::decode(kind, bytes).map_err(|e| aa_mapworld::Error::Format(format!("{kind:?}: {e}")))?;
        Ok((consumed, saved.updatable().and_then(|u| u.serialized_id)))
    }
}

/// The things of a saved game in `GameMap::placed` order: the top-level records in
/// index order, then the groups, then every organization's members.
pub struct SavedThings {
    pub entries: Vec<SavedEntry>,
}

pub struct SavedEntry {
    pub thing: SavedThing,
    /// The `entries` index of the organization this member belongs to, and its slot.
    pub organization: Option<(usize, i32)>,
}

impl SavedThings {
    /// Every record of `inventory`, walked.
    pub fn read(inventory: &WorldInventory) -> Self {
        let version = inventory.world.version;
        let stream = u32::from(inventory.is_saved_game());
        let mut minds = Minds;
        let mut entries = Vec::new();
        let walk = |p: aa_mapworld::Placement, minds: &mut Minds| -> SavedThing {
            let backup = p.clone();
            saved_world::walk(p, version, stream, minds).unwrap_or_else(|e| SavedThing {
                record: backup,
                tail: None,
                components: Vec::new(),
                organization: None,
                mind: None,
                properties: Vec::new(),
                element_history: Vec::new(),
                queue: Vec::new(),
                denizen_commands: Vec::new(),
                aircraft: None,
                group_members: Vec::new(),
                sightings: Vec::new(),
                updatables: Vec::new(),
                partial: Some(e.to_string()),
                consumed: 0,
            })
        };
        for p in &inventory.dynamic_things.placements {
            entries.push(SavedEntry { thing: walk(p.clone(), &mut minds), organization: None });
        }
        for u in &inventory.dynamic_things.unsupported {
            if let Ok(p) = aa_mapworld::inventory::decode_group_record(&u.raw, u.record_ordinal) {
                entries.push(SavedEntry { thing: walk(p, &mut minds), organization: None });
            }
        }
        // Members after everything else: a top-level record keeps its placement index.
        for i in 0..entries.len() {
            let members = entries[i].thing.organization.as_mut().map(|o| std::mem::take(&mut o.members)).unwrap_or_default();
            for (slot, thing) in members {
                entries.push(SavedEntry { thing, organization: Some((i, slot)) });
            }
        }
        Self { entries }
    }
}

/// What the world's map holds for a saved game beyond a map's: the extra placed
/// things (groups, members) and the Updatable owners, for `map.rs`.
pub(crate) fn extra_placed(entry: &SavedEntry) -> crate::map::PlacedThing {
    let p = &entry.thing.record;
    let position = p.thing.position_bits.map(f32::from_bits);
    let facing = p.thing.facing_bits.map(f32::from_bits);
    let yaw = if facing[0] != 0.0 || facing[1] != 0.0 { math::atan2(facing[1], facing[0]) } else { -std::f32::consts::FRAC_PI_2 };
    let scale = p.object.as_ref().map(|o| f32::from_bits(o.scale_multiplier_bits)).filter(|s| s.is_finite() && *s > 0.0).unwrap_or(1.0);
    crate::map::PlacedThing {
        thing_id: String::from_utf16_lossy(&p.thing_id_utf16),
        position,
        yaw,
        owner_slot: None,
        facing,
        scale,
        variant: p.object.as_ref().and_then(|o| o.variant_index).unwrap_or(-1),
        serialized_id: p.serialized_id,
        properties: Vec::new(),
        class_code: p.class_code,
        breakable: None,
        load_fails: false,
        saved_city: false,
        saved_city_blocks: Vec::new(),
        saved_block_of: 0,
        organization: None,
        member_of: None,
        components: Vec::new(),
        current_component: None,
        mind: None,
    }
}

/// 4D8CF0 reads +170 first. Older versions can store the number at
/// the start of a saved localized name instead (aa-actors/actor_names).
pub(crate) fn name_number(thing: &SavedThing) -> u32 {
    let Some(tail) = thing.tail.as_ref() else { return 0 };
    if let Some(n) = tail.word_170.filter(|&n| n != 0) { return n; }
    if thing.record.actor.as_ref().is_some_and(|a| a.version < 14)
        && tail.localized_name_key_utf16.as_ref().is_some_and(|key| !key.is_empty())
        && let Some(text) = &tail.localized_name_text_utf16
    {
        return aa_actors::actor_names::scan_decimal(text).ok().flatten().unwrap_or(0);
    }
    0
}

/// What `crate::movement::restore_saved_minds` reads of a saved thing: its Mind, its
/// other components (the Mover, the Character) and, of an organization, the words its
/// Move state goes by.
pub(crate) fn saved_mind_parts(placed: &mut crate::map::PlacedThing, index: usize, things: &SavedThings) {
    let thing = &things.entries[index].thing;
    placed.mind = thing.mind.clone();
    placed.components = thing.components.clone();
    placed.current_component = thing.tail.as_ref().map(|t| t.current_component);
    if let Some(o) = &thing.organization {
        placed.organization = Some(crate::map::PlacedOrganization {
            name_number: name_number(thing),
            members: things.entries.iter().enumerate().filter_map(|(m, e)| e.organization.filter(|(of, _)| *of == index).map(|(_, slot)| (slot, m))).collect(),
            leader: o.leader,
            morale_bits: o.morale_bits,
            formation: o.formation,
            position_bits: o.position_bits,
            offsets: o.offsets.clone(),
        });
    }
}

/// A restored world and what it does not hold.
pub struct Restored {
    pub world: World,
    pub notes: Vec<String>,
}

fn utf16(v: &[u16]) -> String {
    String::from_utf16_lossy(v)
}

/// The map of a saved game: `GameMap::load_file` on its own bytes reads its terrain
/// and things, and the map id is what the caller calls it.
pub fn load_map(map_id: &str, bytes: Vec<u8>, data: &GameData, name: Option<String>) -> anyhow::Result<GameMap> {
    GameMap::load_file(map_id, bytes, data, name)
}

/// The actor state word's bits used here (the 0x477FC0 names, in order).
const STATE_OUT_OF_SUPPLY: u32 = 1 << 19;
const STATE_UNDER_SIEGE: u32 = 1 << 20;
const STATE_CONSTRUCTION: u32 = 1 << 21;
const STATE_DEAD: u32 = 1 << 23;
const STATE_FALLING: u32 = 1 << 24;
/// An in-place pack under way (building folding back into its truck).
const STATE_PACKING: u32 = 1 << 25;
/// An in-place unpack under way (`crate::zones` `unpacking`; bit 27 once it ends).
const STATE_UNPACKING: u32 = 1 << 26;
const STATE_MIND_EXHAUSTED: u32 = 1 << 5;
const STATE_ENTRENCHED: u32 = 1 << 22;
const STATE_HIGH_ACTIVE_CONSTRUCTION: u32 = 1 << (aa_production::construction::STATE_RECENTLY_STARTED - 32);
const STATE_HIGH_DISABLED: u32 = 1 << (39 - 32);
const STATE_HIGH_TARGETED: u32 = 1 << (40 - 32);

/// A regiment Mind's embedded states (`aa_mind::regiment_load::STATE_LIST`).
const CAI_SLEEP: u32 = 0x34;
const CAI_RAMPAGE: u32 = 0x54;
const CAI_MOVE: u32 = 0x68;
const CAI_KILL: u32 = 0xc0;
const CAI_CHASING: u32 = 0x120;
const CAI_GUARD: u32 = 0x17c;
const CAI_REFORM: u32 = 0x1b8;
const CAI_ENGAGE: u32 = 0x1cc;
const CAI_ROUT: u32 = 0x20c;
const CAI_EXHAUSTED: u32 = 0x270;
const CAI_UNPACK: u32 = 0x280;

/// Build the world a saved game holds. `controller` says who plays a kingdom, by its
/// map slot id; a film has no computer player attached, and a kingdom's name is its
/// saved text.
pub fn restore(
    bytes: &[u8],
    data: Arc<GameData>,
    generals: Arc<GeneralData>,
    map: Arc<GameMap>,
    controller: &dyn Fn(&str) -> Controller,
) -> anyhow::Result<Restored> {
    let mut notes = Vec::new();
    let archive = MapArchive::from_bytes(bytes.to_vec())?;
    if let Ok(chunk) = archive.decode_chunk(crate::saved_write::AA_STATE_CHUNK, 1 << 30) {
        let state = crate::saved_write::LiveBattleState::decode(&chunk.bytes)
            .map_err(|e| anyhow::anyhow!("{}: {e}", crate::saved_write::AA_STATE_CHUNK))?;
        return restore_live(bytes, &archive, state, data, generals, map, controller);
    }
    let inventory = WorldInventory::decode(&archive, 1 << 30)?;
    if !inventory.is_saved_game() {
        anyhow::bail!("not a saved game");
    }
    let kingdoms = inventory
        .kingdoms
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("KINGDOMS: {}", inventory.kingdoms_error.clone().unwrap_or_default()))?;
    let things = SavedThings::read(&inventory);
    let mut world = World::empty(data.clone(), map.clone(), 0);
    let stream = world.native_rng;
    // The GWORLD chunk's clock (0x4FC6E0..): tick, begin, end, step.
    let w = &inventory.world;
    world.clock.tick = w.word_dc;
    world.clock.begin = aa_simulation::FloatBits(w.begin_time_bits);
    world.clock.end = aa_simulation::FloatBits(w.word_e4);
    world.clock.step = aa_simulation::FloatBits(w.delta_bits);
    world.tick = u64::from(w.word_dc);
    world.time = f32::from_bits(w.word_e4);
    // +198, m_next_structure_queue_item_id, read from version 27 on (0x4FC600; below
    // that the constructor's 0 stands): the last id the queue item constructors
    // (0x5895B0, 0x5896E0, 0x589830, 0x589920) gave, as `Books::next_item` keeps it.
    world.books.next_item = w.word_198.unwrap_or(0);
    crate::scheduler::sync_clock(&mut world);

    // The kingdoms: every saved one, the majors first as a battle has them.
    let records: Vec<&KingdomRecord> = kingdoms.slots.iter().filter_map(|s| s.record.as_ref()).collect();
    let mut order: Vec<&KingdomRecord> = records.iter().copied().filter(|r| r.payload.word_190 == 0).collect();
    let players = order.len();
    order.extend(records.iter().copied().filter(|r| r.payload.word_190 != 0));
    let mut slot_kingdom: Vec<Option<KingdomId>> = vec![None; map.slots.len()];
    let resources = data.resources.len();
    for (k, record) in order.iter().enumerate() {
        let k = k as KingdomId;
        let id = utf16(&record.thing.name_utf16);
        let Some(slot) = map.slots.iter().position(|s| s.id.eq_ignore_ascii_case(&id)) else {
            anyhow::bail!("kingdom {id} has no slot in the saved header");
        };
        slot_kingdom[slot] = Some(k);
        let independent = record.payload.word_190 != 0;
        let nation_raw = record.payload.nation_reference_utf16.as_deref().map(utf16).unwrap_or_default();
        let nation = nation_raw.trim_start_matches("nation_").to_ascii_lowercase();
        if !independent && !nation.is_empty() && data.nation(&nation).is_none() {
            anyhow::bail!("kingdom {id}: unknown nation {nation_raw:?}");
        }
        let color_id = utf16(&record.payload.color_reference_utf16);
        let color = data
            .kingdom_colors
            .iter()
            .find(|(c, _)| c.eq_ignore_ascii_case(&color_id))
            .map_or([1.0, 1.0, 1.0], |c| c.1)
            .map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
        let team = if independent {
            crate::setup::INDEPENDENT_TEAM | slot as u32
        } else {
            let saved = record.payload.team_handle.unwrap_or(0);
            map.team_ids.iter().position(|t| *t == saved).map_or(map.teams.len() as u32 + k, |t| t as u32)
        };
        let won = record.payload.word_19c == Some(1);
        world.kingdoms.push(Kingdom {
            id: k,
            name: record.payload.display_text_utf16.as_deref().map_or_else(|| utf16(&record.payload.display_key_utf16), utf16),
            nation,
            team,
            color,
            controller: if independent { Controller::Independent } else { controller(&id) },
            stockpile: [0.0; 3],
            income: [0.0; 3],
            unit_limit: 0.0,
            units_used: 0.0,
            // 4E9720 (+0x19C): 0 playing, 1 won, 2 defeated (`004e2ea0` initializes 0x23b/0x23c to 1).
            defeated: record.payload.word_19c == Some(2),
            independent,
        });
        if won && !independent && world.winner.is_none() {
            world.winner = Some(team);
        }
        let kb = world.books.kingdom_mut(k, resources);
        kb.name_counts.clone_from(&map.slots[slot].name_counts);
        for r in &record.payload.resources_1c4.values {
            let name = utf16(&r.reference_utf16);
            if let Some(i) = data.resource_index(&name) {
                kb.stockpiled[i] = f32::from_bits(r.word);
            } else {
                notes.push(format!("kingdom {id}: stockpile of unknown resource {name}"));
            }
        }
        if let Some(properties) = &record.payload.properties {
            for p in &properties.values {
                // 0x4E8A73 -> 0x503080: GKingdom::Load keeps only kind 1..=3
                // ("kingdom load ignoring prop %s"); kind=0xa structure
                // TechnologyProperty entries are re-added by spawn_actor below.
                if !p.word_08.is_some_and(|k| matches!(k, 1..=3)) {
                    continue;
                }
                let name = utf16(&p.reference_utf16);
                if data.property(&name).is_some() {
                    kb.technology_sources.push((name.clone(), None));
                    if !kb.technologies.iter().any(|t| t.eq_ignore_ascii_case(&name)) {
                        kb.technologies.push(name);
                    }
                }
            }
        }
    }
    world.books.relations = crate::setup::relations(&world, &map, &slot_kingdom, players);
    for (s, k) in slot_kingdom.iter().enumerate() {
        if let Some(k) = k {
            world.ids.bind_kingdom(*k, s);
        }
    }

    // The things.
    let owner_of = |thing: &SavedThing| -> Option<usize> {
        let handle = thing.record.actor.as_ref()?.owner_handle;
        if handle == 0 {
            return None;
        }
        map.slots.iter().position(|s| s.serialized_id == Some(handle))
    };
    let mut kept: BTreeMap<usize, Kept> = BTreeMap::new();
    let mut scenery = 0usize;
    let (mut projectiles, mut aircraft, mut trailers, mut dead, mut unknown, mut partial) = (0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
    let trailer_defs: std::collections::BTreeSet<DefId> = data.defs.iter().filter_map(|d| d.trailer).collect();
    for index in 0..things.entries.len() {
        let entry = &things.entries[index];
        let thing = &entry.thing;
        if thing.partial.is_some() {
            partial += 1;
        }
        if entry.organization.is_some() {
            continue; // its organization's turn below
        }
        let id = utf16(&thing.record.thing_id_utf16);
        let Some(def) = data.find(&id) else {
            unknown += 1;
            continue;
        };
        let d = data.def(def);
        if thing.record.class_code == 8 {
            continue; // a GGroup: see the notes
        }
        if thing.record.actor.is_none() || !d.actor_data {
            world.books.scenery.push(index);
            // Permanent trampled objects have no updater left to publish
            // their appearance. Restore them immediately, without replaying FX.
            if let Some(words) = map.placed.get(index).and_then(|p| p.breakable).filter(|w| w[0] != 0) {
                world.books.doodad_breakable.insert(index as u32, crate::doodad::BreakableWords::from_saved(words));
            }
            scenery += 1;
            continue;
        }
        if trailer_defs.contains(&def) {
            trailers += 1;
            continue;
        }
        if d.category.eq_ignore_ascii_case("PROJECTILE") || thing.partial.as_deref().is_some_and(|p| p.contains("component 1:")) {
            projectiles += 1;
            continue;
        }
        if let Some(saved_air) = thing.aircraft.as_ref() {
            let state = thing.record.actor.as_ref().map_or(0, |a| a.state_low);
            if state & (STATE_DEAD | STATE_FALLING) != 0 {
                dead += 1;
                continue;
            }
            let slot = owner_of(thing);
            let kingdom = slot.and_then(|s| slot_kingdom[s]);
            let position = thing.record.thing.position_bits.map(f32::from_bits);
            let facing_vec = thing.record.thing.facing_bits.map(f32::from_bits);
            let at = glam::Vec2::new(position[0], position[1]);
            let yaw = map.placed[index].yaw;
            world.ids.request_placed(index);
            world.ids.restore_scope = true;
            let a = crate::production::spawn_single(&mut world, def, kingdom, at, yaw);
            world.ids.restore_scope = false;
            world.ids.clear_request(index);
            apply_actor(&mut world, a, thing, index, &mut notes);
            world.actors[a as usize].pos.z = position[2];
            world.actors[a as usize].facing = yaw;
            let mut flight = aa_movement::aircraft::AircraftState::new(d.speed_max, d.turn_radius);
            flight.on_ground = saved_air.byte_10;
            flight.cruise_speed = d.speed_max * f32::from_bits(saved_air.speed_fraction_bits);
            flight.cruise_altitude = f32::from_bits(saved_air.position_bits[2]);
            flight.circling = saved_air.byte_90;
            flight.group_a = (saved_air.groups[0] != 0).then_some(aa_movement::aircraft::GroupKey(saved_air.groups[0]));
            flight.group_b = (saved_air.groups[1] != 0).then_some(aa_movement::aircraft::GroupKey(saved_air.groups[1]));
            flight.group_c = (saved_air.groups[2] != 0).then_some(aa_movement::aircraft::GroupKey(saved_air.groups[2]));
            let ab = world.books.actor_mut(a);
            let mana = thing
                .components
                .iter()
                .find_map(|(_, c)| match c {
                    SavedComponent::Performer(p) => {
                        let m = (f64::from(f32::from_bits(p.multiplier_20)) * f64::from(d.mana_max)) as f32;
                        (m.is_finite() && m >= 0.0).then_some(m)
                    }
                    _ => None,
                })
                .unwrap_or(d.mana_max);
            let flags = thing.record.thing.serialized_flags;
            ab.aircraft = Some(crate::books::AircraftBooks {
                flight,
                hidden: flags & (1 << 30) != 0,
                denizen: flags & (1 << 2) != 0,
                scale: map.placed[index].scale,
                mana,
            });
            ab.flight_mover = Some(crate::combat::air::flight::Mover {
                speed: d.speed_max * f32::from_bits(saved_air.speed_fraction_bits),
                facing: facing_vec,
                requested: d.speed_max * f32::from_bits(saved_air.speed_fraction_bits),
                outside_map: false,
                failed: None,
            });
            kept.insert(index, Kept::Actor(a));
            aircraft += 1;
            continue;
        }
        let state = thing.record.actor.as_ref().map_or(0, |a| a.state_low);
        if state & (STATE_DEAD | STATE_FALLING) != 0 {
            dead += 1;
            continue;
        }
        let slot = owner_of(thing);
        let kingdom = slot.and_then(|s| slot_kingdom[s]);
        if slot.is_none_or(|s| map.slots[s].independent) && !crate::setup::neutral_actor(&data, def) {
            world.books.scenery.push(index);
            scenery += 1;
            continue;
        }
        let position = thing.record.thing.position_bits.map(f32::from_bits);
        let at = glam::Vec2::new(position[0], position[1]);
        let yaw = map.placed[index].yaw;
        if let Some(org) = &thing.organization {
            let Some(k) = kingdom else {
                notes.push(format!("organization {id} without a kingdom"));
                continue;
            };
            world.ids.request_placed(index);
            world.ids.restore_scope = true;
            let o = crate::production::new_organization(&mut world, def, k, at, yaw, None);
            crate::creation::number_org(&mut world, o, k, name_number(thing));
            crate::hq::restore(&mut world, o, &thing.components);
            crate::player_orders::restore_formation(&mut world, o, org.formation)?;
            kept.insert(index, Kept::Org(o));
            world.orgs[o as usize].anchor = at;
            let member_entries: Vec<usize> = (0..things.entries.len()).filter(|&m| things.entries[m].organization.is_some_and(|(of, _)| of == index)).collect();
            for m in member_entries {
                let (_, member_slot) = things.entries[m].organization.unwrap_or((0, 0));
                let member = &things.entries[m].thing;
                let member_id = utf16(&member.record.thing_id_utf16);
                let Some(member_def) = data.find(&member_id) else {
                    unknown += 1;
                    continue;
                };
                let member_state = member.record.actor.as_ref().map_or(0, |a| a.state_low);
                if member_state & (STATE_DEAD | STATE_FALLING) != 0 {
                    dead += 1;
                    continue;
                }
                world.ids.request_placed(m);
                let pos = member.record.thing.position_bits.map(f32::from_bits);
                let a = crate::production::spawn_single(&mut world, member_def, Some(k), glam::Vec2::new(pos[0], pos[1]), map.placed[m].yaw);
                world.ids.clear_request(m);
                apply_actor(&mut world, a, member, m, &mut notes);
                world.actors[a as usize].org = Some(o);
                world.actors[a as usize].slot = Some(member_slot as u16);
                world.orgs[o as usize].members.push(a);
                kept.insert(m, Kept::Actor(a));
                restore_queue(&mut world, a, member, &mut notes);
            }
            world.ids.restore_scope = false;
            world.ids.clear_request(index);
            for (slot, component) in &thing.components {
                if *slot == 17
                    && let SavedComponent::Experience { word_08, .. } = component
                {
                    world.orgs[o as usize].experience = f32::from_bits(*word_08);
                }
            }
            let slots = d.slots.len();
            let ob = world.books.org_mut(o);
            ob.progress = vec![0.0; slots];
            ob.out_of_supply = state & STATE_OUT_OF_SUPPLY != 0;
        } else {
            world.ids.request_placed(index);
            world.ids.restore_scope = true;
            let a = crate::production::spawn_single(&mut world, def, kingdom, at, yaw);
            world.ids.restore_scope = false;
            world.ids.clear_request(index);
            apply_actor(&mut world, a, thing, index, &mut notes);
            kept.insert(index, Kept::Actor(a));
            restore_queue(&mut world, a, thing, &mut notes);
        }
    }

    // Stamp `saved_techs` after all saved structures finish spawning so
    // `kind=0xa` TechnologyProperty re-adds during load do not invalidate
    // `zones::stale_radii` for earlier loaded things.
    for kept_item in kept.values() {
        match *kept_item {
            Kept::Actor(a) => {
                let rev = world.actors[a as usize].kingdom.and_then(|k| world.books.kingdom(k)).map_or(0, |b| b.tech_revision);
                world.books.actor_mut(a).saved_techs = Some(rev);
            }
            Kept::Org(o) => {
                let k = world.orgs[o as usize].kingdom;
                let rev = world.books.kingdom(k).map_or(0, |b| b.tech_revision);
                world.books.org_mut(o).saved_techs = Some(rev);
            }
        }
    }

    // Restore saved component values (morale, health, supply stock/relay) before
    // `supply::init_loaded` (`0x58B0E0 -> 0x58AE10(0.0)` with `0x4F0460` active
    // during `0x4FC600`), then run record pass draws on the stream the GWORLD chunk holds.
    saved_component_values(&mut world, &things, &kept);
    crate::supply::init_loaded(&mut world);
    world.native_rng = stream;
    record_pass_draws(&mut world, &things, &kept);

    // The queue Load 0x50B8B0 and 0x50BFF0: every list as it was saved. An entry whose
    // thing did not become an actor stays on its list, delivered without effect.
    if let Some(saved) = &map.saved_queues {
        restore_lists(&mut world, saved, &[0, 1, 2], aa_world::queues::Kind::Periodic, &kept, &slot_kingdom, &things);
    }
    if let Some(saved) = &map.saved_deferred {
        restore_lists(&mut world, saved, &[DEFERRED, THINK], aa_world::queues::Kind::Deferred, &kept, &slot_kingdom, &things);
    }
    if let Some(mut e) = crate::fog::take_engine(&mut world) {
        e.sync_registered(&world);
        // Restore v7 per-tile explored_mask from TERRAIN chunk when present and non-empty.
        if let Ok(tc) = archive.decode_chunk("TERRAIN", 1 << 30)
            && let Ok(terrain) = aa_mapworld::terrain::TerrainChunk::decode(&tc)
            && terrain.version == 7
            && terrain.tiles.len() == e.map.tiles.len()
        {
            let mut explored_tiles = 0usize;
            for (dst, src) in e.map.tiles.iter_mut().zip(terrain.tiles.iter()) {
                let mask = u32::from(src.explored_mask());
                if mask != 0 {
                    dst.fog = (dst.fog & !0xFFFF) | mask;
                    explored_tiles += 1;
                }
            }
            if explored_tiles > 0 {
                notes.push(format!("restored explored fog mask on {explored_tiles} terrain tiles"));
            }
        }
        // Restore saved per-kingdom fog memories (`GObject` sightings, 0x4EC7A0).
        let mut memories_restored = 0usize;
        for (&index, &k) in &kept {
            let Kept::Actor(a) = k else { continue };
            let actor_def = world.actors[a as usize].def;
            let actor_health = world.actors[a as usize].health;
            let actor_facing = world.actors[a as usize].facing;
            let actor_kingdom = world.actors[a as usize].kingdom;
            for s in &things.entries[index].thing.sightings {
                let Some(viewer_k) = slot_kingdom.get(s.kingdom as usize).copied().flatten() else {
                    continue;
                };
                if viewer_k as usize >= e.parts.memory.len() {
                    continue;
                }
                let def_id = utf16(&s.definition);
                let mem_def = world.data.find(&def_id).unwrap_or(actor_def);
                let pos_x = f32::from_bits(s.position_bits[0]);
                let pos_y = f32::from_bits(s.position_bits[1]);
                let pos_z = world.map.height_at(glam::Vec2::new(pos_x, pos_y));
                let mem = crate::zones::Memory {
                    def: mem_def,
                    pos: glam::Vec3::new(pos_x, pos_y, pos_z),
                    facing: actor_facing,
                    kingdom: actor_kingdom,
                    health: actor_health,
                };
                e.parts.memory[viewer_k as usize].insert(a, mem);
                memories_restored += 1;
            }
        }
        if memories_restored > 0 {
            notes.push(format!("restored {memories_restored} fog memory sightings from GObject records"));
        }
        crate::fog::put_engine(&mut world, e);
    }
    crate::scheduler::sync_clock(&mut world);

    crate::special_ops::attach(&mut world, generals);
    let mut order_index = 0u32;
    for record in &order {
        let k = order_index;
        order_index += 1;
        let Some(commander) = &record.payload.commander else { continue };
        let Some(general) = commander.reference_utf16.as_deref().map(utf16).filter(|g| !g.is_empty()) else { continue };
        crate::special_ops::set_general(&mut world, k, Some(&general));
        if let Some(state) = &commander.state {
            crate::special_ops::restore_commander(&mut world, k, f32::from_bits(state.word_0c), state.abilities.values.iter().map(|a| f32::from_bits(a.word_10)).collect());
        }
    }

    // Restore DenizenComponent (slot 10) inventories and DENIZEN_GROUPS sorties.
    let (denizen_bases, denizen_groups) = restore_denizens(&mut world, &archive, &things, &kept);
    if denizen_bases > 0 || denizen_groups > 0 {
        notes.push(format!(
            "restored {denizen_bases} denizen bases (slot 10) and {denizen_groups} in-flight denizen groups (DENIZEN_GROUPS)"
        ));
    }

    // Restore component-1 (ProjectileComponent v4) in-flight projectiles into `world.combat.projectiles`.
    let projectiles_restored = restore_projectiles(&mut world, &things);
    if projectiles_restored > 0 {
        notes.push(format!(
            "restored {projectiles_restored} in-flight projectiles from native component-1 records"
        ));
    }

    // Restore kingdom statistics (`GKingdom +0x32C/+0x334/+0x338/+0x340`) when present,
    // falling back to zeroed start_world statistics when absent.
    crate::statistics::start_world(&mut world);
    let (stats_kingdoms, recruit_items) = restore_kingdom_statistics(&mut world, &order, &map, &slot_kingdom);
    if stats_kingdoms > 0 {
        notes.push(format!("restored kingdom statistics/snapshots for {stats_kingdoms} kingdoms"));
    }
    if recruit_items > 0 {
        notes.push(format!("parsed {recruit_items} saved kingdom recruitment list items (GKingdom +0x220)"));
    }
    crate::economy::refresh(&mut world);
    // 0058a470: restored Structure queue items hold their saved `current_upkeep`
    // in the kingdom's consumption (`0x4E48C0`).
    let queued_upkeep: Vec<(crate::world::KingdomId, Vec<f32>)> = world
        .books
        .actors
        .iter()
        .enumerate()
        .filter_map(|(a, b)| {
            let actor = world.actors.get(a)?;
            (actor.alive && !actor.removed && !b.queue.items.is_empty())
                .then_some(actor.kingdom?)
                .map(|k| (k, b))
        })
        .flat_map(|(k, b)| {
            b.queue
                .items
                .iter()
                .filter(|it| !it.current_upkeep.is_empty())
                .map(move |it| (k, it.current_upkeep.clone()))
        })
        .collect();
    for (k, upkeep) in queued_upkeep {
        crate::economy::adjust_consumption(&mut world, k, &upkeep, true);
    }
    for k in 0..world.kingdoms.len() as u32 {
        crate::economy::publish(&mut world, k);
    }
    let resumed = apply_saved_minds(&mut world, &things, &kept);
    // Attach scripted TRIGGERS / OBJECTIVES / MAPSTRINGS / SUN from the saved archive
    // without touching the world RNG stream.
    let triggers_attached = if archive.decode_chunk("TRIGGERS", 1 << 30).is_ok() {
        crate::triggers::attach_bytes(&mut world, bytes.to_vec(), std::path::Path::new(""))
    } else {
        false
    };
    world.begin_battle();

    if resumed > 0 {
        notes.push(format!(
            "a rendition: {resumed} Minds on a state aa-play does not host (a lone kill, a retreat, an explore) had their saved commands given again as new orders"
        ));
    }
    if triggers_attached {
        notes.push(format!(
            "attached {} saved map triggers from TRIGGERS/OBJECTIVES chunks",
            crate::triggers::trigger_states(&world).len()
        ));
    }
    notes.push(format!(
        "a saved world, restored in part at tick {}: {} kingdoms, {} actors, {} organizations, {} scenery, {} list entries kept",
        w.word_dc,
        world.kingdoms.len(),
        world.actors.len(),
        world.orgs.len(),
        scenery,
        kept.len()
    ));
    for (count, what) in [
        (aircraft, "aircraft restored from saved AircraftComponent (Mind bytecode 51C3C0 not yet hosted natively)"),
        (projectiles.saturating_sub(projectiles_restored), "projectiles in flight (unrecognized component 1 layout)"),
        (trailers, "trailers (aa-play draws none)"),
        (dead, "corpses"),
        (unknown, "things of definitions this data lacks"),
        (partial.saturating_sub(projectiles_restored), "records read in part"),
    ] {
        if count > 0 {
            notes.push(format!("note: {count} {what}"));
        }
    }
    notes.push(
        "not restored from native-only RSG without AA_STATE: the AI's state, GGroups, \
         and multi-segment aircraft paths"
            .to_owned(),
    );
    Ok(Restored { world, notes })
}

/// Restore a live battle world saved with [`crate::saved_write::save_rsg`] or
/// [`crate::saved_write::save_rsg_minimal`] (containing an `AA_STATE` chunk), recovering
/// every public subsystem state for deterministic continuation across `step()`:
/// aircraft & airfield/carrier sorties, in-flight projectiles, transports (including
/// water landing craft & falling cargo), fog of war explored/visible bitmaps and
/// memories, scheduler queues, combat/performer/defender/morale state, supply,
/// production queues, special operations, orders, formations, rally points, and
/// archive triggers/objectives.
pub fn restore_live(
    bytes: &[u8],
    archive: &MapArchive,
    state: crate::saved_write::LiveBattleState,
    data: Arc<GameData>,
    generals: Arc<GeneralData>,
    map: Arc<GameMap>,
    _controller: &dyn Fn(&str) -> Controller,
) -> anyhow::Result<Restored> {
    use crate::saved_write::{LiveBattleState, TargetRefSnapshot};
    let mut notes = Vec::new();
    let LiveBattleState {
        version: _,
        session_started,
        tick,
        time_bits,
        clock,
        rng_state,
        winner,
        events,
        sai_orders,
        kingdoms,
        actors,
        orgs,
        mut books,
        group_offset_bits,
        doodad_breakable,
        combat,
        fog,
        queues,
        special_ops,
        orders,
        player_orders,
        triggers,
        ids,
    } = state;
    let mut world = World::empty(data, map, 0);
    world.session_started = session_started;
    world.tick = tick;
    world.time = f32::from_bits(time_bits);
    world.clock.tick = clock[0];
    world.clock.begin = aa_simulation::FloatBits(clock[1]);
    world.clock.end = aa_simulation::FloatBits(clock[2]);
    world.clock.step = aa_simulation::FloatBits(clock[3]);
    world.native_rng = aa_simulation::NativeRng { state: rng_state };
    world.winner = winner;
    world.events = events;
    world.sai_orders = sai_orders;
    world.kingdoms = kingdoms;
    world.actors = actors;
    world.orgs = orgs;
    for (id, bits) in group_offset_bits {
        if let Some(m) = books.groups.get_mut(&id) {
            m.offset = bits.map(f32::from_bits);
        }
    }
    world.books = books;
    for (idx, w) in doodad_breakable {
        world.books.doodad_breakable.insert(idx, crate::doodad::BreakableWords::from_saved(w));
    }

    // Rebind actors before any next-fit allocations, including the
    // off-map identities still held by a kingdom's detection memory.
    for &(a, raw) in &ids.actor_gtids {
        let Some(actor) = world.actor(a) else { continue };
        // Older snapshots inferred the trailer's body timer from an
        // unbound truck. A bound truck with no trailer means it expired.
        if ids.trailer_gtids.is_none() && actor.on_map() && world.data.def(actor.def).trailer.is_some() {
            continue;
        }
        world.ids.restore_actor(a, raw);
    }
    for &(a, raw) in ids.trailer_gtids.as_deref().unwrap_or_default() {
        if world.actor_on_map(a).is_some() && world.ids.actor(a).is_some() {
            world.ids.restore_trailer(a, raw);
        }
    }
    // Preserve the identity used by queue 0 without launching another
    // projectile or consuming another random value during restoration.
    for p in &special_ops.pending {
        if let Some((raw, _, _)) = p.flight
            && let Some(&(_, def)) = ids.transient_gtids.iter().find(|&&(id, _)| id == raw)
            && (def as usize) < world.data.defs.len()
        {
            world.ids.restore_transient(raw, def);
        }
    }
    // Bind kingdom slots in NativeIds.
    for &(k, slot) in &ids.kingdom_slots {
        world.ids.bind_kingdom(k, slot);
    }
    // Restore combat state (projectiles, orgs, actors, turrets, performers, defenders, tasks).
    let target = |t: TargetRefSnapshot| t.into_target();
    let mut st = crate::combat::CombatState::default();
    st.trailer_bombards = combat.trailer_bombards.into_iter().map(|(source, truck, at, timeout)| crate::combat::TrailerBombard {
        source: target(source), truck, at: f32::from_bits(at), timeout: f32::from_bits(timeout),
    }).collect();
    st.projectiles = combat
        .projectiles
        .into_iter()
        .map(|p| {
            let thing = p.gtid.and_then(|_| world.ids.created_transient(world.actors.get(p.shooter as usize).map_or(0, |a| a.def)));
            crate::combat::Projectile {
                event_kind: p.event_kind,
                shooter: p.shooter,
                weapon: p.weapon,
                target: p.target,
                origin: glam::Vec2::new(f32::from_bits(p.origin_bits[0]), f32::from_bits(p.origin_bits[1])),
                launched_tick: p.launched_tick,
                point: glam::Vec2::new(f32::from_bits(p.point_bits[0]), f32::from_bits(p.point_bits[1])),
                remaining: f32::from_bits(p.remaining_bits),
                thing,
            }
        })
        .collect();
    for o in combat.orgs {
        st.orgs.push(crate::combat::OrgCombat {
            initialized: o.initialized,
            or_list: aa_combat::or_actor_list::CachedActorList {
                gtids: o.or_list_gtids,
                refreshed_bits: o.or_list_refreshed_bits,
            },
            saved_morale_living: o.saved_morale_living,
            destroyed: o.destroyed,
            engage: o.engage.into_iter().map(|(t, priority)| crate::combat::EngageTarget { target: target(t), priority }).collect(),
            engage_exit_pending: false,
            explicit: o.explicit.map(target),
            kill_is_move: o.kill_is_move,
            resumed_kill_is_move: o.resumed_kill_is_move,
            move_is_kill: o.move_is_kill,
            saved_order: o.saved_order,
            auto_order: o.auto_order,
            pending_targets: o.pending_targets.into_iter().map(target).collect(),
            seen_order: o.seen_order,
            previous_order: o.previous_order,
            next_think: f32::from_bits(o.next_think_bits),
            next_sleep_think: f32::from_bits(o.next_sleep_think_bits),
            position: glam::Vec2::new(f32::from_bits(o.position_bits[0]), f32::from_bits(o.position_bits[1])),
            living: o.living,
            slots: o.slots,
            current_combat_value: f32::from_bits(o.current_combat_value_bits),
            maximum_combat_value: f32::from_bits(o.maximum_combat_value_bits),
            engaged_by: o.engaged_by,
            defended_by: o.defended_by,
            behavior_8d: o.behavior_8d,
            rescan_8e: o.rescan_8e,
            zoc_rescan: o.zoc_rescan,
            pending_rout: o.pending_rout,
            bombarding: o
                .bombarding
                .into_iter()
                .map(|b| crate::combat::BombardTarget {
                    target: target(b.target),
                    at: f32::from_bits(b.at_bits),
                    timeout: f32::from_bits(b.timeout_bits),
                })
                .collect(),
            attacked_by: o.attacked_by.into_iter().map(target).collect(),
            morale_max: f32::from_bits(o.morale_max_bits),
            breakpoint: f32::from_bits(o.breakpoint_bits),
            engaged_latch: o.engaged_latch,
            engage_latch: o.engage_latch,
            attack_efficiency: f32::from_bits(o.attack_efficiency_bits),
            attack_efficiency_desired: f32::from_bits(o.attack_efficiency_desired_bits),
            eff_actual_locked: o.eff_actual_locked,
            actual_eff_state: o.actual_eff_state,
            exhausted: o.exhausted,
            targeted_state: o.targeted_state,
            routing: o.routing.map(|(since, dest, next)| crate::combat::Rout {
                since: f32::from_bits(since),
                destination: dest.map(|d| glam::Vec2::new(f32::from_bits(d[0]), f32::from_bits(d[1]))),
                next_think: f32::from_bits(next),
            }),
            reform: o.reform.map(|(since, next)| crate::combat::Reform {
                since: f32::from_bits(since),
                next_think: f32::from_bits(next),
            }),
            exhausted_state: o.exhausted_state,
            level: o.level,
            rest_since: o.rest_since_bits.map(f32::from_bits),
            entrenched: o.entrenched,
            last_hit: o.last_hit.map(|(a, t)| (a, f32::from_bits(t))),
            action_mask_morale: o.action_mask_morale_bits.map(f32::from_bits),
            task: o.task.and_then(|t| t.into_task()),
            pending_order: None,
            task_order: o.task_order,
            task_think: f32::from_bits(o.task_think_bits),
        });
    }
    for a in combat.actors {
        let mut ac = crate::combat::ActorCombat::default();
        ac.initialized = a.initialized;
        ac.max_health = f32::from_bits(a.max_health_bits);
        ac.last_hit = a.last_hit.map(|(s, t)| (s, f32::from_bits(t)));
        ac.kingdom_hit_at = a.kingdom_hit_at_bits.map(f32::from_bits);
        ac.ready_at = f32::from_bits(a.ready_at_bits);
        ac.next_think = f32::from_bits(a.next_think_bits);
        ac.queued_death = a.queued_death;
        ac.died_at = a.died_at_bits.map(f32::from_bits);
        ac.dead_at = f32::from_bits(a.dead_at_bits);
        ac.remove_at = f32::from_bits(a.remove_at_bits);
        ac.last_damage = a.last_damage.map(|(amt, dt)| (f32::from_bits(amt), dt));
        ac.death_clip = a.death_clip;
        ac.targeted = a.targeted;
        ac.defended_by = a.defended_by;
        ac.defender = crate::combat::defender::DefenderState {
            intruders: a.defender.intruders.into_iter().map(target).collect(),
            targets: a.defender.targets,
            engaged: a.defender.engaged.into_iter().map(|(id, t)| (id, target(t))).collect(),
        };
        ac.performer_value = f32::from_bits(a.performer_value_bits);
        ac.bombarding = a
            .bombarding
            .into_iter()
            .map(|b| crate::combat::BombardTarget {
                target: target(b.target),
                at: f32::from_bits(b.at_bits),
                timeout: f32::from_bits(b.timeout_bits),
            })
            .collect();
        ac.attacked_by = a.attacked_by.into_iter().map(target).collect();
        ac.history = a.history.into_iter().map(|(t, amt)| (f32::from_bits(t), f32::from_bits(amt))).collect();
        ac.roe_retry_at = f32::from_bits(a.roe_retry_at_bits);
        ac.turrets = a
            .turrets
            .into_iter()
            .map(|t| crate::combat::TurretState {
                yaw: f32::from_bits(t.yaw_bits),
                prev: f32::from_bits(t.prev_bits),
                last_used: f32::from_bits(t.last_used_bits),
                active: t.active,
                aim: t.aim_bits.map(|p| glam::Vec2::new(f32::from_bits(p[0]), f32::from_bits(p[1]))),
            })
            .collect();
        ac.performer = crate::combat::performer::Run {
            state: a.performer.state,
            current: a.performer.current,
            last_ability: a.performer.last_ability,
        };
        ac.engage_target = a.engage_target.map(target);
        ac.task = a.task.and_then(|t| t.into_task());
        ac.task_order = a.task_order;
        ac.task_think = f32::from_bits(a.task_think_bits);
        ac.aim = a.aim.and_then(|aim| match aim.kind {
            0 => {
                let p = aim.point_bits?;
                Some(crate::combat::tasks::Aim::Point(glam::Vec2::new(f32::from_bits(p[0]), f32::from_bits(p[1]))))
            }
            1 => Some(crate::combat::tasks::Aim::Actor(aim.actor?)),
            2 => Some(crate::combat::tasks::Aim::Repair(aim.actor?)),
            _ => None,
        });
        ac.recharge_tick = a.recharge_tick;
        st.actors.push(ac);
    }
    world.combat = st;

    // Restore scheduler queues in exact bucket order and cursor position.
    for q in queues {
        let on_queue_zero: Vec<KingdomId> = q
            .buckets
            .iter()
            .flatten()
            .filter_map(|&(key, _)| if let Some(Owner::Kingdom(k)) = Owner::from_key(key) { Some(k) } else { None })
            .collect();
        let saved = aa_world::queues::restoration::SavedQueue {
            id: q.id,
            kind: if q.deferred { aa_world::queues::Kind::Deferred } else { aa_world::queues::Kind::Periodic },
            current: q.current,
            buckets: q.buckets,
        };
        crate::scheduler::restore_saved_list(&mut world, saved, on_queue_zero);
    }
    crate::scheduler::sync_clock(&mut world);

    // Restore fog of war mode, explored/visible tile bitmap, and per-kingdom memories.
    world.fog.mode = fog.mode.map(|m| match m {
        0 => crate::fog::FogMode::None,
        1 => crate::fog::FogMode::Explored,
        _ => crate::fog::FogMode::Full,
    });
    crate::fog::ensure(&mut world);
    world.fog.width = fog.width;
    world.fog.height = fog.height;
    world.fog.tile = f32::from_bits(fog.tile_bits);
    world.fog.revision = fog.revision;
    if let Some(mut e) = crate::fog::take_engine(&mut world) {
        e.parts.fog_on = fog.fog_on;
        for (dst, src) in e.map.tiles.iter_mut().zip(fog.tiles.iter().copied()) {
            dst.fog = src;
        }
        e.parts.memory = fog
            .memory
            .into_iter()
            .map(|list| {
                list.into_iter()
                    .map(|(a, m)| {
                        (
                            a,
                            crate::zones::Memory {
                                def: m.def,
                                pos: glam::Vec3::new(
                                    f32::from_bits(m.pos_bits[0]),
                                    f32::from_bits(m.pos_bits[1]),
                                    f32::from_bits(m.pos_bits[2]),
                                ),
                                facing: f32::from_bits(m.facing_bits),
                                kingdom: m.kingdom,
                                health: f32::from_bits(m.health_bits),
                            },
                        )
                    })
                    .collect()
            })
            .collect();
        if e.parts.memory.len() < 16 {
            e.parts.memory.resize_with(16, BTreeMap::new);
        }
        crate::fog::put_engine(&mut world, e);
    }

    // Restore special operations (commanders, enchantments, pending impacts, mods).
    crate::special_ops::attach(&mut world, generals);
    world.special_ops.starting_experience = special_ops.starting_experience_bits.map(f32::from_bits);
    world.special_ops.uncontrollable = special_ops.uncontrollable;
    world.special_ops.commanders = special_ops
        .commanders
        .into_iter()
        .map(|c| crate::special_ops::Commander {
            general: c.general,
            experience: f32::from_bits(c.experience_bits),
            maximum: f32::from_bits(c.maximum_bits),
            last_use: c.last_use_bits.into_iter().map(|t| t.map(f32::from_bits)).collect(),
            summoned: c
                .summoned
                .into_iter()
                .map(|list| {
                    list.into_iter()
                        .map(|s| {
                            if s.org {
                                crate::special_ops::Summoned::Org(s.id)
                            } else {
                                crate::special_ops::Summoned::Actor(s.id)
                            }
                        })
                        .collect()
                })
                .collect(),
            use_count: c.use_count,
        })
        .collect();
    world.special_ops.enchantments = special_ops
        .enchantments
        .into_iter()
        .filter_map(|e| {
            let target = if e.target_org {
                crate::special_ops::OpTarget::Org(e.target_id)
            } else {
                crate::special_ops::OpTarget::Actor(e.target_id)
            };
            let source = if let Some((general, ability, effect)) = e.source.special_op {
                crate::special_ops::EnchantmentSource::SpecialOp { general, ability, effect }
            } else {
                crate::special_ops::EnchantmentSource::Weapon(Box::new(e.source.weapon?))
            };
            Some(crate::special_ops::Enchanted {
                target,
                kingdom: e.kingdom,
                source,
                created: f32::from_bits(e.created_bits),
            })
        })
        .collect();
    for p in special_ops.pending {
        let effect = crate::special_ops::Pending::Impact {
            kingdom: p.kingdom,
            general: p.general,
            ability: p.ability,
            at: f32::from_bits(p.at_bits),
            center: glam::Vec2::new(f32::from_bits(p.center_bits[0]), f32::from_bits(p.center_bits[1])),
            target: p.target.map(|(is_org, id)| {
                if is_org {
                    crate::special_ops::OpTarget::Org(id)
                } else {
                    crate::special_ops::OpTarget::Actor(id)
                }
            }),
        };
        if let Some((id, launched_tick, bits)) = p.flight
            && matches!(world.ids.thing(id), Some(crate::ids::Thing::Transient(_)))
            && world.is_scheduled(Owner::Projectile(id))
        {
            let flight = crate::special_ops::Flight { launched_tick, remaining: f32::from_bits(bits), effect };
            world.special_ops.flights.insert(id, flight);
        } else {
            world.special_ops.pending.push(effect);
        }
    }
    let restore_mods = |m: crate::saved_write::ModsSnapshot| crate::special_ops::Mods {
        av: f32::from_bits(m.av_bits),
        av_melee: f32::from_bits(m.av_melee_bits),
        av_ranged: f32::from_bits(m.av_ranged_bits),
        dv: f32::from_bits(m.dv_bits),
        health: f32::from_bits(m.health_bits),
        speed: f32::from_bits(m.speed_bits),
        recharge: f32::from_bits(m.recharge_bits),
        resupply: f32::from_bits(m.resupply_bits),
        resist: m.resist_bits.into_iter().map(f32::from_bits).collect(),
        immune: m.immune,
        ability_effects: m.ability_effects,
        periodic_damage: m.periodic_damage.into_iter().map(|(t, v)| (t, f32::from_bits(v))).collect(),
        periodic_heal: f32::from_bits(m.periodic_heal_bits),
        periodic_heals: m.periodic_heals_bits.into_iter().map(f32::from_bits).collect(),
        flags: m.flags,
    };
    world.special_ops.mods = special_ops.mods.into_iter().map(restore_mods).collect();
    world.special_ops.org_mods = special_ops.org_mods.into_iter().map(restore_mods).collect();

    // Restore order side state.
    for (o, kind, order) in orders.orgs {
        let state = match (kind, order) {
            (0, _) => crate::orders::MindState::Guard,
            (1, Some(order)) => crate::orders::MindState::Retreat { order },
            _ => crate::orders::MindState::Explore,
        };
        world.orders.orgs.insert(o, state);
    }
    world.orders.next_aux = orders.next_aux_bits.map(|b| glam::Vec2::new(f32::from_bits(b[0]), f32::from_bits(b[1])));
    world.orders.move_onto = orders.move_onto;

    // Restore formations & rally points.
    for (o, f) in player_orders.desired_formations {
        if let Some(idx) = f {
            let _ = crate::player_orders::restore_formation(&mut world, o, idx as i32);
        }
    }
    for (o, f) in player_orders.current_formation {
        world.player_orders.current_formation.insert(o, f);
    }
    for (building, xy) in player_orders.rally_points {
        if let Some(kingdom) = world.actors.get(building as usize).and_then(|a| a.kingdom) {
            let _ = crate::player_orders::command(
                &mut world,
                &crate::world::Command::SetRallyPoint {
                    kingdom,
                    building,
                    at: glam::Vec2::new(f32::from_bits(xy[0]), f32::from_bits(xy[1])),
                },
            );
        }
    }

    // Attach scripted triggers/objectives from the archive if present and restore mission results.
    if archive.decode_chunk("TRIGGERS", 1 << 30).is_ok() {
        crate::triggers::attach_bytes(&mut world, bytes.to_vec(), std::path::Path::new(""));
    }
    for (k, result) in triggers.mission_results {
        if result != 0 {
            crate::triggers::set_mission_result(&mut world, k, result);
        }
    }
    world.triggers.notes.extend(triggers.notes);

    notes.push(format!(
        "restored live AA_STATE at tick {}: {} kingdoms, {} actors, {} orgs, {} projectiles, {} sorties, {} fog tiles",
        world.clock.tick,
        world.kingdoms.len(),
        world.actors.len(),
        world.orgs.len(),
        world.combat.projectiles.len(),
        world.books.groups.len(),
        world.fog.engine.as_ref().map_or(0, |e| e.map.tiles.len())
    ));
    notes.push(
        "note: private runtime internals in movement.rs (in-flight Mover paths/jobs), ids.rs \
         (organization and transient GTID slots), and triggers.rs (live script variables/timers) are not yet \
         exposed for snapshotting outside their owning modules"
            .to_owned(),
    );
    Ok(Restored { world, notes })
}

/// The Minds' Loads over what the record pass made (`crate::movement::restore_saved_minds`:
/// 0x536340 and 0x528C20 with the Mover and the Character), then what `crate::combat`
/// holds of a regiment's Mind, by the state on top of its saved stack: the engage list
/// (+1D8's records through 51FE60), the rout (+21C), the reform (+1C8), the exhausted
/// state, and the order a Move state walks. No draws.
///
/// A rendition, said so in the notes: a state `aa-play` does not host as a Mind (a lone
/// kill, a retreat, an explore) is entered by giving its saved command again as a new
/// order. Natively nothing is ordered here; the stream stays the load's. Returns how many.
fn apply_saved_minds(world: &mut World, things: &SavedThings, kept: &BTreeMap<usize, Kept>) -> u32 {
    use aa_mind::saved_load::{Saved, decode};
    use crate::world::{Order, Unit};
    crate::movement::restore_saved_minds(world, kept);
    let stream = world.native_rng;
    let now = world.time;
    let mut st = std::mem::take(&mut world.combat);
    st.prepare(world);
    restore_performers(world, &mut st, things, kept);
    restore_defenders(world, &mut st, things, kept);
    let mut again = Vec::new();
    for (&index, &k) in kept {
        let entry = &things.entries[index];
        if entry.organization.is_some() {
            continue;
        }
        let Some(bytes) = entry.thing.mind.as_deref() else { continue };
        match k {
            Kept::Org(o) => {
                let Ok((Saved::Regiment(r), _)) = decode(Kind::Regiment, bytes) else { continue };
                let Some(base) = r.base.as_ref() else { continue };
                let state = entry.thing.record.actor.as_ref().map_or(0, |a| a.state_low);
                let state_high = entry.thing.record.actor.as_ref().and_then(|a| a.state_high).unwrap_or(0);
                let i = o as usize;
                st.orgs[i].exhausted = state & STATE_MIND_EXHAUSTED != 0;
                st.orgs[i].entrenched = state & STATE_ENTRENCHED != 0;
                st.orgs[i].targeted_state = state_high & STATE_HIGH_TARGETED != 0;
                for &[priority, gtid] in r.engage_records.iter().flatten() {
                    let target = match world.ids.thing(gtid) {
                        Some(crate::ids::Thing::Actor(a)) => crate::combat::TargetRef::Actor(a),
                        Some(crate::ids::Thing::Org(t)) => crate::combat::TargetRef::Org(t),
                        _ => continue,
                    };
                    crate::combat::insert_engage(&mut st, o, target, priority as i32);
                }
                let word = |offset: u32| {
                    r.stores.iter().rev().find_map(|s| match *s {
                        aa_mind::saved_load::Store::Word { offset: of, value } if of == offset => Some(value),
                        _ => None,
                    })
                };
                // The Kill state's reported actor state (0x51D8F0) depends on the
                // command already in the Mind at +20, including a move onto an enemy.
                st.orgs[i].kill_is_move = base.current_command.as_ref()
                    .and_then(|command| command.definition.as_deref())
                    .is_some_and(|name| utf16(name).eq_ignore_ascii_case("move"));
                st.orgs[i].move_is_kill = base.current_command.as_ref()
                    .and_then(|command| command.definition.as_deref())
                    .is_some_and(|name| utf16(name).eq_ignore_ascii_case("kill"));
                let walks = saved_walk(base);
                let top = base.stack.as_ref().and_then(|s| s.first().copied());
                let mind_key = crate::minds::ORGANIZATION_MIND | o;
                let guard_in_stack = world.books.minds.state(mind_key, CAI_GUARD).is_some_and(|s| {
                    world
                        .books
                        .minds
                        .arena
                        .minds
                        .get(&crate::minds::mind_id(mind_key))
                        .is_some_and(|m| m.stack.iter().any(|&slot| slot == Some(s)))
                });
                if guard_in_stack {
                    world.orders.orgs.insert(o, crate::orders::MindState::Guard);
                }
                // The Mind holds the fighting states on the ports (`movement::regiment::fight`)
                // unless its stack has a state that it does not.
                let on_mind = crate::movement::fight_state(world, o).is_some();
                let guard_on_mind = world.books.minds.top_offset(mind_key) == Some(CAI_GUARD);
                let state_active = |offset: u32| {
                    world
                        .books
                        .minds
                        .state(mind_key, offset)
                        .and_then(|s| world.books.minds.arena.states.get(&s))
                        .is_some_and(|s| s.status == 2)
                };
                let named = |offset: u32| match word(offset).and_then(|g| world.ids.thing(g)) {
                    Some(crate::ids::Thing::Actor(a)) => Some(crate::combat::TargetRef::Actor(a)),
                    Some(crate::ids::Thing::Org(t)) => Some(crate::combat::TargetRef::Org(t)),
                    _ => None,
                };
                match top {
                    Some(CAI_KILL) if on_mind => {
                        if let Some(t) = named(CAI_KILL + 0x10)
                            && let Some(rep) = crate::combat::representative(world, t)
                        {
                            let order = Order::Attack { target: rep };
                            st.orgs[i].explicit = Some(t);
                            st.orgs[i].seen_order = Some(order.clone());
                            crate::movement::restored_order(world, Unit::Org(o), order);
                        }
                    }
                    Some(CAI_CHASING) if on_mind => {
                        if let Some(rep) = named(CAI_CHASING + 0x10).and_then(|t| crate::combat::representative(world, t)) {
                            let order = Order::Attack { target: rep };
                            st.orgs[i].saved_order = Some(walks.unwrap_or(Order::Idle));
                            st.orgs[i].auto_order = Some(order.clone());
                            st.orgs[i].seen_order = Some(order.clone());
                            crate::movement::restored_order(world, Unit::Org(o), order);
                        }
                    }
                    Some(CAI_GUARD) if guard_on_mind => {
                        let order = if state_active(CAI_KILL) {
                            named(CAI_KILL + 0x10)
                                .and_then(|t| crate::combat::representative(world, t))
                                .map(|target| Order::Attack { target })
                        } else if state_active(CAI_MOVE) {
                            let to = glam::Vec2::new(
                                f32::from_bits(world.books.minds.word(mind_key, CAI_MOVE + 0x1c)),
                                f32::from_bits(world.books.minds.word(mind_key, CAI_MOVE + 0x20)),
                            );
                            Some(Order::Move { to, attack_move: false })
                        } else {
                            None
                        };
                        let pushed = if state & (1 << 1) != 0 {
                            Some(crate::movement::GuardActorState::Bombard)
                        } else if state & (1 << 0) != 0 {
                            Some(crate::movement::GuardActorState::Kill)
                        } else if state & (1 << 8) != 0 {
                            Some(crate::movement::GuardActorState::Move)
                        } else if state & (1 << 6) != 0 {
                            Some(crate::movement::GuardActorState::Guarding)
                        } else {
                            None
                        };
                        world.books.org_mut(o).guard_actor_state = pushed;
                        if let Some(order) = order {
                            st.orgs[i].seen_order = Some(order.clone());
                            crate::movement::restored_order(world, Unit::Org(o), order);
                        }
                    }
                    Some(CAI_REFORM) if on_mind => {}
                    Some(CAI_ENGAGE) => {
                        if let Some(rep) = st.orgs[i].current_target().and_then(|t| crate::combat::representative(world, t)) {
                            let order = Order::Attack { target: rep };
                            st.orgs[i].saved_order = Some(walks.unwrap_or(Order::Idle));
                            st.orgs[i].auto_order = Some(order.clone());
                            st.orgs[i].seen_order = Some(order.clone());
                            crate::movement::restored_order(world, Unit::Org(o), order);
                        }
                    }
                    Some(CAI_ROUT) => {
                        let since = word(CAI_ROUT + 0x10).map_or(now, f32::from_bits);
                        st.orgs[i].routing = Some(crate::combat::Rout { since, destination: None, next_think: now });
                    }
                    Some(CAI_REFORM) => {
                        let since = word(CAI_REFORM + 0x10).map_or(now, f32::from_bits);
                        st.orgs[i].reform = Some(crate::combat::Reform { since, next_think: now });
                    }
                    Some(CAI_EXHAUSTED) => st.orgs[i].exhausted_state = true,
                    Some(CAI_MOVE) => {
                        if let Some(order) = walks {
                            st.orgs[i].seen_order = Some(order.clone());
                            crate::movement::restored_order(world, Unit::Org(o), order);
                        }
                    }
                    Some(CAI_SLEEP | CAI_RAMPAGE | CAI_UNPACK) | None => {}
                    Some(_) => again.push(index),
                }
            }
            Kept::Actor(a) => {
                if !data_has_element_mind(world, a) {
                    continue;
                }
                let Ok((Saved::Element(e), _)) = decode(Kind::Element, bytes) else { continue };
                let Some(base) = e.base.as_ref() else { continue };
                use aa_mind::uai_thinks::element as offsets;
                match base.stack.as_ref().and_then(|s| s.first().copied()) {
                    Some(offsets::MOVE) => {
                        if let Some(order) = saved_walk(base) {
                            crate::movement::restored_order(world, Unit::Actor(a), order);
                        }
                    }
                    Some(offsets::SLEEP | offsets::DEPLOY | offsets::UNPACK | offsets::REATTACH) | None => {}
                    Some(offsets::ENGAGE | offsets::KILL) if world.actors[a as usize].org.is_some() => {}
                    Some(_) => again.push(index),
                }
            }
        }
    }
    world.combat = st;
    restore_saved_formations(world, things, kept);
    let mut resumed = 0;
    for index in again {
        let entry = &things.entries[index];
        let Some(bytes) = entry.thing.mind.as_deref() else { continue };
        let (kind, unit, kingdom) = match kept[&index] {
            Kept::Org(o) => (Kind::Regiment, Unit::Org(o), world.orgs[o as usize].kingdom),
            Kept::Actor(a) => match world.actors[a as usize].kingdom {
                Some(kingdom) => (Kind::Element, Unit::Actor(a), kingdom),
                None => continue,
            },
        };
        let Ok((saved, _)) = decode(kind, bytes) else { continue };
        let Some(base) = saved.base() else { continue };
        let Some(c) = base.current_command.as_ref().or_else(|| base.commands.first()) else { continue };
        let name = c.definition.as_deref().map_or_else(String::new, utf16).to_ascii_lowercase();
        let at = glam::Vec2::new(f32::from_bits(c.position_bits[0]), f32::from_bits(c.position_bits[1]));
        let target = (c.flags & 1 != 0).then(|| world.ids.thing(c.word10)).flatten();
        let target_actor = match target {
            Some(crate::ids::Thing::Actor(a)) => Some(a),
            Some(crate::ids::Thing::Org(o)) => world.orgs[o as usize].members.first().copied(),
            _ => None,
        };
        let target_unit = match target {
            Some(crate::ids::Thing::Actor(a)) => Some(Unit::Actor(a)),
            Some(crate::ids::Thing::Org(o)) => Some(Unit::Org(o)),
            _ => None,
        };
        let order = |order| crate::world::Command::Order { kingdom, units: vec![unit], order };
        let command = match (name.as_str(), target_actor) {
            ("kill", Some(target)) => crate::world::Command::Attack { kingdom, units: vec![unit], target },
            // 0x527E30 -> 0x51D920: a move on a hostile target is the Kill state.
            ("move", Some(target)) => {
                world.apply(crate::world::Command::Order { kingdom, units: vec![unit], order: crate::orders::ActorOrder::MoveOnto });
                crate::world::Command::Attack { kingdom, units: vec![unit], target }
            }
            ("kill", None) if c.flags & 4 != 0 => crate::world::Command::Move { kingdom, units: vec![unit], to: at, attack_move: true },
            ("guard", _) => {
                // 0x51F360: flag bit 3 supplies the guard direction (+0x20 / +0x24).
                let aux = (c.flags & 8 != 0).then(|| glam::Vec2::new(f32::from_bits(c.auxiliary_bits[0]), f32::from_bits(c.auxiliary_bits[1])));
                order(crate::orders::ActorOrder::Guard { target: target_unit, at, aux })
            }
            ("retreat", _) if c.flags & 4 != 0 => order(crate::orders::ActorOrder::Retreat { target: target_actor, at }),
            ("explore", _) if c.flags & 4 != 0 => order(crate::orders::ActorOrder::Explore { at, scalar: None }),
            _ => continue,
        };
        world.apply(command);
        resumed += 1;
    }
    world.native_rng = stream;
    crate::morale::restore_saved_efficiency(world);
    crate::movement::restore_saved_overlaps(world);
    resumed
}

/// `0x57D130` -> `0x57BFF0`: Organization::Load clears `+0x74` and invokes `0x57BFF0` with `+0x70`;
/// when the actor's Mind restores its `group 4` state bit, `0x57BFF0` selects the required formation
/// and calls `0x57BF50` -> `0x57BEF0`, recomputing `+0x78` slot offsets with reassignment.
fn restore_saved_formations(world: &mut World, things: &SavedThings, kept: &BTreeMap<usize, Kept>) {
    for (&index, &k) in kept {
        let Kept::Org(o) = k else { continue };
        let entry = &things.entries[index];
        if entry.organization.is_some() || entry.thing.mind.is_none() {
            continue;
        }
        let Some(actor) = entry.thing.record.actor.as_ref() else { continue };
        let bits = u64::from(actor.state_low) | (u64::from(actor.state_high.unwrap_or(0)) << 32);
        let Ok(group4) = aa_actors::state::group(bits, 4) else { continue };
        world.player_orders.current_formation.insert(o, None);
        let Some(state) = group4 else { continue };
        let def = world.data.def(world.orgs[o as usize].def);
        let desired = crate::player_orders::desired_formation(world, o);
        // ActorState::formation_required (Game/actor_states.tgi): BROKEN = None, COMBAT = combat, RETREAT = retreat, else DESIRED.
        let required = match state.index {
            2 | 3 | 9 | 10 | 11 | 14 | 18 => None,
            0 | 1 | 4 | 6 => def.combat_formation.or(desired),
            13 => def.retreat_formation.or(desired),
            _ => desired,
        };
        if required.is_some() {
            world.player_orders.current_formation.insert(o, required);
            crate::movement::restore_saved_slots(world, o);
        }
    }
}

/// The PerformerComponent's Load 0x57F970 (its Save is 0x57FE50) over what `crate::combat`
/// keeps of it. No draws.
/// - Every turret entry (+4C): +0 the yaw, +4 the yaw before, +8 when it last aimed, and,
///   when its +C flag is saved set, +10 the point of another ability's target. A saved
///   entry past the definition's turrets goes into the last one, as the Load does.
/// - +5C, the turret update being on, as `TurretState::active` of the turrets 0x57EF00
///   updates: those whose definition can reset (0x45DD10, byte +30).
/// - Of a Performer that is its thing's active component (the record tail's +E4 is slot
///   5): +10 the stage (0/1/2/3/4, continuing from the restored Queue-0/3 events), +20 mana
///   (multiplier * `mana_max`), +28 the target, +2C the point, +38 the ability's index and
///   +34 its ability (+14[+38], restored even when inactive), +3C the start, +40 the
///   animation's length, +44 the event kind and +58 the turret.
///
/// - Each ability's +10, its last use, as the recharge left on the port.
///
/// On the native trace of a saved game's film (F06), the first update then draws what the
/// original draws, value for value.
fn restore_performers(world: &mut World, st: &mut crate::combat::CombatState, things: &SavedThings, kept: &BTreeMap<usize, Kept>) {
    use crate::combat::x87;
    use aa_body::F32;
    let data = world.data.clone();
    for (&index, k) in kept {
        let Kept::Actor(a) = *k else { continue };
        let thing = &things.entries[index].thing;
        let Some(p) = thing.components.iter().find_map(|(_, c)| if let SavedComponent::Performer(p) = c { Some(p) } else { None }) else {
            continue;
        };
        let i = a as usize;
        let def = data.def(world.actors[i].def);
        // `combat::performer`'s own list: the definition's abilities but the Defender's.
        let abilities: Vec<u32> = def.weapons.iter().enumerate().filter(|(_, w)| !w.defender).map(|(k, _)| k as u32).collect();
        // The abilities' Loads, in +14's order: an ability's +10 is when it was last used
        // (-FLT_MAX: never), from which 0x4C83E0 counts its recharge. The port keeps the
        // recharge left, as `combat::use_performed` sets it at the use frame.
        let multiplier = crate::special_ops::mods(world, a).map_or(1.0, |m| (1.0 + m.recharge).max(st.rules().clamp_multiply));
        let now = world.time;
        for (&weapon, saved) in abilities.iter().zip(&p.abilities.values) {
            let last_use = f32::from_bits(saved.word_10);
            let w = &def.weapons[weapon as usize];
            let left = if last_use > -f32::MAX {
                x87::store(x87::sub(x87::load(w.recharge_time / multiplier), x87::sub(x87::load(now), x87::load(last_use)))).max(0.0)
            } else {
                0.0
            };
            if let Some(r) = world.actors[i].combat.recharge.get_mut(weapon as usize) {
                *r = left;
            }
        }
        let Some(c) = st.actors.get_mut(i) else { continue };
        for (b, saved) in p.states.values.iter().enumerate() {
            let Some(e) = c.turrets.len().checked_sub(1).map(|last| b.min(last)) else { break };
            let s = &mut c.turrets[e];
            s.yaw = f32::from_bits(saved.words_00_04[0]);
            s.prev = f32::from_bits(saved.words_00_04[1]);
            if let Some(w) = saved.word_08 {
                s.last_used = f32::from_bits(w);
            }
            if saved.present_byte.is_some_and(|f| f != 0)
                && let Some(point) = saved.words_10_14
            {
                s.aim = Some(glam::Vec2::new(f32::from_bits(point[0]), f32::from_bits(point[1])));
            }
        }
        let on = p.byte_5c.is_some_and(|b| b != 0);
        for (s, t) in c.turrets.iter_mut().zip(&def.turrets) {
            s.active = on && t.can_reset;
        }
        // 0x57FA2E..0x57FABC: Performer +0x34 is restored even when current_component != 5.
        c.performer.last_ability = usize::try_from(p.ability_index).ok().and_then(|k| abilities.get(k).copied()).map(|w| w as usize);
        let current = thing.tail.as_ref().is_some_and(|t| t.current_component == 5);
        if !current {
            continue;
        }
        let stage = p.word_10 as i32;
        let target_id = match world.ids.thing(p.word_28) {
            Some(crate::ids::Thing::Actor(t)) => t + 1,
            _ => 0,
        };
        // 0x57F9CA..0x57F9FD: mana = multiplier * mana_max, clamped to 0.0 when < 0 or NaN.
        let mana_val = (f64::from(f32::from_bits(p.multiplier_20)) * f64::from(def.mana_max)) as f32;
        let mana = if mana_val < 0.0 || mana_val.is_nan() { F32::ZERO } else { F32(mana_val.to_bits()) };
        c.performer.current = true;
        c.performer.state = Some(aa_combat::performer::Performer {
            owner: a,
            stage,
            active_ability: usize::try_from(p.ability_index).ok().and_then(|k| abilities.get(k).copied()),
            abilities,
            mana,
            target_id,
            target_position: [F32(p.words_2c_30[0]), F32(p.words_2c_30[1])],
            active_index: p.ability_index,
            started_at: F32(p.words_3c_40[0]),
            animation_length: F32(p.words_3c_40[1]),
            event_kind: p.word_44.unwrap_or(1),
            animation: None,
            turret_index: p.word_58 as i32,
        });
    }
}

/// `0x567020` inserts each pair at the head. PostLoad `0x5676B0` drops
/// invalid keys and recovers missing values using `0x4CE6C0(key)`.
fn defender_entries(
    world: &World,
    pairs: Option<&[[u32; 2]]>,
    targets: &[(usize, Option<crate::world::ActorId>)],
) -> Vec<(crate::world::ActorId, crate::combat::TargetRef)> {
    use crate::combat::{TargetRef, alive, target_ref};
    use crate::ids::Thing;
    if let Some(pairs) = pairs {
        pairs.iter().rev().filter_map(|&[key, value]| {
            let Thing::Actor(actor) = world.ids.thing(key)? else { return None };
            if !alive(world, actor) {
                return None;
            }
            let holder = match world.ids.thing(value) {
                Some(Thing::Actor(a)) if alive(world, a) => TargetRef::Actor(a),
                Some(Thing::Org(o)) if world.orgs.get(o as usize).is_some_and(|org| org.alive) => TargetRef::Org(o),
                _ => target_ref(world, actor),
            };
            Some((actor, holder))
        }).collect()
    } else {
        // Before version 2 the list was built from each Ability +0x14.
        targets.iter().rev().filter_map(|&(_, target)| {
            let actor = target.filter(|&a| alive(world, a))?;
            Some((actor, target_ref(world, actor)))
        }).collect()
    }
}

#[test]
fn defender_save_load_preserves_target_and_registered_holder() {
    use crate::combat::TargetRef;
    use crate::data::Def;
    use crate::world::{Order, Organization};
    use aa_mapworld::actor_payload::{CountedList, UpdatablePayload};
    use aa_mapworld::saved_components::DefenderPayload;
    use glam::{Vec2, Vec3};

    let mut data = GameData::default();
    data.defs.push(Def { health: 10.0, ..Default::default() });
    let mut world = World::empty(Arc::new(data), Default::default(), 1);
    let a = world.spawn_actor(0, None, Vec3::X, 0.0);
    let b = world.spawn_actor(0, None, Vec3::Y, 0.0);
    world.orgs.push(Organization {
        id: 0, def: 0, kingdom: 0, members: vec![b], hq: None, order: Order::Idle, anchor: Vec2::Y, heading: 0.0, morale: 1.0, experience: 0.0, alive: true,
    });
    world.actors[b as usize].org = Some(0);
    world.ids.created_org(0);
    let org = world.ids.org(0).unwrap().raw();
    let first = world.ids.actor(a).unwrap().raw();
    let second = world.ids.actor(b).unwrap().raw();
    // a has already left the organization. b's missing holder is rebuilt.
    let saved = SavedComponent::Defender(DefenderPayload {
        updatable: UpdatablePayload { version: 1, serialized_id: Some(10) },
        version: 2,
        abilities: Some(CountedList { serialized_count: 0, values: vec![] }),
        pairs: Some(CountedList { serialized_count: 3, values: vec![[first, org], [second, 0], [0, org]] }),
    });
    let mut bytes = crate::saved_write::Out::default();
    bytes.component(&saved).unwrap();
    let (decoded, used) = SavedComponent::decode_prefix(20, &bytes.0).unwrap();
    assert_eq!(used, bytes.0.len());
    assert_eq!(decoded, saved);
    let SavedComponent::Defender(payload) = decoded else { unreachable!() };
    let entries = defender_entries(&world, Some(&payload.pairs.unwrap().values), &[]);
    assert_eq!(entries, [(b, TargetRef::Org(0)), (a, TargetRef::Org(0))]);
    let legacy = defender_entries(&world, None, &[(0, Some(a)), (1, Some(b))]);
    assert_eq!(legacy, [(b, TargetRef::Org(0)), (a, TargetRef::Actor(a))]);
}

/// `Defender::Load` (`0x567020..0x567139`): restore per-ability recharge and target
/// (`+0x14`) plus the `+0x24` target and registration holder pairs.
fn restore_defenders(world: &mut World, st: &mut crate::combat::CombatState, things: &SavedThings, kept: &BTreeMap<usize, Kept>) {
    use crate::combat::x87;
    let data = world.data.clone();
    let now = world.time;
    for (&index, k) in kept {
        let Kept::Actor(a) = *k else { continue };
        let thing = &things.entries[index].thing;
        let Some(d) = thing.components.iter().find_map(|(_, c)| if let SavedComponent::Defender(d) = c { Some(d) } else { None }) else {
            continue;
        };
        let i = a as usize;
        let def = data.def(world.actors[i].def);
        let weapons: Vec<usize> = def.weapons.iter().enumerate().filter(|(_, w)| w.defender).map(|(k, _)| k).collect();
        let multiplier = crate::special_ops::mods(world, a).map_or(1.0, |m| (1.0 + m.recharge).max(st.rules().clamp_multiply));
        let mut targets: Vec<(usize, Option<u32>)> = weapons.iter().map(|&w| (w, None)).collect();
        if let Some(saved_abilities) = &d.abilities {
            for (slot_idx, saved) in saved_abilities.values.iter().enumerate() {
                let Some(e) = weapons.len().checked_sub(1).map(|last| slot_idx.min(last)) else { break };
                let weapon = weapons[e];
                let last_use = f32::from_bits(saved.word_10);
                let w = &def.weapons[weapon];
                let left = if last_use > -f32::MAX {
                    x87::store(x87::sub(x87::load(w.recharge_time / multiplier), x87::sub(x87::load(now), x87::load(last_use)))).max(0.0)
                } else {
                    0.0
                };
                if let Some(r) = world.actors[i].combat.recharge.get_mut(weapon) {
                    *r = left;
                }
                targets[e].1 = match world.ids.thing(saved.word_14) {
                    Some(crate::ids::Thing::Actor(t)) => Some(t),
                    _ => None,
                };
            }
        }
        let engaged = defender_entries(world, d.pairs.as_ref().map(|pairs| pairs.values.as_slice()), &targets);
        if let Some(c) = st.actors.get_mut(i) {
            c.defender.targets = targets;
            c.defender.engaged = engaged;
        }
    }
}

/// The walk a saved Mind's command asks for: a `move` or a `kill` at a point.
fn saved_walk(base: &aa_mind::saved_load::Base) -> Option<crate::world::Order> {
    let c = base.current_command.as_ref().or_else(|| base.commands.first())?;
    if c.flags & 4 == 0 {
        return None;
    }
    let name = c.definition.as_deref().map_or_else(String::new, utf16).to_ascii_lowercase();
    let to = glam::Vec2::new(f32::from_bits(c.position_bits[0]), f32::from_bits(c.position_bits[1]));
    match name.as_str() {
        "move" => Some(crate::world::Order::Move { to, attack_move: false }),
        "kill" => Some(crate::world::Order::Move { to, attack_move: true }),
        _ => None,
    }
}

fn data_has_element_mind(world: &World, a: u32) -> bool {
    let d = world.data.def(world.actors[a as usize].def);
    d.components & (1 << 8) != 0 && d.components & (1 << 7) == 0 && d.components & (1 << 23) == 0
}

/// What the saved components hold beyond the thing's own words, once the state they
/// are kept in exists: the morale and the health are saved as fractions of their maximum
/// (59E300, 561D10), which the organization's level and the kingdom's properties decide;
/// the Supply's stock as a fraction of its stockpile (58B0B0).
fn saved_component_values(world: &mut World, things: &SavedThings, kept: &BTreeMap<usize, Kept>) {
    let mut st = std::mem::take(&mut world.combat);
    st.prepare(world);
    // The organization's Load 57D130 reads its morale before the InitExisting 0x4D7230
    // applies the kingdom's properties to its members (0x4D1350), and +60 stands until
    // a change of modifiers refreshes it: on the traces the technologies' MORALE is in
    // it once, from the properties the organization itself holds, not its members',
    // unless a level with a MORALE add has refreshed them (the Experience's Load):
    // 45 + 1 at levels 0 and 1, whose add is 0, 45 + 10 * 1.5 at level 2.
    let techs: Vec<Vec<String>> = (0..world.kingdoms.len() as u32).map(|k| world.books.kingdom(k).map_or_else(Vec::new, |b| b.technologies.clone())).collect();
    let resources = world.data.resources.len();
    for k in 0..world.kingdoms.len() as u32 {
        world.books.kingdom_mut(k, resources).technologies.clear();
    }
    let clamp = world.data.rule_ci("ModifierAttributeClampAdd").unwrap_or(1.0);
    for (&index, k) in kept {
        let Kept::Org(o) = *k else { continue };
        let own: f32 = things.entries[index]
            .thing
            .properties
            .iter()
            .filter(|p| p.state.byte_10.unwrap_or(0) == 0)
            .filter_map(|p| world.data.property(&p.id()))
            .flat_map(|p| p.modifiers.iter())
            .filter(|m| m.kind.eq_ignore_ascii_case("ADD") && m.attribute.as_deref().is_some_and(|a| a.eq_ignore_ascii_case("MORALE")))
            .map(|m| m.amount)
            .sum();
        let refreshed = crate::morale::level(world, &st, o).is_some_and(|l| l.morale != 0.0);
        let sum = if refreshed { st.orgs[o as usize].morale_max } else { crate::morale::morale_maximum(world, &st, o) };
        st.orgs[o as usize].morale_max = crate::zones::clamp_add(sum, own, clamp);
        st.orgs[o as usize].saved_morale_living = Some(st.orgs[o as usize].living);
    }
    for (k, list) in techs.into_iter().enumerate() {
        world.books.kingdom_mut(k as u32, resources).technologies = list;
    }
    for (&index, k) in kept {
        let thing = &things.entries[index].thing;
        match *k {
            Kept::Org(o) => {
                let i = o as usize;
                if let Some(org) = &thing.organization {
                    world.orgs[i].morale = st.orgs[i].morale_max * f32::from_bits(org.morale_bits);
                    if let Some(w) = org.word_84 {
                        st.orgs[i].attack_efficiency = f32::from_bits(w);
                    }
                    if let Some(w) = org.word_88 {
                        st.orgs[i].attack_efficiency_desired = f32::from_bits(w);
                    }
                }
            }
            Kept::Actor(a) => {
                let i = a as usize;
                for (slot, component) in &thing.components {
                    match component {
                        SavedComponent::Body(body) if *slot == 0 => {
                            // The Load's fraction of the definition's maximum, then what
                            // 0x561D40 does when the maximum changes: old / max * new, in
                            // 53 bits.
                            let base = world.data.def(world.actors[i].def).health;
                            let max = st.actors[i].max_health;
                            let loaded = (f64::from(f32::from_bits(body.health_multiplier_bits)) * f64::from(base)) as f32;
                            world.actors[i].health = if max == base { loaded } else { (f64::from(loaded) / f64::from(base) * f64::from(max)) as f32 };
                        }
                        SavedComponent::Supply(supply) => {
                            let d = world.data.def(world.actors[i].def);
                            let relay = supply.word_1c.and_then(|gtid| match world.ids.thing(gtid) {
                                Some(crate::ids::Thing::Actor(r)) => Some(r),
                                _ => None,
                            });
                            let stock = if d.supply_relay {
                                supply.amount_multiplier_bits.map_or(0.0, |w| (f64::from(d.supply_stockpile_max) * f64::from(f32::from_bits(w))) as f32)
                            } else {
                                0.0
                            };
                            let b = world.books.actor_mut(a);
                            b.supply_stock = stock;
                            b.supply_relay = relay;
                        }
                        SavedComponent::City { words: Some(list), .. } => {
                            let blocks: Vec<u32> = list
                                .values
                                .iter()
                                .filter_map(|&raw| match world.ids.thing(raw) {
                                    Some(crate::ids::Thing::Actor(b)) => Some(b),
                                    _ => None,
                                })
                                .collect();
                            world.books.actor_mut(a).city_blocks = blocks;
                        }
                        SavedComponent::Structure(s) => {
                            if let Some(raw) = s.word_34.filter(|&g| g != 0)
                                && let Some(crate::ids::Thing::Actor(city)) = world.ids.thing(raw)
                            {
                                world.books.actor_mut(a).block_of = Some(city);
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    world.combat = st;
}

/// The draws of the world load's record pass (4FAE80 over DYNAMIC_THINGS), in the order
/// of the records, an organization's embedded members (57D130) inside its own Load.
/// Each record's are [`crate::creation::saved_record`], then its publish 4FB514 ->
/// 4F9510 -> 4CFEA0 walks the zones of its tile: a city loaded before it, whose zone 8
/// covers it, admits it (0x564300) and, on no queue yet (they load after the records),
/// registers on queue 1 with one draw.
fn record_pass_draws(world: &mut World, things: &SavedThings, kept: &BTreeMap<usize, Kept>) {
    use crate::books::CityCandidateRef as Ref;
    let data = world.data.clone();
    let cities: Vec<(usize, u32)> = kept
        .iter()
        .filter_map(|(&index, k)| match k {
            Kept::Actor(a) if data.def(world.actors[*a as usize].def).city => Some((index, *a)),
            _ => None,
        })
        .collect();
    let mut registered = std::collections::BTreeSet::new();
    let mut publish = |world: &mut World, at_index: usize, record: usize| {
        let who = match kept.get(&record) {
            Some(Kept::Actor(a)) => Ref::Actor(*a),
            Some(Kept::Org(o)) => Ref::Org(*o),
            None => return,
        };
        if !crate::supply::admitted_at_load(world, who) {
            return;
        }
        let position = things.entries[record].thing.record.thing.position_bits.map(f32::from_bits);
        let xy = glam::Vec2::new(position[0], position[1]);
        for &(index, city) in &cities {
            if index >= at_index || registered.contains(&city) || who == Ref::Actor(city) {
                continue;
            }
            if crate::fog::engine(world).is_some_and(|e| e.city_zone_covers(world, xy, city)) {
                registered.insert(city);
                world.random_u32_at(crate::trace::sites::CITY_ADMISSION);
            }
        }
    };
    for (index, entry) in things.entries.iter().enumerate() {
        if entry.organization.is_some() {
            continue;
        }
        for (m, member) in things.entries.iter().enumerate() {
            if member.organization.is_some_and(|(of, _)| of == index)
                && let Some(def) = data.find(&utf16(&member.thing.record.thing_id_utf16))
            {
                record_draws(world, def, &member.thing);
                publish(world, index, m);
            }
        }
        if let Some(def) = data.find(&utf16(&entry.thing.record.thing_id_utf16)) {
            record_draws(world, def, &entry.thing);
            publish(world, index, index);
        }
    }
}

/// One record's draws in the record pass before its publish. A thing saved in the middle
/// of an in-place unpack (+0x100 bit 26) has only the components 0x4D21A0 makes while it
/// unpacks (Construction, Body, Properties, Wall, Structure, Detection, Element, Economy,
/// MobileDeployment and City, the rule `crate::creation` keeps for a created thing), so
/// its InitExisting runs no Supply, aircraft or Mover: those come with the deferred end
/// of the unpacking (0x576319 -> 0x4D21A0(1)). On the native trace of a film of a saved
/// game, a mechanized HQ saved at st 0x4001000 runs its Supply's 0x58B0E0 only at that
/// end, 76 ticks into the film, and the load draws one fewer than every Supply would.
/// Everything else is [`crate::creation::saved_record`].
fn record_draws(world: &mut World, def: DefId, thing: &SavedThing) {
    let state = thing.record.actor.as_ref().map_or(0, |a| a.state_low);
    if state & STATE_UNPACKING == 0 {
        crate::creation::saved_record(world, def);
        return;
    }
    use crate::trace::sites;
    let data = world.data.clone();
    let d = data.def(def);
    let has = |bit: u32| d.components & (1 << bit) != 0;
    // Element (8) without Organization (7) or Aircraft (23): the Load's Mind jitter.
    if has(8) && !has(7) && !has(23) {
        world.random_u32_at(sites::MIND_JITTER);
    }
    // Economy (9), made while unpacking.
    if has(9) && d.supply_required {
        world.random_u32_at(sites::ECONOMY_INIT);
    }
    // Its DynamicDoodads draw as any record's do: not measured on an unpacking thing.
    for _ in 0..d.doodad_components {
        world.random_u32_at(sites::INIT_EXISTING_DOODAD);
    }
}

/// A thing's saved words on its actor: where it stands, its health and states.
fn apply_actor(world: &mut World, a: u32, thing: &SavedThing, _index: usize, _notes: &mut Vec<String>) {
    let position = thing.record.thing.position_bits.map(f32::from_bits);
    let def = world.actors[a as usize].def;
    let kingdom = world.actors[a as usize].kingdom;
    let max = crate::production::max_health(world, kingdom, def);
    // `0x4EFAD0..0x4EFB06`: bit 21 (naval) -> GetHeight(0x123) = max(ground, base - 0.5),
    // bit 12 (airborne/projectile) -> preserve saved Z verbatim, else GetHeight(0x122) = ground.
    let flags = world.data.def(def).thing_flags;
    let z = if flags & (1 << 21) != 0 {
        let ground = world.map.height_at(glam::Vec2::new(position[0], position[1]));
        if let Some(n) = &world.map.native_terrain {
            let water = (f64::from(n.base_height(position[0], position[1])) - 0.5) as f32;
            if water > ground { water } else { ground }
        } else {
            ground
        }
    } else if flags & (1 << 12) != 0 {
        position[2]
    } else {
        world.map.height_at(glam::Vec2::new(position[0], position[1]))
    };
    let actor = &mut world.actors[a as usize];
    actor.pos = glam::Vec3::new(position[0], position[1], z);
    let state = thing.record.actor.as_ref().map_or(0, |p| p.state_low);
    let state_high = thing.record.actor.as_ref().and_then(|p| p.state_high).unwrap_or(0);
    let mut last_heal_time = None;
    for (slot, component) in &thing.components {
        if *slot == 0
            && let SavedComponent::Body(body) = component
        {
            // 0x561D10: the saved multiplier of the maximum (level and all: see
            // `saved_component_values`).
            actor.health = max * f32::from_bits(body.health_multiplier_bits);
            last_heal_time = body.last_heal_time_bits.map(f32::from_bits);
        }
    }
    // The saved list also holds what the kingdom's properties gave the thing (0x4E3AD0
    // -> 0x4CEF10), which aa-play applies from the kingdom's own list.
    let of_kingdom: Vec<String> = kingdom.and_then(|k| world.books.kingdom(k)).map_or_else(Vec::new, |b| b.technologies.clone());
    // MobileDeployment +14 is the absolute completion time (0x5757C0).
    // A saved in-place unpack already owns the building and its GTID; a saved
    // pack folds the building back into its `packs_to` mobile truck definition.
    let deploy = if state & STATE_UNPACKING != 0 {
        thing.components.iter().find_map(|(_, c)| {
            let SavedComponent::MobileDeployment { word_14: Some(end), .. } = c else { return None };
            let done_at = f32::from_bits(*end);
            let started = done_at - world.data.def(def).unpacking_length;
            Some(crate::books::Deployment { kind: crate::books::DeployKind::Unpacking, into: def, started, done_at })
        })
    } else if state & STATE_PACKING != 0 {
        thing.components.iter().find_map(|(_, c)| {
            let SavedComponent::MobileDeployment { word_14: Some(end), .. } = c else { return None };
            let done_at = f32::from_bits(*end);
            let d = world.data.def(def);
            let started = done_at - d.packing_length;
            let into = d.packs_to.unwrap_or(def);
            Some(crate::books::Deployment { kind: crate::books::DeployKind::Packing, into, started, done_at })
        })
    } else {
        None
    };
    if let Some(d) = &deploy {
        actor.activity = match d.kind {
            crate::books::DeployKind::Unpacking => crate::world::Activity::Unpacking,
            crate::books::DeployKind::Packing => crate::world::Activity::Packing,
        };
        actor.activity_since = d.started;
    }
    let books = world.books.actor_mut(a);
    books.deploy = deploy;
    books.saved_siege = state & STATE_UNDER_SIEGE != 0;
    books.out_of_supply = state & STATE_OUT_OF_SUPPLY != 0;
    books.constructing = state & STATE_CONSTRUCTION != 0;
    books.active_construction = state_high & STATE_HIGH_ACTIVE_CONSTRUCTION != 0;
    books.last_heal_time = last_heal_time;
    books.disabled = books.deploy.is_none() && state_high & STATE_HIGH_DISABLED != 0;
    books.properties = thing
        .properties
        .iter()
        .filter(|p| p.state.byte_10.unwrap_or(0) == 0 && p.state.word_08 != Some(0xa))
        .map(|p| p.id())
        .filter(|id| !of_kingdom.iter().any(|t| t.eq_ignore_ascii_case(id)))
        .collect();
}

/// The Structure's queue (58A470) and its words: +20 the deadline, +2C the duration,
/// +24 when it paused, +28 why.
fn restore_queue(world: &mut World, a: u32, thing: &SavedThing, notes: &mut Vec<String>) {
    let structure = thing.components.iter().find_map(|(_, c)| if let SavedComponent::Structure(s) = c { Some(s) } else { None });
    let Some(structure) = structure else { return };
    let resources = world.data.resources.len();
    let words = |v: &[u32]| -> Vec<f32> {
        let mut out: Vec<f32> = v.iter().map(|b| f32::from_bits(*b)).collect();
        out.resize(resources, 0.0);
        out
    };
    let data = world.data.clone();
    let own_def = world.actors[a as usize].def;
    let mut items = Vec::new();
    for item in &thing.queue {
        let def = match &item.actor {
            Some(id) => match data.find(id) {
                Some(d) => d,
                None => {
                    notes.push(format!("queue item of unknown definition {id}"));
                    continue;
                }
            },
            None => own_def,
        };
        // Its saved id (from Structure version 13 on); the world's next id is GWORLD
        // +198 (`restore`), not derived from the items. An older item has no saved id:
        // not measured.
        let id = item.id.unwrap_or(world.books.next_item);
        items.push(crate::books::QueueItem {
            id,
            def,
            paid: words(&item.paid),
            requested_upkeep: words(&item.requested),
            current_upkeep: words(&item.current),
            attaches: false,
            research: item.research.clone(),
            organization_slot: 0,
            elements: None,
            location: item.location.map(|l| l.map(f32::from_bits)),
        });
    }
    let books = world.books.actor_mut(a);
    if !items.is_empty() {
        books.queue.items = items;
        books.queue.scheduled = true;
    }
    books.queue.deadline = structure.word_20.map_or(0.0, f32::from_bits);
    books.queue.duration = structure.word_2c.map_or(0.0, f32::from_bits);
    // 0x7F7FFFFF and -1 stand for not paused in the words these come from.
    let paused = structure.word_24.map(f32::from_bits).filter(|t| *t >= 0.0);
    books.queue.paused_at = paused;
    books.queue.pause_reason = match structure.word_28.map(|w| w as i32) {
        Some(0) if paused.is_some() => Some(crate::books::PauseReason::LimitedResource),
        Some(1) if paused.is_some() => Some(crate::books::PauseReason::Supply),
        Some(2) if paused.is_some() => Some(crate::books::PauseReason::Disabled),
        _ => None,
    };
}

/// A saved list's owner on this world: the Updatable of the component it names.
fn owner_of_entry(world: &World, owner: SavedOwner, kept: &BTreeMap<usize, Kept>, slot_kingdom: &[Option<KingdomId>]) -> Option<Owner> {
    match owner {
        SavedOwner::Placed { index, slot } => match kept.get(&index) {
            Some(Kept::Actor(a)) => Some(match slot {
                3 => Owner::Mover(*a),
                4 => Owner::Mind(*a),
                13 => Owner::Structure(*a),
                _ => Owner::Component(*a, slot),
            }),
            Some(Kept::Org(o)) => Some(match slot {
                4 => Owner::OrgMind(*o),
                _ => Owner::OrgComponent(*o, slot),
            }),
            None => world.ids.placed(index).is_some().then_some(Owner::Placed(index as u32, slot)),
        },
        SavedOwner::Doodad { index, slot } => world.ids.placed(index).is_some().then_some(Owner::Doodad(index as u32, slot)),
        SavedOwner::Kingdom { slot } => slot_kingdom.get(slot).copied().flatten().map(Owner::Kingdom),
        SavedOwner::KingdomComponent { slot, component } => slot_kingdom.get(slot).copied().flatten().map(|k| Owner::KingdomComponent(k, component)),
        SavedOwner::Unknown(id) => u32::try_from(id).ok().map(Owner::Saved),
    }
}

/// `saved[i]` onto queue `ids[i]`, no draws (0x50B8B0, 0x50BFF0).
fn restore_lists(
    world: &mut World,
    saved: &[SavedPeriodic],
    ids: &[u8],
    kind: aa_world::queues::Kind,
    kept: &BTreeMap<usize, Kept>,
    slot_kingdom: &[Option<KingdomId>],
    _things: &SavedThings,
) {
    for (q, &id) in saved.iter().zip(ids) {
        let buckets: Vec<Vec<(u64, u32)>> = q
            .buckets
            .iter()
            .map(|b| b.iter().filter_map(|&(o, data)| owner_of_entry(world, o, kept, slot_kingdom).map(|o| (o.key(), data))).collect())
            .collect();
        let on_queue_zero: Vec<KingdomId> = buckets
            .iter()
            .flatten()
            .filter_map(|&(key, _)| if let Some(Owner::Kingdom(k)) = Owner::from_key(key) { Some(k) } else { None })
            .collect();
        let queue = aa_world::queues::restoration::SavedQueue { id, kind, current: q.current, buckets };
        crate::scheduler::restore_saved_list(world, queue, on_queue_zero);
    }
}

/// Decoded prefix of `DenizenComponent` (slot 10, `0x56C320`), tolerating trailing
/// command references without failing.
struct SavedDenizenData {
    sally: bool,
    escort: bool,
    occupants: Vec<[u32; 2]>,
    last_release: f32,
    runway_gtids: Vec<u32>,
}

/// Locate slot 10 inside `thing.record.opaque_tail` by measuring the preceding
/// components in native load order (`15, 0..10`), then decode the Denizen prefix.
fn decode_saved_denizen(thing: &SavedThing, world_version: u32) -> Option<SavedDenizenData> {
    let tail = thing.tail.as_ref()?;
    if tail.saved_components_mask & (1 << 10) == 0 {
        return None;
    }
    let raw = &thing.record.opaque_tail;
    let mut offset = 8usize; // default_components_mask + saved_components_mask
    let mut comps = thing.components.iter().peekable();
    for slot in crate::saved_write::component_order() {
        if tail.saved_components_mask & (1 << slot) == 0 {
            continue;
        }
        if slot == 10 {
            break;
        }
        if matches!(slot, 4 | 7 | 23 | 24) {
            return None;
        }
        let (s, c) = comps.next()?;
        if *s != slot {
            return None;
        }
        let mut measure = crate::saved_write::Out::default();
        match c {
            SavedComponent::Properties(p) => measure.properties(p, &thing.properties).ok()?,
            SavedComponent::Element { .. } => measure.element(c, &thing.element_history, world_version).ok()?,
            SavedComponent::Structure(st) => measure.structure_over(st, &thing.queue, raw.get(offset..)).ok()?,
            _ => measure.component(c)?,
        }
        offset = offset.checked_add(measure.0.len())?;
    }
    let bytes = raw.get(offset..)?;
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
    let up_ver = word(&mut at)?;
    if up_ver > 1 {
        return None;
    }
    if up_ver >= 1 {
        let _ = word(&mut at)?;
    }
    let version = word(&mut at)?;
    if version > 4 {
        return None;
    }
    let sally = if version >= 1 { byte(&mut at)? != 0 } else { false };
    let escort = if version >= 2 { byte(&mut at)? != 0 } else { false };
    let mut occupants = Vec::new();
    if version >= 3 {
        let count = (word(&mut at)? as i32).max(0) as usize;
        for _ in 0..count.min(256) {
            occupants.push([word(&mut at)?, word(&mut at)?]);
        }
    }
    let last_release = if version >= 4 { f32::from_bits(word(&mut at)?) } else { 0.0 };
    let mut runway_gtids = Vec::new();
    if version >= 3 {
        let count = (word(&mut at)? as i32).max(0) as usize;
        for _ in 0..count.min(256) {
            runway_gtids.push(word(&mut at)?);
        }
    }
    Some(SavedDenizenData { sally, escort, occupants, last_release, runway_gtids })
}

/// Restore airfield/carrier `DenizenComponent` (slot 10) inventories and deployed
/// `DENIZEN_GROUPS` aircraft sorties (`0x56A2A0`) into `world.books`.
fn restore_denizens(
    world: &mut World,
    archive: &MapArchive,
    things: &SavedThings,
    kept: &BTreeMap<usize, Kept>,
) -> (usize, usize) {
    let mut bases = 0usize;
    let data = world.data.clone();
    for (&index, &k) in kept {
        let Kept::Actor(a) = k else { continue };
        let def = world.actors[a as usize].def;
        let Some(dd) = data.def(def).denizen.as_ref() else { continue };
        let thing = &things.entries[index].thing;
        let Some(saved) = decode_saved_denizen(thing, crate::saved_write::GWORLD_VERSION) else {
            continue;
        };
        let mut slots: Vec<crate::books::DenizenSlot> = dd
            .slots
            .iter()
            .map(|&sdef| crate::books::DenizenSlot {
                def: sdef,
                occupant: None,
                health: data.def(sdef).health,
                worker: false,
                defensive: false,
            })
            .collect();
        for (slot, &[occ_gtid, mult_bits]) in slots.iter_mut().zip(saved.occupants.iter()) {
            slot.occupant = (occ_gtid != 0).then(|| match world.ids.thing(occ_gtid) {
                Some(crate::ids::Thing::Actor(occ)) => Some(occ),
                _ => None,
            }).flatten();
            let mult = f32::from_bits(mult_bits);
            if mult.is_finite() && mult >= 0.0 {
                slot.health = (f64::from(data.def(slot.def).health) * f64::from(mult)) as f32;
            }
        }
        let runway: Vec<u32> = saved
            .runway_gtids
            .iter()
            .rev()
            .filter_map(|&gtid| match world.ids.thing(gtid) {
                Some(crate::ids::Thing::Actor(occ)) => Some(occ),
                _ => None,
            })
            .collect();
        let behaviors = dd.organization_behaviors.iter().fold(0u32, |b, &x| b | x)
            | dd.groups.iter().fold(0u32, |b, g| b | g.behavior);
        world.books.actor_mut(a).denizen = Some(crate::books::DenizenBooks {
            guard_intruders: Vec::new(),
            slots,
            sally: saved.sally,
            escort: saved.escort,
            runway,
            last_release: saved.last_release,
            behaviors,
            ready: 0,
            value: 0.0,
            value_max: 0.0,
            missions: Vec::new(),
        });
        bases += 1;
    }

    let mut groups_restored = 0usize;
    if let Ok(chunk) = archive.decode_chunk("DENIZEN_GROUPS", 1 << 30)
        && let Some(dg) = crate::saved_write::DenizenGroupsChunk::decode(&chunk.bytes)
    {
        for g in dg.groups {
            let base = match world.ids.thing(g.base_gtid) {
                Some(crate::ids::Thing::Actor(b)) => Some(b),
                _ => None,
            };
            let members: Vec<u32> = g
                .members
                .iter()
                .filter_map(|&gtid| match world.ids.thing(gtid) {
                    Some(crate::ids::Thing::Actor(a)) => Some(a),
                    _ => None,
                })
                .collect();
            let Some(base_actor) = base else {
                continue;
            };
            let group_idx = data
                .def(world.actors[base_actor as usize].def)
                .denizen
                .as_ref()
                .and_then(|dd| dd.groups.iter().position(|grp| grp.behavior & g.mode != 0))
                .unwrap_or(0);
            let order = if g.mode == crate::denizen::AIR_ESCORT && g.linked_group != 0 {
                crate::books::AirOrder::Escort(g.linked_group)
            } else if g.mode == crate::denizen::AIR_RECON {
                crate::books::AirOrder::Recon(glam::Vec2::ZERO)
            } else {
                crate::books::AirOrder::AttackPoint(glam::Vec2::ZERO)
            };
            let escort = (g.linked_group != 0 && g.mode != crate::denizen::AIR_ESCORT).then_some(g.linked_group);
            let refs = 1u32 + members.len() as u32;
            for &m in &members {
                if let Some(air) = world.books.actor_mut(m).aircraft.as_mut() {
                    air.denizen = true;
                }
            }
            world.books.groups.insert(
                g.id,
                crate::books::Mission {
                    id: g.id,
                    base: base_actor,
                    refs,
                    members,
                    group: group_idx,
                    offset: g.offset_bits.map(f32::from_bits),
                    mode: g.mode,
                    order,
                    escort,
                },
            );
            world.books.next_group = world.books.next_group.max(g.id.saturating_add(1));
            if let Some(db) = world.books.actor_mut(base_actor).denizen.as_mut()
                && !db.missions.contains(&g.id)
            {
                db.missions.push(g.id);
            }
            groups_restored += 1;
        }
    }
    (bases, groups_restored)
}

/// Restore saved kingdom statistics (`GKingdom +0x32C/+0x334/+0x338/+0x340`) from
/// `KingdomPayload::ai` and count saved recruitment items from `KingdomPayload::recruitment`.
fn restore_kingdom_statistics(
    world: &mut World,
    order: &[&KingdomRecord],
    map: &GameMap,
    slot_kingdom: &[Option<KingdomId>],
) -> (usize, usize) {
    let data = world.data.clone();
    let resources = data.resources.len();
    let mut restored = 0usize;
    let mut recruit_items = 0usize;
    for (k, record) in order.iter().enumerate() {
        let k = k as KingdomId;
        if let Some(rec) = record.payload.recruitment.as_ref() {
            recruit_items += rec.items.len();
        }
        let Some(ai) = record.payload.ai.as_ref() else { continue };
        let kb = world.books.kingdom_mut(k, resources);
        let stats = &mut kb.statistics;
        stats.timer = ai.word_334;
        if let Some(active) = stats.objects.active.as_mut() {
            for (dst, &bits) in active.production.iter_mut().zip(ai.strategic.words.iter().take(10)) {
                *dst = aa_economy::F32Bits(bits);
            }
            if ai.strategic.words.len() >= 10 {
                for (dst, &bits) in active.scores.iter_mut().zip(ai.strategic.words[10..].iter()) {
                    *dst = aa_economy::F32Bits(bits);
                }
            }
        }
        stats.snapshots.clear();
        for entry in &ai.entries.values {
            let production: Vec<f32> = entry.state.words.iter().take(10).map(|&w| f32::from_bits(w)).collect();
            let scores: Vec<f32> = if entry.state.words.len() >= 10 {
                entry.state.words[10..].iter().map(|&w| f32::from_bits(w)).collect()
            } else {
                Vec::new()
            };
            let rates: Vec<f32> = entry.words_10c.iter().take(10).map(|&w| f32::from_bits(w)).collect();
            let word_134 = entry.words_10c.get(10).map_or(0.0, |&w| f32::from_bits(w));
            let derived: Vec<f32> = entry.words_10c.get(11..).map_or_else(Vec::new, |s| s.iter().map(|&w| f32::from_bits(w)).collect());
            stats.snapshots.push(crate::statistics::Snapshot {
                production,
                scores,
                rates,
                word_134,
                derived,
            });
        }
        if let Some(tactical) = ai.tactical.as_ref()
            && let Some(relations) = stats.objects.relations.as_mut()
        {
            for (slot, group) in tactical.definition_groups.iter().enumerate() {
                if let Some(rel) = relations.entries.get_mut(slot) {
                    rel.values.clear();
                    rel.maximum = aa_economy::F32Bits::ZERO;
                    rel.leader = None;
                    for rw in &group.values {
                        let def_id = utf16(&rw.reference_utf16);
                        if let Some(def) = data.find(&def_id) {
                            let key = def + 1;
                            let val = aa_economy::F32Bits(rw.word);
                            rel.values.insert(key, val);
                            if f32::from_bits(rw.word) > f32::from_bits(rel.maximum.0) {
                                rel.maximum = val;
                                rel.leader = Some(key);
                            }
                        }
                    }
                }
            }
            for (slot, group) in tactical.handle_groups.iter().enumerate() {
                if let Some(rel) = relations.entries.get_mut(5 + slot) {
                    rel.values.clear();
                    rel.maximum = aa_economy::F32Bits::ZERO;
                    rel.leader = None;
                    for &[gtid, val_bits] in &group.values {
                        if let Some(map_slot) = map.slots.iter().position(|s| s.serialized_id == Some(gtid))
                            && let Some(other_k) = slot_kingdom.get(map_slot).copied().flatten()
                        {
                            let key = other_k + 1;
                            let val = aa_economy::F32Bits(val_bits);
                            rel.values.insert(key, val);
                            if f32::from_bits(val_bits) > f32::from_bits(rel.maximum.0) {
                                rel.maximum = val;
                                rel.leader = Some(key);
                            }
                        }
                    }
                }
            }
        }
        restored += 1;
    }
    (restored, recruit_items)
}

/// Decoded native component-1 (`ProjectileComponent` version 4) payload verified
/// against real `.RSG` grenade/projectile records:
/// `Updatable(v1, id)`, `version(4)`, `shooter_gtid`, `target_gtid`, `target_pos[3]`,
/// `origin_pos[3]`, `ability_id(utf16)`, `speed`, `remaining`, `duration`, `launched_at`,
/// `event_kind`.
struct SavedProjectileData {
    shooter_gtid: u32,
    target_gtid: u32,
    target_pos: [f32; 3],
    origin_pos: [f32; 3],
    ability_id: String,
    remaining: f32,
    launched_at: f32,
    event_kind: u32,
}

fn decode_component_1_projectile(thing: &SavedThing) -> Option<SavedProjectileData> {
    let bytes = &thing.record.opaque_tail;
    if bytes.len() < 8 {
        return None;
    }
    let word = |at: &mut usize| -> Option<u32> {
        let end = at.checked_add(4)?;
        let w = u32::from_le_bytes(bytes.get(*at..end)?.try_into().ok()?);
        *at = end;
        Some(w)
    };
    let mut at = 0usize;
    let _default_mask = word(&mut at)?;
    let saved_mask = word(&mut at)?;
    if saved_mask & (1 << 1) == 0 {
        return None;
    }
    // Component load order puts slot 15 (Construction) and slot 0 (Body) before slot 1;
    // real projectiles only set slots 1 and 22 (`0x0040_0002`), so skip only if neither 15 nor 0 is set.
    if saved_mask & ((1 << 15) | (1 << 0)) != 0 {
        return None;
    }
    let up_ver = word(&mut at)?;
    if up_ver > 1 {
        return None;
    }
    if up_ver >= 1 {
        let _up_id = word(&mut at)?;
    }
    let version = word(&mut at)?;
    if version != 4 {
        return None;
    }
    let shooter_gtid = word(&mut at)?;
    let target_gtid = word(&mut at)?;
    let target_pos = [
        f32::from_bits(word(&mut at)?),
        f32::from_bits(word(&mut at)?),
        f32::from_bits(word(&mut at)?),
    ];
    let origin_pos = [
        f32::from_bits(word(&mut at)?),
        f32::from_bits(word(&mut at)?),
        f32::from_bits(word(&mut at)?),
    ];
    let n = u16::from_le_bytes(bytes.get(at..at.checked_add(2)?)?.try_into().ok()?) as usize;
    at += 2;
    let raw_str = bytes.get(at..at.checked_add(n.checked_mul(2)?)?)?;
    at += n * 2;
    let units: Vec<u16> = raw_str.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
    let ability_id = utf16(&units);
    let _speed = f32::from_bits(word(&mut at)?);
    let remaining = f32::from_bits(word(&mut at)?);
    let _duration = f32::from_bits(word(&mut at)?);
    let launched_at = f32::from_bits(word(&mut at)?);
    let event_kind = word(&mut at)?;
    if !remaining.is_finite() || !launched_at.is_finite() {
        return None;
    }
    Some(SavedProjectileData {
        shooter_gtid,
        target_gtid,
        target_pos,
        origin_pos,
        ability_id,
        remaining,
        launched_at,
        event_kind,
    })
}

/// Restore in-flight component-1 projectiles into `world.combat.projectiles`.
fn restore_projectiles(world: &mut World, things: &SavedThings) -> usize {
    let mut restored = 0usize;
    for (index, entry) in things.entries.iter().enumerate() {
        if entry.organization.is_some() {
            continue;
        }
        let thing = &entry.thing;
        let Some(proj) = decode_component_1_projectile(thing) else {
            continue;
        };
        let Some(crate::ids::Thing::Actor(shooter)) = world.ids.thing(proj.shooter_gtid) else {
            continue;
        };
        let target = match world.ids.thing(proj.target_gtid) {
            Some(crate::ids::Thing::Actor(t)) => Some(t),
            _ => None,
        };
        let shooter_def = world.actors[shooter as usize].def;
        let weapon = world
            .data
            .def(shooter_def)
            .weapons
            .iter()
            .position(|w| w.name.eq_ignore_ascii_case(&proj.ability_id))
            .unwrap_or(0);
        let launched_tick = (proj.launched_at.max(0.0) * 16.0).round() as u32;
        let gtid = world.ids.placed(index);
        world.combat.projectiles.push(crate::combat::Projectile {
            event_kind: proj.event_kind,
            shooter,
            weapon,
            target,
            origin: glam::Vec2::new(proj.origin_pos[0], proj.origin_pos[1]),
            launched_tick,
            point: glam::Vec2::new(proj.target_pos[0], proj.target_pos[1]),
            remaining: proj.remaining.max(0.0),
            thing: gtid,
        });
        restored += 1;
    }
    restored
}
