//! Owned native tile-membership lists and static/dynamic blocker state.
//! Transform changes retain original insertion/removal order. Actor component
//! callbacks and descriptor policy are separate from this authoritative geometry.
use crate::{
    Error, Result,
    collision::{self, Actor, Grid, Shape},
    geometry::{Placement, TileRect, marks_blocker, tile_rectangle},
};
use aa_numeric::{Fast, Precision};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[path = "index_storage.rs"]
mod storage;
use storage::{Members, QueryLinks};

pub type ActorKey = u32;
pub type NodeKey = u32;

/// Required component/presentation services for ordinary Actor transform
/// commits. The index owns geometry; callbacks must read that authoritative
/// state. The position callback is virtual+C8 (4D0EE0), including its object,
/// component, attachment and property effects; an empty callback is not a full
/// actor implementation. Errors preserve all earlier effects. Callers must not
/// retry a failed operation blindly or remove/reuse `key` during a callback.
pub trait TransformCallbacks {
    fn position_changed(&mut self, index: &mut SpatialIndex, key: ActorKey) -> Result<()>;
    fn world_phase(&self) -> u32;
    fn presentation_available(&self) -> bool;
    fn presentation_position_changed(
        &mut self,
        index: &mut SpatialIndex,
        key: ActorKey,
    ) -> Result<()>;
    fn presentation_facing_changed(
        &mut self,
        index: &mut SpatialIndex,
        key: ActorKey,
    ) -> Result<()>;
}

/// Normalization in 4EE9F0 /4453A0 after 4EEBE0 stores a two-dimensional
/// input and clears facing Z. Zero 2D input reaches native NaN and is rejected
/// by the finite arithmetic API; the 3D flag branch explicitly returns zero.
pub fn normalized_facing(
    input: [u32; 2],
    three_dimensional: bool,
    p: Precision,
) -> Result<[u32; 3]> {
    let x = Fast::from_f32_bits(input[0])?;
    let y = Fast::from_f32_bits(input[1])?;
    let squared = x.mul(&x, p)?.add(&y.mul(&y, p)?, p)?;
    let one = Fast::from_i32(1);
    let epsilon = Fast::from_f32_bits(0x38d1_b717)?;
    let scale = if three_dimensional {
        let length = squared.add(&Fast::from_i32(0), p)?.sqrt(p)?;
        if length.compare(&epsilon).is_gt() {
            one.div(&length, p)?
        } else {
            return Ok([0; 3]);
        }
    } else {
        let delta = squared.sub(&one, p)?;
        let delta = if delta.is_negative_nonzero() {
            delta.negated()
        } else {
            delta
        };
        if !delta.compare(&epsilon).is_gt() {
            return Ok([input[0], input[1], 0]);
        }
        one.div(&squared.sqrt(p)?, p)?
    };
    Ok([
        scale.mul(&x, p)?.store_f32()?,
        scale.mul(&y, p)?.store_f32()?,
        0,
    ])
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    /// Opaque runtime identity, distinct in meaning from the saved GTID.
    pub key: ActorKey,
    pub reference: u32,
    pub actor: Actor,
    pub height_bits: u32,
    pub facing_z_bits: u32,
    /// Object+44/+48. Original create/load shell initializes both to zero;
    /// position publication computes unclamped native truncate/shift cells.
    pub cached_tile: [i32; 2],
    pub blocking: Shape,
    pub soft: Shape,
    /// Already selected by ordinary virtual+14: explicit target when the
    /// definition+80 override byte is set, otherwise the soft shape.
    pub target: Shape,
    /// Actual virtual+B4 category result (ordinary Actor is true).
    pub actor_category: bool,
    /// Actual instantiated Wall component, actor+90/slot12.
    pub wall_present: bool,
}

// All cells of one membership update have the same identity and wall
// eligibility. The cell loop only mutates lists, flags and the event log.
// Avoid one or two tree searches per tile for ordinary non-wall movers.
#[derive(Clone, Copy)]
struct CellMember {
    key: ActorKey,
    reference: u32,
    can_be_wall: bool,
    definition: u32,
    radius_bits: u32,
    initial_flags: u32,
}

impl CellMember {
    fn new(key: ActorKey, m: &Member) -> Self {
        Self {
            key,
            reference: m.reference,
            can_be_wall: m.actor_category && m.wall_present,
            definition: m.actor.definition,
            radius_bits: m.blocking.radius_bits,
            initial_flags: m.actor.flags,
        }
    }
}

#[cfg(test)]
#[path = "index_loading_flag_tests.rs"]
mod loading_flag_tests;
#[cfg(test)]
#[path = "index_unused_fields_tests.rs"]
mod unused_fields_tests;
#[cfg(test)]
#[path = "index_lookup_tests.rs"]
mod lookup_tests;

#[cfg(test)]
mod native_tests {
    use super::*;
    use serde_json::{Value, json};

    fn snapshot(index: &mut SpatialIndex) -> Value {
        let mut tiles = Vec::new();
        for y in 0..index.grid.dimensions[1] {
            for x in 0..index.grid.dimensions[0] {
                let tile = index.tile([x, y]).unwrap();
                let actors = index.actors_at([x, y]).unwrap();
                let mut node = tile.first_node;
                let mut last = None;
                while let Some(key) = node {
                    last = node;
                    node = index.node(key).unwrap().next;
                }
                assert_eq!(last, tile.last_node);
                tiles.push(json!({"actors":actors,"flags20":tile.flags20,
                    "primary_reference":tile.primary_reference}));
            }
        }
        let flags: BTreeMap<String, u32> = index
            .members()
            .map(|m| (m.key.to_string(), m.actor.flags))
            .collect();
        json!({"tiles":tiles,"member_flags":flags,"trace":index.take_events()})
    }

    #[test]
    fn original_ordered_membership_sequences() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../research/phase7-spatial/native-index.json"
        ))
        .unwrap();
        let cases = fixture["cases"].as_array().unwrap();
        assert_eq!(cases.len(), 48);
        let mut count = 0;
        for (case_id, case) in cases.iter().enumerate() {
            let mut index = SpatialIndex::new(
                serde_json::from_value(case["grid"].clone()).unwrap(),
                serde_json::from_value(case["flags"].clone()).unwrap(),
                serde_json::from_value(case["precision"].clone()).unwrap(),
            )
            .unwrap();
            index.set_event_capture(true);
            for member in case["members"].as_array().unwrap() {
                index
                    .register(serde_json::from_value(member.clone()).unwrap())
                    .unwrap();
            }
            for (step_id, step) in case["steps"].as_array().unwrap().iter().enumerate() {
                let input = &step["input"];
                let key = input["actor"].as_u64().unwrap() as u32;
                match input["op"].as_str().unwrap() {
                    "insert" => index.insert(key).unwrap(),
                    "remove" => index.remove(key).unwrap(),
                    "retire_reference" => {
                        index.retire_reference(index.member(key).unwrap().reference)
                    }
                    "update" => {
                        let member = index.member(key).unwrap();
                        let old_b = member.placement(false);
                        let old_a = member.placement(true);
                        let position: [u32; 2] =
                            serde_json::from_value(input["position"].clone()).unwrap();
                        let facing = input
                            .get("facing")
                            .map(|v| serde_json::from_value(v.clone()).unwrap())
                            .unwrap_or(member.actor.facing);
                        let mut new_b = old_b.clone();
                        new_b.position = position;
                        new_b.facing = facing;
                        let mut new_a = old_a.clone();
                        new_a.position = position;
                        new_a.facing = facing;
                        index
                            .update_tiles(key, &old_b, &new_b, &old_a, &new_a)
                            .unwrap();
                        // Matches the oracle's explicitly prepared caller state.
                        // This fixture does not claim full position/facing callbacks.
                        let member = index.members.get_mut(&key).unwrap();
                        member.actor.position = position;
                        member.actor.facing = facing;
                    }
                    _ => panic!("unknown native fixture operation"),
                }
                assert_eq!(
                    snapshot(&mut index),
                    step["native"],
                    "case {case_id}, step {step_id}"
                );
                count += 1;
            }
        }
        assert_eq!(count, 432);
    }

    struct Callbacks {
        phase: u32,
        available: bool,
        change_phase: Option<u32>,
        trace: Vec<Value>,
    }
    impl Callbacks {
        fn record(&mut self, action: &str, index: &SpatialIndex, key: ActorKey) -> Result<()> {
            let m = index.member(key)?;
            self.trace.push(json!({"action":action,"actor":key,
                "position":[m.actor.position[0],m.actor.position[1],m.height_bits],
                "facing":[m.actor.facing[0],m.actor.facing[1],m.facing_z_bits]}));
            Ok(())
        }
    }
    impl TransformCallbacks for Callbacks {
        fn position_changed(&mut self, index: &mut SpatialIndex, key: ActorKey) -> Result<()> {
            self.record("position_changed", index, key)?;
            if let Some(phase) = self.change_phase {
                self.phase = phase;
            }
            Ok(())
        }
        fn world_phase(&self) -> u32 {
            self.phase
        }
        fn presentation_available(&self) -> bool {
            self.available
        }
        fn presentation_position_changed(
            &mut self,
            index: &mut SpatialIndex,
            key: ActorKey,
        ) -> Result<()> {
            self.record("presentation_position", index, key)
        }
        fn presentation_facing_changed(
            &mut self,
            index: &mut SpatialIndex,
            key: ActorKey,
        ) -> Result<()> {
            self.record("presentation_facing", index, key)
        }
    }
    #[test]
    fn original_transform_commits_and_required_callback_gates() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../research/phase7-spatial/native-transforms.json"
        ))
        .unwrap();
        let cases = fixture["cases"].as_array().unwrap();
        assert_eq!(cases.len(), 96);
        let mut count = 0;
        for (case_id, case) in cases.iter().enumerate() {
            let mut index = SpatialIndex::new(
                serde_json::from_value(case["grid"].clone()).unwrap(),
                serde_json::from_value(case["flags"].clone()).unwrap(),
                serde_json::from_value(case["precision"].clone()).unwrap(),
            )
            .unwrap();
            index.set_event_capture(true);
            let mut keys = Vec::new();
            for member in case["members"].as_array().unwrap() {
                let member: Member = serde_json::from_value(member.clone()).unwrap();
                keys.push(member.key);
                index.register(member).unwrap();
            }
            if case["publish"].as_bool().unwrap() {
                for key in keys {
                    index.insert(key).unwrap();
                }
            }
            index.take_events();
            let mut callbacks = Callbacks {
                phase: case["phase"].as_u64().unwrap() as u32,
                available: case["available"].as_bool().unwrap(),
                change_phase: serde_json::from_value(case["change_phase"].clone()).unwrap(),
                trace: Vec::new(),
            };
            for (step_id, step) in case["steps"].as_array().unwrap().iter().enumerate() {
                let input = &step["input"];
                let key = input["actor"].as_u64().unwrap() as u32;
                match input["op"].as_str().unwrap() {
                    "position" => index
                        .commit_position(
                            key,
                            serde_json::from_value(input["value"].clone()).unwrap(),
                            &mut callbacks,
                        )
                        .unwrap(),
                    "facing" => index
                        .set_facing(
                            key,
                            serde_json::from_value(input["value"].clone()).unwrap(),
                            &mut callbacks,
                        )
                        .unwrap(),
                    _ => panic!("unknown transform fixture operation"),
                }
                let mut actual = snapshot(&mut index);
                let poses: BTreeMap<String, Value> = index
                    .members()
                    .map(|m| {
                        (
                            m.key.to_string(),
                            json!({
                    "position":[m.actor.position[0],m.actor.position[1],m.height_bits],
                    "facing":[m.actor.facing[0],m.actor.facing[1],m.facing_z_bits]}),
                        )
                    })
                    .collect();
                actual["poses"] = json!(poses);
                actual["callbacks"] = json!(std::mem::take(&mut callbacks.trace));
                actual["world_phase"] = json!(callbacks.phase);
                assert_eq!(actual, step["native"], "case {case_id}, step {step_id}");
                count += 1;
            }
        }
        assert_eq!(count, 288);
    }

    #[test]
    fn transform_errors_preserve_completed_effects_and_do_not_present() {
        struct Failing;
        impl TransformCallbacks for Failing {
            fn position_changed(&mut self, _: &mut SpatialIndex, _: ActorKey) -> Result<()> {
                Err(Error::World("required component service failed".into()))
            }
            fn world_phase(&self) -> u32 {
                panic!("failure stops before presentation gating")
            }
            fn presentation_available(&self) -> bool {
                panic!("failure stops before presentation gating")
            }
            fn presentation_position_changed(
                &mut self,
                _: &mut SpatialIndex,
                _: ActorKey,
            ) -> Result<()> {
                panic!("must not present failed commit")
            }
            fn presentation_facing_changed(
                &mut self,
                _: &mut SpatialIndex,
                _: ActorKey,
            ) -> Result<()> {
                panic!("must not present failed normalization")
            }
        }
        let f: Value = serde_json::from_str(include_str!(
            "../../../research/phase7-spatial/native-index.json"
        ))
        .unwrap();
        let row = &f["cases"][0];
        let mut index = SpatialIndex::new(
            serde_json::from_value(row["grid"].clone()).unwrap(),
            serde_json::from_value(row["flags"].clone()).unwrap(),
            Precision::Double53,
        )
        .unwrap();
        index.set_event_capture(true);
        index
            .register(serde_json::from_value(row["members"][0].clone()).unwrap())
            .unwrap();
        index.insert(1).unwrap();
        index.take_events();
        let position = [11_f32.to_bits(), 9_f32.to_bits(), 3_f32.to_bits()];
        assert!(index.commit_position(1, position, &mut Failing).is_err());
        let m = index.member(1).unwrap();
        assert_eq!(m.actor.position, [position[0], position[1]]);
        assert_eq!(m.height_bits, position[2]);
        assert!(
            !index.take_events().is_empty(),
            "membership already changed before required callback failed"
        );
        assert!(index.set_facing(1, [0, 0], &mut Failing).is_err());
        assert_eq!(
            index.member(1).unwrap().actor.facing,
            [0, 0],
            "native initial facing stores precede invalid 2D normalization"
        );
        assert!(
            index.take_events().is_empty(),
            "normalization failure precedes tile updates"
        );
    }
}
impl Member {
    pub fn placement(&self, blocking: bool) -> Placement {
        Placement {
            shape: if blocking {
                self.blocking.clone()
            } else {
                self.soft.clone()
            },
            facing: self.actor.facing,
            position: self.actor.position,
        }
    }
    pub fn target_placement(&self) -> Placement {
        Placement {
            shape: self.target.clone(),
            facing: self.actor.facing,
            position: self.actor.position,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Tile {
    pub flags20: u32,
    pub primary_reference: u32,
    pub first_node: Option<NodeKey>,
    pub last_node: Option<NodeKey>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Node {
    pub actor: ActorKey,
    pub next: Option<NodeKey>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Event {
    Insert {
        cell: [i32; 2],
        actor: ActorKey,
    },
    Remove {
        cell: [i32; 2],
        actor: ActorKey,
    },
    Primary {
        cell: [i32; 2],
        before: u32,
        after: u32,
    },
    Flags {
        cell: [i32; 2],
        before: u32,
        after: u32,
    },
    MemberFlags {
        actor: ActorKey,
        before: u32,
        after: u32,
    },
}

pub struct SpatialIndex {
    grid: Grid,
    precision: Precision,
    tiles: Vec<Tile>,
    /// Optional change set for clients that retain a read-only copy of
    /// nearby actor keys between scans. No actor data is cached here.
    changed_cells: Vec<u64>,
    members: Members,
    /// Slot -> current generation and object. A stale GTID never resolves by
    /// casting its low bits to an object key.
    references: BTreeMap<u16, (u16, ActorKey)>,
    /// Inverse of `references`: object -> its slots, ascending. Changed only
    /// together with `references` (insert_reference/remove_reference).
    reference_slots: BTreeMap<ActorKey, std::collections::BTreeSet<u16>>,
    /// Bookkeeping only: per key, the last load-field validation that passed:
    /// its placement words, reference and `reference_epoch`, and the
    /// rectangle. tile_rectangle is a pure function of (grid, placement,
    /// precision) and grid/precision never change after `new`; the reference
    /// check reads only `references`, unchanged while the epoch is unchanged.
    checked_rects: std::collections::HashMap<
        ActorKey,
        ([u32; 10], u32, u64, crate::geometry::TileRect),
        std::hash::BuildHasherDefault<KeyHasher>,
    >,
    /// Bookkeeping only: counts every change to `references`.
    reference_epoch: u64,
    /// Bookkeeping only, never read as fields: the map a dropped load lease
    /// held, kept so the next lease can reuse its unchanged entries.
    parked: BTreeMap<ActorKey, Member>,
    nodes: Vec<Option<Node>>,
    free_nodes: Vec<NodeKey>,
    /// Native GThing+10 intrusive query links. Shared across nested queries;
    /// a fresh source create/load shell has no active traversal mark.
    query_links: QueryLinks,
    capture_events: bool,
    events: Vec<Event>,
}

/// Multiplicative hash for the integer keys of bookkeeping maps (only looked
/// up, never iterated, so no observable order depends on it).
#[derive(Default)]
pub(crate) struct KeyHasher(u64);
impl std::hash::Hasher for KeyHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 = (self.0.rotate_left(5) ^ u64::from(byte)).wrapping_mul(0x517c_c1b7_2722_0a95);
        }
    }
    fn write_u32(&mut self, value: u32) {
        self.0 = (self.0.rotate_left(5) ^ u64::from(value)).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
    fn write_u64(&mut self, value: u64) {
        self.0 = (self.0.rotate_left(5) ^ value).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}
/// Temporary field bindings for a pre-staging load operation. The persistent
/// index retains only identity/tile/node ownership between these leases; reads
/// of an unbound member remain explicit errors. No pose/flags survive drop.
pub struct LoadFields<'a> {
    index: &'a mut SpatialIndex,
}
impl LoadFields<'_> {
    pub fn index(&self) -> &SpatialIndex {
        self.index
    }
    pub fn index_mut(&mut self) -> &mut SpatialIndex {
        self.index
    }
}
impl Drop for LoadFields<'_> {
    fn drop(&mut self) {
        //`members` is left empty exactly as before; its allocation is parked
        //for reuse by the next lease_load_fields_by_ref.
        self.index.parked = std::mem::take(&mut self.index.members).into_parked();
    }
}
impl SpatialIndex {
    /// Bind the generation-bearing identity without supplying fake member
    /// fields. The native identity registry already exists before Object Init.
    pub fn register_load_reference(&mut self, key: ActorKey, reference: u32) -> Result<()> {
        if key == 0 || reference as u16 == 0 {
            return Err(Error::World("null load spatial identity".into()));
        }
        if let Some(&(generation, old_key)) = self.references.get(&(reference as u16)) {
            if generation == (reference >> 16) as u16 && old_key == key {
                return Ok(());
            }
            return Err(Error::World(
                "conflicting load spatial generation/identity".into(),
            ));
        }
        //Same answer as scanning every reference for this key.
        if self.reference_slots.get(&key).is_some_and(|slots| !slots.is_empty()) {
            return Err(Error::World(
                "load spatial key already belongs to another reference".into(),
            ));
        }
        self.insert_reference(reference as u16, ((reference >> 16) as u16, key));
        Ok(())
    }
    /// `references.insert`, keeping `reference_slots` its exact inverse.
    fn insert_reference(&mut self, slot: u16, value: (u16, ActorKey)) {
        self.reference_epoch += 1;
        if let Some((_, old)) = self.references.insert(slot, value) {
            self.forget_slot(old, slot);
        }
        self.reference_slots.entry(value.1).or_default().insert(slot);
    }
    /// `references.remove`, keeping `reference_slots` its exact inverse.
    fn remove_reference(&mut self, slot: u16) {
        self.reference_epoch += 1;
        if let Some((_, old)) = self.references.remove(&slot) {
            self.forget_slot(old, slot);
        }
    }
    fn forget_slot(&mut self, key: ActorKey, slot: u16) {
        if let Some(slots) = self.reference_slots.get_mut(&key) {
            slots.remove(&slot);
            if slots.is_empty() {
                self.reference_slots.remove(&key);
            }
        }
    }
    fn validate_load_fields(&mut self, member: &Member) -> Result<()> {
        //The words of member.placement(false): soft shape, facing, position.
        let s = &member.soft;
        let words = [
            s.kind, s.radius_bits, s.bounds[0], s.bounds[1], s.bounds[2], s.bounds[3],
            member.actor.facing[0], member.actor.facing[1],
            member.actor.position[0], member.actor.position[1],
        ];
        let checked = self.checked_rects.get(&member.key).copied();
        if let Some((checked_words, reference, epoch, _)) = checked
            && checked_words == words
            && reference == member.reference
            && epoch == self.reference_epoch
        {
            return Ok(());
        }
        if self.resolve_reference(member.reference) != Some(member.key) {
            return Err(Error::World(
                "load fields do not match the registered generation".into(),
            ));
        }
        //5534F0 reads facing only for boxes and never reads Z. A circle's
        //saved facing may contain native NaN bits: retain those raw words.
        //The actual geometry operation validates each numeric input it uses.
        let rect = match checked {
            Some((checked_words, _, _, rect)) if checked_words == words => rect,
            _ => tile_rectangle(&self.grid, &member.placement(false), self.precision)?,
        };
        self.checked_rects
            .insert(member.key, (words, member.reference, self.reference_epoch, rect));
        Ok(())
    }
    /// A synchronous operation may read these actual borrowed-field snapshots,
    /// but must commit its changed fields back before releasing the lease.
    /// The membership kernel has no outward callbacks. All candidates validate
    /// before any field is installed; the guard clears fields on every exit.
    pub fn lease_load_fields(&mut self, fields: Vec<Member>) -> Result<LoadFields<'_>> {
        if !self.members.is_empty() {
            return Err(Error::World(
                "load field lease overlaps persistent/live fields".into(),
            ));
        }
        //Strictly ascending keys cannot repeat, so the only possible errors
        //are validations, raised in the same order; the map is then bulk-built
        //from the already sorted rows. Otherwise insert one by one as before.
        if fields.windows(2).all(|pair| pair[0].key < pair[1].key) {
            for member in &fields {
                self.validate_load_fields(member)?;
            }
            self.members = Members::leased(fields.into_iter().map(|member| (member.key, member)).collect());
            return Ok(LoadFields { index: self });
        }
        let mut members = BTreeMap::new();
        for member in fields {
            self.validate_load_fields(&member)?;
            if members.insert(member.key, member).is_some() {
                return Err(Error::World("duplicate load field identity".into()));
            }
        }
        self.members = Members::leased(members);
        Ok(LoadFields { index: self })
    }
    /// `lease_load_fields(fields.iter().map(|m| (*m).clone()).collect())`,
    /// cloning only the members that differ from the previous lease's map.
    pub fn lease_load_fields_by_ref(&mut self, fields: &[&Member]) -> Result<LoadFields<'_>> {
        if !self.members.is_empty() {
            return Err(Error::World(
                "load field lease overlaps persistent/live fields".into(),
            ));
        }
        if !fields.windows(2).all(|pair| pair[0].key < pair[1].key) {
            return self.lease_load_fields(fields.iter().map(|m| (*m).clone()).collect());
        }
        //Ascending keys cannot repeat: validations are the only possible
        //errors, in the same order, before any field is installed.
        for member in fields {
            self.validate_load_fields(member)?;
        }
        //Turn the parked map into exactly {key: member} for `fields`.
        let mut map = std::mem::take(&mut self.parked);
        let mut stale = Vec::new();
        let mut added = Vec::new();
        {
            let mut parked = map.iter_mut().peekable();
            for member in fields {
                while let Some((key, _)) = parked.peek() {
                    if **key < member.key {
                        stale.push(**key);
                        parked.next();
                    } else {
                        break;
                    }
                }
                match parked.peek_mut() {
                    Some((key, slot)) if **key == member.key => {
                        if **slot != **member {
                            **slot = (*member).clone();
                        }
                        parked.next();
                    }
                    _ => added.push(*member),
                }
            }
            stale.extend(parked.map(|(key, _)| *key));
        }
        for key in stale {
            map.remove(&key);
        }
        for member in added {
            map.insert(member.key, member.clone());
        }
        self.members = Members::leased(map);
        Ok(LoadFields { index: self })
    }
    /// One-time staging transfer attaches the actual moved placement fields to
    /// existing membership. It never registers/reorders tile-list nodes again.
    pub fn attach_loaded_fields(&mut self, member: Member) -> Result<()> {
        self.validate_load_fields(&member)?;
        if self.members.get(&member.key).is_some() {
            return Err(Error::World("loaded fields already attached".into()));
        }
        self.members.insert(member);
        Ok(())
    }
    /// Original4EE5C0 for ordinary immutable shape getters. Membership sees
    /// the old actor transform until all updates finish, then virtual+C8 sees
    /// the newly committed XYZ. Presentation gating is read after that callback.
    pub fn commit_position<C: TransformCallbacks>(
        &mut self,
        key: ActorKey,
        position: [u32; 3],
        callbacks: &mut C,
    ) -> Result<()> {
        self.commit_position_fields(key, position)?;
        callbacks.position_changed(self, key)?;
        if callbacks.world_phase() != 6 && callbacks.presentation_available() {
            callbacks.presentation_position_changed(self, key)?;
        }
        Ok(())
    }
    ///4EE5C0 through the XYZ stores only. The caller must run the actual+C8
    ///and subsequent presentation gate after this short index loan ends.
    ///This prefix is not a completed native position operation.
    pub fn commit_position_fields(&mut self, key: ActorKey, position: [u32; 3]) -> Result<()> {
        for bits in position {
            aa_numeric::Fast::from_f32_bits(bits)?;
        }
        let member = self.member(key)?;
        if member.actor.flags & (1 << 26) != 0 {
            let old_a = member.placement(true);
            let old_b = member.placement(false);
            let mut new_a = old_a.clone();
            let mut new_b = old_b.clone();
            new_a.position = [position[0], position[1]];
            new_b.position = new_a.position;
            let identity = CellMember::new(key, member);
            self.update_member_tiles(identity, &old_b, &new_b, &old_a, &new_a)?;
        }
        let member = self
            .members
            .get_mut(&key)
            .ok_or_else(|| Error::World("missing spatial actor".into()))?;
        member.actor.position = [position[0], position[1]];
        member.height_bits = position[2];
        Ok(())
    }

    /// Flush a deferred movement pose with one member lookup when it leaves
    /// the tile lists untouched. A false result leaves the old pose intact
    /// and requires the caller to perform the normal ordered commits.
    pub fn try_commit_deferred_mover(
        &mut self,
        key: ActorKey,
        facing: Option<[u32; 2]>,
        position: Option<[u32; 3]>,
    ) -> bool {
        let Some(member) = self.members.get_mut(&key) else { return false };
        // Static blockers can change the primary blocker even on the same
        // tiles. Two box updates must also check the intermediate pose.
        if member.actor.flags & ((1 << 26) | (1 << 29)) != (1 << 26)
            || (member.soft.kind > 1 && facing.is_some() && position.is_some())
            || position.is_some_and(|p| !f32::from_bits(p[2]).is_finite())
        {
            return false;
        }
        let old = member.placement(false);
        let mut new = old.clone();
        if let Some(f) = facing {
            new.facing = f;
        }
        if let Some([x, y, _]) = position {
            new.position = [x, y];
        }
        let Ok(before) = tile_rectangle(&self.grid, &old, self.precision) else { return false };
        if (new.position != old.position || member.soft.kind > 1)
            && tile_rectangle(&self.grid, &new, self.precision).ok() != Some(before)
        {
            return false;
        }
        member.actor.facing = new.facing;
        member.actor.position = new.position;
        if let Some(p) = position {
            member.height_bits = p[2];
        }
        true
    }
    /// Original4EEBE0/4EE9F0. Unlike position updates, facing is committed
    /// before membership effects, so primary-reference scans see the new facing.
    pub fn set_facing<C: TransformCallbacks>(
        &mut self,
        key: ActorKey,
        facing: [u32; 2],
        callbacks: &mut C,
    ) -> Result<()> {
        let member = self.member(key)?;
        if member.actor.flags & (1 << 17) != 0 {
            return Ok(());
        }
        let old_a = member.placement(true);
        let old_b = member.placement(false);
        let three_dimensional = member.actor.flags & (1 << 12) != 0;
        let member = self
            .members
            .get_mut(&key)
            .ok_or_else(|| Error::World("missing spatial actor".into()))?;
        member.actor.facing = facing;
        member.facing_z_bits = 0;
        let normalized = normalized_facing(facing, three_dimensional, self.precision)?;
        let member = self
            .members
            .get_mut(&key)
            .ok_or_else(|| Error::World("missing spatial actor".into()))?;
        member.actor.facing = [normalized[0], normalized[1]];
        member.facing_z_bits = normalized[2];
        let new_a = member.placement(true);
        let new_b = member.placement(false);
        if member.actor.flags & (1 << 26) != 0 {
            let identity = CellMember::new(key, member);
            self.update_member_tiles(identity, &old_b, &new_b, &old_a, &new_a)?;
        }
        if callbacks.world_phase() != 6 && callbacks.presentation_available() {
            callbacks.presentation_facing_changed(self, key)?;
        }
        Ok(())
    }
    pub fn new(grid: Grid, flags: Vec<u32>, precision: Precision) -> Result<Self> {
        let count = grid.dimensions[0]
            .checked_mul(grid.dimensions[1])
            .filter(|n| *n > 0);
        if grid.dimensions.iter().any(|&n| n <= 0) || count.map(|n| n as usize) != Some(flags.len())
        {
            return Err(Error::InvalidGrid);
        }
        // Also validates the actual positive finite cell size.
        collision::probe(&grid, [0, 0], precision).map_err(|e| Error::World(e.to_string()))?;
        let tiles = flags
            .into_iter()
            .map(|flags20| Tile {
                flags20,
                primary_reference: 0,
                first_node: None,
                last_node: None,
            })
            .collect();
        Ok(Self {
            grid,
            precision,
            tiles,
            changed_cells: Vec::new(),
            members: Members::default(),
            references: BTreeMap::new(),
            reference_slots: BTreeMap::new(),
            checked_rects: std::collections::HashMap::default(),
            reference_epoch: 0,
            parked: BTreeMap::new(),
            nodes: Vec::new(),
            free_nodes: Vec::new(),
            query_links: QueryLinks::default(),
            capture_events: false,
            events: Vec::new(),
        })
    }
    pub fn grid(&self) -> &Grid {
        &self.grid
    }
    pub fn precision(&self) -> Precision {
        self.precision
    }
    pub fn members(&self) -> impl Iterator<Item = &Member> {
        self.members.values()
    }
    #[inline]
    pub fn member(&self, key: ActorKey) -> Result<&Member> {
        self.members
            .get(&key)
            .ok_or_else(|| Error::World(format!("missing spatial actor {key}")))
    }

    /// Direct native initialization stores after the same placement owner has
    /// moved here. These are not transform commands and run no move callbacks.
    /// Caller must bind the current creation allocation/generation first.
    pub fn set_initialization_scalar(
        &mut self,
        key: ActorKey,
        offset: u32,
        value: u32,
    ) -> Result<()> {
        match offset {
            0x28 => self.member_mut(key)?.height_bits = value,
            0x44 => self.member_mut(key)?.cached_tile[0] = value as i32,
            0x48 => self.member_mut(key)?.cached_tile[1] = value as i32,
            _ => {
                return Err(Error::World(
                    "initialization scalar only admits height and cached tile stores".into(),
                ));
            }
        }
        Ok(())
    }
    ///Native4D64F0's successful state24 suffix ORs bit12 without moving the
    ///object or changing membership. No arbitrary flag mask is accepted.
    pub fn mark_falling(&mut self, key: ActorKey) -> Result<()> {
        self.member_mut(key)?.actor.flags |= 0x1000;
        Ok(())
    }
    /// Native World removal4F5490/4F65B0 only ORs dead/retained bits. Those
    /// bits do not change geometry or tile membership; the same published
    /// Thing+8 word remains authoritative. General flag edits require their
    /// own placement/membership operation.
    pub fn or_removal_flags(&mut self, key: ActorKey, bits: u32) -> Result<()> {
        if !matches!(bits, 1 | 2 | 0x81) {
            return Err(Error::World(
                "removal flag write requires native1,2 or81 mask".into(),
            ));
        }
        self.member_mut(key)?.actor.flags |= bits;
        Ok(())
    }
    ///4E44E0 removes only registered/counted flags in the same Thing+8 word.
    ///These bits do not alter placement geometry or tile membership.
    pub fn clear_registration_flags(&mut self, key: ActorKey, bits: u32) -> Result<()> {
        if !matches!(bits, 0x08000000 | 0x10000000 | 0x18000000) {
            return Err(Error::World(
                "registration clear requires native bits27/28".into(),
            ));
        }
        self.member_mut(key)?.actor.flags &= !bits;
        Ok(())
    }
    ///4F9510 clears only the constructor/loading bit in the same Thing+8.
    ///This does not change placement geometry or tile membership.
    pub fn clear_loading_flag(&mut self, key: ActorKey) -> Result<()> {
        self.member_mut(key)?.actor.flags &= 0x7fff_ffff;
        Ok(())
    }
    ///54F400 temporarily clears/restores only Thing+8 bit30 around exploration.
    ///This flag does not change geometry or tile membership.
    pub fn set_fog_temporary_flag(&mut self, key: ActorKey, enabled: bool) -> Result<()> {
        let flags = &mut self.member_mut(key)?.actor.flags;
        *flags = if enabled { *flags | (1 << 30) } else { *flags & !(1 << 30) };
        Ok(())
    }
    ///4E6180 sets only registered/counted flags in this same Thing+8 word.
    ///These bits do not alter placement geometry or tile membership.
    pub fn or_registration_flags(&mut self, key: ActorKey, bits: u32) -> Result<()> {
        if !matches!(bits, 0x08000000 | 0x10000000 | 0x18000000) {
            return Err(Error::World(
                "registration OR requires native bits27/28".into(),
            ));
        }
        self.member_mut(key)?.actor.flags |= bits;
        Ok(())
    }
    pub(crate) fn member_mut(&mut self, key: ActorKey) -> Result<&mut Member> {
        self.members
            .get_mut(&key)
            .ok_or_else(|| Error::World(format!("missing spatial actor {key}")))
    }
    /// Original4EE4C0 after an explicitly evaluated virtual+B0. Ordinary Actor
    /// returns true. Derived virtual implementations must execute first and
    /// supply their actual result; flags are read after that evaluation.
    pub fn refresh_membership(&mut self, key: ActorKey, category_b0: bool) -> Result<()> {
        let flags = self.member(key)?.actor.flags;
        let wanted = category_b0 || flags & 0x4408 != 0;
        let present = flags & (1 << 26) != 0;
        if present && !wanted {
            self.remove(key)?;
        }
        if !present && wanted {
            self.insert(key)?;
        }
        Ok(())
    }
    /// The Thing +8 words of a member its host keeps (its bit 26 stays the index's).
    /// A host changing what the lists depend on takes the member out first.
    pub fn set_thing_flags(&mut self, key: ActorKey, flags: u32) -> Result<()> {
        let m = self.member_mut(key)?;
        m.actor.flags = (flags & !(1 << 26)) | (m.actor.flags & (1 << 26));
        Ok(())
    }
    /// `0x4EEBE0` for a facing already normalized by the mover, without its
    /// presentation callbacks.
    pub fn set_facing_fields(&mut self, key: ActorKey, facing: [u32; 2]) -> Result<()> {
        let member = self.member_mut(key)?;
        let old_a = member.placement(true);
        let old_b = member.placement(false);
        member.actor.facing = facing;
        let new_a = member.placement(true);
        let new_b = member.placement(false);
        if member.actor.flags & (1 << 26) != 0 {
            let identity = CellMember::new(key, member);
            self.update_member_tiles(identity, &old_b, &new_b, &old_a, &new_a)?;
        }
        Ok(())
    }
    /// Original4EE930 for ordinary Actor: write request bit3, then refresh via
    /// its actual constant-true+B0. Unchanged requests perform no refresh.
    pub fn set_ordinary_membership_request(
        &mut self,
        key: ActorKey,
        requested: bool,
    ) -> Result<()> {
        let m = self.member_mut(key)?;
        let before = m.actor.flags;
        if (before & 8 != 0) == requested {
            return Ok(());
        }
        m.actor.flags = if requested { before | 8 } else { before & !8 };
        let after = m.actor.flags;
        self.emit(Event::MemberFlags {
            actor: key,
            before,
            after,
        })?;
        self.refresh_membership(key, true)
    }
    ///4EB820 stores the current position-derived44/48 after Object effects.
    ///The expected cell is checked here so this API cannot install a detached
    ///cache unrelated to the same current member/coordinate-shift owner.
    pub fn store_position_cached_tile(&mut self, key: ActorKey, tile: [i32; 2]) -> Result<()> {
        let xy = self.member(key)?.actor.position;
        let shift = self.grid.coordinate_shift & 31;
        let expected = [
            Fast::from_f32_bits(xy[0])?.truncate_i32()? >> shift,
            Fast::from_f32_bits(xy[1])?.truncate_i32()? >> shift,
        ];
        if expected != tile {
            return Err(Error::World(
                "4EB820 cache is not the current native position cell".into(),
            ));
        }
        self.member_mut(key)?.cached_tile = tile;
        Ok(())
    }
    /// Mark the current lists and flags20 as the baseline. Consumers
    /// must discard or revalidate old copies before resetting this set.
    pub fn watch_cell_lists(&mut self) {
        self.changed_cells.resize(self.tiles.len().div_ceil(64), 0);
        self.changed_cells.fill(0);
    }

    #[inline]
    fn note_cell_change(&mut self, i: usize) {
        if let Some(bits) = self.changed_cells.get_mut(i / 64) {
            *bits |= 1u64 << (i % 64);
        }
    }

    /// True only for an unedited, valid tile since watch_cell_lists.
    /// An unchanged list does not imply that its members stayed still.
    #[inline]
    pub fn cell_list_unchanged(&self, cell: [i32; 2]) -> bool {
        let Ok(i) = self.tile_index(cell) else { return false };
        self.changed_cells.get(i / 64).is_some_and(|bits| bits & (1u64 << (i % 64)) == 0)
    }

    pub fn tile(&self, cell: [i32; 2]) -> Result<&Tile> {
        Ok(&self.tiles[self.tile_index(cell)?])
    }
    #[inline]
    pub fn node(&self, key: NodeKey) -> Result<&Node> {
        self.nodes
            .get(key as usize)
            .and_then(Option::as_ref)
            .ok_or_else(|| Error::World("stale spatial list node".into()))
    }
    pub fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }
    /// Native-write diagnostics, disabled for normal live simulation. Disabling
    /// discards buffered diagnostics; actual engine callbacks are separate.
    pub fn set_event_capture(&mut self, enabled: bool) {
        self.capture_events = enabled;
        if !enabled {
            self.events.clear();
        }
    }
    pub fn resolve_reference(&self, reference: u32) -> Option<ActorKey> {
        self.references
            .get(&(reference as u16))
            .and_then(|&(generation, key)| (generation == (reference >> 16) as u16).then_some(key))
    }
    /// Current generation-bearing identity, including between load-field
    /// leases. No mutable pose/flag lookup is needed for a native list node.
    pub fn reference_for_key(&self, key: ActorKey) -> Result<u32> {
        //The key's slots ascending: the matches of scanning every reference.
        let mut matches = self
            .reference_slots
            .get(&key)
            .into_iter()
            .flatten()
            .map(|slot| {
                let (generation, _) = self.references[slot];
                (u32::from(generation) << 16) | u32::from(*slot)
            });
        let reference = matches
            .next()
            .ok_or_else(|| Error::World("spatial key has no current reference".into()))?;
        if matches.next().is_some() {
            return Err(Error::World(
                "spatial key has duplicate current references".into(),
            ));
        }
        Ok(reference)
    }
    /// Register exact geometry without publishing tile membership. Normal
    /// creation and saved-ID restoration prepare their actual shapes first.
    pub fn register(&mut self, member: Member) -> Result<()> {
        if member.key == 0 || member.reference as u16 == 0 {
            return Err(Error::World(
                "null actor identity/GTID slot cannot be registered".into(),
            ));
        }
        if self.members.get(&member.key).is_some()
            || self.references.contains_key(&(member.reference as u16))
        {
            return Err(Error::World("duplicate spatial identity/GTID slot".into()));
        }
        //Use the same native-read domain as the load/attach path: circular
        //geometry does not numerically inspect facing or height words.
        tile_rectangle(&self.grid, &member.placement(false), self.precision)?;
        self.insert_reference(
            member.reference as u16,
            ((member.reference >> 16) as u16, member.key),
        );
        self.members.insert(member);
        Ok(())
    }
    /// Native GTID retirement can precede object storage reclamation. Geometry
    /// remains available until its ordered membership removal has completed.
    pub fn retire_reference(&mut self, reference: u32) {
        if self.resolve_reference(reference).is_some() {
            self.remove_reference(reference as u16);
        }
    }
    pub fn unregister(&mut self, key: ActorKey) -> Result<Member> {
        if self.query_links.get(key).is_some() {
            return Err(Error::World(
                "cannot reclaim an actor held by a spatial query".into(),
            ));
        }
        if self.nodes.iter().flatten().any(|node| node.actor == key) {
            return Err(Error::World(
                "cannot reclaim an actor still in tile lists".into(),
            ));
        }
        let reference = self.member(key)?.reference;
        self.retire_reference(reference);
        self.members
            .remove(&key)
            .ok_or_else(|| Error::World("missing spatial actor".into()))
    }
    pub fn actors_at(&self, cell: [i32; 2]) -> Result<Vec<ActorKey>> {
        let mut out = Vec::new();
        let mut node = self.tile(cell)?.first_node;
        while let Some(key) = node {
            let n = self.node(key)?;
            out.push(n.actor);
            node = n.next;
        }
        Ok(out)
    }
    /// Mark once, returning the same validated member for the immediate
    /// flag check. A nested scan must leave the outer scan's marks alone.
    #[inline]
    pub(crate) fn mark_member(&mut self, head: &mut Option<ActorKey>, key: ActorKey) -> Result<Option<&Member>> {
        let member = self.members.get(&key)
            .ok_or_else(|| Error::World(format!("missing spatial actor {key}")))?;
        if *head == Some(key) || !self.query_links.mark(key, head.unwrap_or(key)) {
            return Ok(None);
        }
        *head = Some(key);
        Ok(Some(member))
    }

    /// The first visited actor points to itself as a tail sentinel.
    #[inline]
    pub(crate) fn unmark_member(&mut self, key: ActorKey) -> Result<Option<ActorKey>> {
        self.member(key)?;
        Ok(self.query_links.remove(key).filter(|&next| next != key))
    }

    #[cfg(test)]
    pub(crate) fn query_link(&self, key: ActorKey) -> Result<Option<ActorKey>> {
        self.member(key)?;
        Ok(self.query_links.get(key))
    }
    #[cfg(test)]
    pub(crate) fn set_query_link(&mut self, key: ActorKey, link: Option<ActorKey>) -> Result<()> {
        self.member(key)?;
        self.query_links.remove(key);
        if let Some(link) = link {
            self.query_links.mark(key, link);
        }
        Ok(())
    }
    fn tile_index(&self, cell: [i32; 2]) -> Result<usize> {
        if (0..2).any(|a| cell[a] < 0 || cell[a] >= self.grid.dimensions[a]) {
            return Err(Error::InvalidGrid);
        }
        Ok(cell[1] as usize * self.grid.dimensions[0] as usize + cell[0] as usize)
    }
    fn emit(&mut self, event: Event) -> Result<()> {
        if !self.capture_events {
            return Ok(());
        }
        self.events
            .try_reserve(1)
            .map_err(|_| Error::World("spatial event allocation failed".into()))?;
        self.events.push(event);
        Ok(())
    }
    fn allocate_node(&mut self, node: Node) -> Result<NodeKey> {
        if let Some(key) = self.free_nodes.pop() {
            self.nodes[key as usize] = Some(node);
            return Ok(key);
        }
        let key = u32::try_from(self.nodes.len())
            .map_err(|_| Error::World("native node identity representation exhausted".into()))?;
        self.nodes
            .try_reserve(1)
            .map_err(|_| Error::World("spatial node allocation failed".into()))?;
        self.nodes.push(Some(node));
        Ok(key)
    }
    fn set_primary(&mut self, cell: [i32; 2], reference: u32) -> Result<()> {
        let i = self.tile_index(cell)?;
        let before = self.tiles[i].primary_reference;
        self.tiles[i].primary_reference = reference;
        self.emit(Event::Primary {
            cell,
            before,
            after: reference,
        })
    }
    fn wall_overlaps(&self, key: ActorKey, cell: [i32; 2]) -> Result<bool> {
        let m = self.member(key)?;
        if !m.actor_category
            || !m.wall_present
            || !marks_blocker(
                m.actor.flags,
                m.blocking.radius_bits,
                self.grid.cell_size_bits,
                self.precision,
            )?
        {
            return Ok(false);
        }
        let probe = collision::probe(&self.grid, cell, self.precision)
            .map_err(|e| Error::World(e.to_string()))?;
        collision::overlaps(&m.blocking, &m.actor, &probe, self.precision)
            .map_err(|e| Error::World(e.to_string()))
    }
    /// Original54F6F0: push-front, preserve first tail, then select a Wall
    /// reference only if the existing generation-bearing handle is unresolved.
    fn insert_cell(&mut self, member: CellMember, cell: [i32; 2]) -> Result<()> {
        let key = member.key;
        let i = self.tile_index(cell)?;
        let node = self.allocate_node(Node {
            actor: key,
            next: self.tiles[i].first_node,
        })?;
        self.note_cell_change(i);
        self.tiles[i].first_node = Some(node);
        if self.tiles[i].last_node.is_none() {
            self.tiles[i].last_node = Some(node);
        }
        self.emit(Event::Insert { cell, actor: key })?;
        if member.can_be_wall
            && self.resolve_reference(self.tiles[i].primary_reference).is_none()
            && self.wall_overlaps(key, cell)?
        {
            self.set_primary(cell, member.reference)?;
        }
        Ok(())
    }
    /// Original4F1430 removes only the first matching actor, repairing the tail.
    ///54F780 then rescans from the surviving head if that actor held the primary.
    fn remove_cell(&mut self, member: CellMember, cell: [i32; 2]) -> Result<()> {
        let key = member.key;
        let i = self.tile_index(cell)?;
        let mut previous = None;
        let mut cursor = self.tiles[i].first_node;
        while let Some(node_key) = cursor {
            let node = self.node(node_key)?.clone();
            if node.actor == key {
                self.note_cell_change(i);
                if let Some(previous) = previous {
                    self.nodes[previous as usize].as_mut().unwrap().next = node.next;
                } else {
                    self.tiles[i].first_node = node.next;
                }
                if self.tiles[i].last_node == Some(node_key) {
                    self.tiles[i].last_node = previous;
                }
                self.nodes[node_key as usize] = None;
                self.free_nodes.push(node_key);
                break;
            }
            previous = cursor;
            cursor = node.next;
        }
        self.emit(Event::Remove { cell, actor: key })?;
        if self.tiles[i].primary_reference == member.reference {
            self.set_primary(cell, 0)?;
            let mut cursor = self.tiles[i].first_node;
            while let Some(node_key) = cursor {
                let node = self.node(node_key)?.clone();
                if self.wall_overlaps(node.actor, cell)? {
                    self.set_primary(cell, self.member(node.actor)?.reference)?;
                    break;
                }
                cursor = node.next;
            }
        }
        Ok(())
    }
    /// Exact unfiltered54F190 branch over authoritative current placements.
    pub fn find_blocker(&self, cell: [i32; 2]) -> Result<Option<ActorKey>> {
        let probe = collision::probe(&self.grid, cell, self.precision)
            .map_err(|e| Error::World(e.to_string()))?;
        let mut cursor = self.tile(cell)?.first_node;
        while let Some(key) = cursor {
            let node = self.node(key)?;
            let member = self.member(node.actor)?;
            if marks_blocker(
                member.actor.flags,
                member.blocking.radius_bits,
                self.grid.cell_size_bits,
                self.precision,
            )? && collision::overlaps(&member.blocking, &member.actor, &probe, self.precision)
                .map_err(|e| Error::World(e.to_string()))?
            {
                return Ok(Some(node.actor));
            }
            cursor = node.next;
        }
        Ok(None)
    }
    fn member_flag(&mut self, key: ActorKey, indexed: bool) -> Result<u32> {
        let m = self
            .members
            .get_mut(&key)
            .ok_or_else(|| Error::World("missing spatial actor".into()))?;
        let before = m.actor.flags;
        m.actor.flags = if indexed {
            before | 1 << 26
        } else {
            before & !(1 << 26)
        };
        let after = m.actor.flags;
        self.emit(Event::MemberFlags {
            actor: key,
            before,
            after,
        })?;
        Ok(after)
    }
    fn blocker_flag(&mut self, cell: [i32; 2], set: bool) -> Result<()> {
        let i = self.tile_index(cell)?;
        self.note_cell_change(i);
        let before = self.tiles[i].flags20;
        self.tiles[i].flags20 = if set { before | 0x400 } else { before & !0x400 };
        self.emit(Event::Flags {
            cell,
            before,
            after: self.tiles[i].flags20,
        })
    }
    fn full_membership(
        &mut self,
        member: CellMember,
        soft: &Placement,
        blocking: &Placement,
        insert: bool,
    ) -> Result<()> {
        let rect = tile_rectangle(&self.grid, soft, self.precision)?;
        self.full_membership_rect(member, rect, blocking, insert)
    }

    fn full_membership_rect(
        &mut self,
        member: CellMember,
        rect: TileRect,
        blocking: &Placement,
        insert: bool,
    ) -> Result<()> {
        for x in rect.min[0]..=rect.max[0] {
            for y in rect.min[1]..=rect.max[1] {
                if insert {
                    self.insert_cell(member, [x, y])?;
                } else {
                    self.remove_cell(member, [x, y])?;
                }
            }
        }
        let flags = self.member_flag(member.key, insert)?;
        if marks_blocker(
            flags,
            member.radius_bits,
            self.grid.cell_size_bits,
            self.precision,
        )? {
            let actor = Actor {
                definition: member.definition,
                flags,
                position: blocking.position,
                facing: blocking.facing,
            };
            for x in rect.min[0]..=rect.max[0] {
                for y in rect.min[1]..=rect.max[1] {
                    let cell = [x, y];
                    let probe = collision::probe(&self.grid, cell, self.precision)
                        .map_err(|e| Error::World(e.to_string()))?;
                    if collision::overlaps(&blocking.shape, &actor, &probe, self.precision)
                        .map_err(|e| Error::World(e.to_string()))?
                        && (insert || self.find_blocker(cell)?.is_none())
                    {
                        self.blocker_flag(cell, insert)?;
                    }
                }
            }
        }
        Ok(())
    }
    pub fn insert(&mut self, key: ActorKey) -> Result<()> {
        let member = self.member(key)?;
        let soft = member.placement(false);
        let blocking = member.placement(true);
        self.full_membership(CellMember::new(key, member), &soft, &blocking, true)
    }
    pub fn remove(&mut self, key: ActorKey) -> Result<()> {
        let member = self.member(key)?;
        let soft = member.placement(false);
        let blocking = member.placement(true);
        self.full_membership(CellMember::new(key, member), &soft, &blocking, false)
    }
    /// Original5539B0. Member's authoritative transform is deliberately still
    /// its native current transform throughout the membership side effects.
    pub fn update_tiles(
        &mut self,
        key: ActorKey,
        old_soft: &Placement,
        new_soft: &Placement,
        old_blocking: &Placement,
        new_blocking: &Placement,
    ) -> Result<()> {
        let member = CellMember::new(key, self.member(key)?);
        self.update_member_tiles(member, old_soft, new_soft, old_blocking, new_blocking)
    }

    fn update_member_tiles(
        &mut self,
        member: CellMember,
        old_soft: &Placement,
        new_soft: &Placement,
        old_blocking: &Placement,
        new_blocking: &Placement,
    ) -> Result<()> {
        if member.initial_flags & (1 << 26) == 0 {
            return Ok(());
        }
        let old = tile_rectangle(&self.grid, old_soft, self.precision)?;
        let new = if old_soft.shape.kind <= 1
            && old_soft.shape == new_soft.shape
            && old_soft.position == new_soft.position
        {
            // The bounds of points and circles ignore changes in facing.
            old
        } else {
            tile_rectangle(&self.grid, new_soft, self.precision)?
        };
        if marks_blocker(
            member.initial_flags,
            member.radius_bits,
            self.grid.cell_size_bits,
            self.precision,
        )? {
            self.full_membership_rect(member, old, old_blocking, false)?;
            return self.full_membership_rect(member, new, new_blocking, true);
        }
        if old == new {
            return Ok(());
        }
        if !old.overlaps_strict(new) {
            self.full_membership_rect(member, old, old_blocking, false)?;
            return self.full_membership_rect(member, new, new_blocking, true);
        }
        let union: TileRect = old.union(new);
        for y in union.min[1]..=union.max[1] {
            for x in union.min[0]..=union.max[0] {
                let cell = [x, y];
                if old.contains(cell) {
                    if !new.contains(cell) {
                        self.remove_cell(member, cell)?;
                    }
                } else if new.contains(cell) {
                    self.insert_cell(member, cell)?;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod deferred_mover_tests {
    use super::*;

    fn index(precision: Precision) -> SpatialIndex {
        let grid = Grid { dimensions: [6, 5], coordinate_shift: 1, cell_size_bits: 2f32.to_bits() };
        let mut index = SpatialIndex::new(grid, vec![0; 30], precision).unwrap();
        for key in 1..=3 {
            let shape = Shape { kind: 1, radius_bits: 0.5f32.to_bits(), bounds: [0; 4] };
            index.register(Member {
                key,
                reference: key,
                actor: Actor {
                    definition: 1,
                    flags: 1 << 10,
                    position: [3f32.to_bits(); 2],
                    facing: [1f32.to_bits(), 0],
                },
                height_bits: 0,
                facing_z_bits: 0,
                cached_tile: [1, 1],
                blocking: shape.clone(),
                soft: shape.clone(),
                target: shape,
                actor_category: true,
                wall_present: false,
            }).unwrap();
            index.insert(key).unwrap();
        }
        index.set_event_capture(true);
        index
    }

    #[test]
    fn watched_cells_notice_interior_removal_reinsertion_and_blocker_flags() {
        let mut s = index(Precision::Double53);
        assert!(!s.cell_list_unchanged([1, 1]));
        s.watch_cell_lists();
        s.commit_position_fields(2, [3.1f32.to_bits(), 3f32.to_bits(), 0]).unwrap();
        assert!(s.cell_list_unchanged([1, 1]));
        s.remove(2).unwrap();
        assert!(!s.cell_list_unchanged([1, 1]));
        assert!(s.cell_list_unchanged([2, 1]));
        s.watch_cell_lists();
        s.insert(2).unwrap();
        assert!(!s.cell_list_unchanged([1, 1]));
        s.blocker_flag([2, 1], true).unwrap();
        assert!(!s.cell_list_unchanged([2, 1]));
        assert!(!s.cell_list_unchanged([6, 4]));
    }

    fn assert_same(a: &mut SpatialIndex, b: &mut SpatialIndex) {
        for key in 1..=3 {
            assert_eq!(a.member(key).unwrap(), b.member(key).unwrap());
        }
        for y in 0..5 {
            for x in 0..6 {
                let cell = [x, y];
                assert_eq!(a.actors_at(cell).unwrap(), b.actors_at(cell).unwrap());
                let (ta, tb) = (a.tile(cell).unwrap(), b.tile(cell).unwrap());
                assert_eq!((ta.flags20, ta.primary_reference, ta.first_node, ta.last_node),
                           (tb.flags20, tb.primary_reference, tb.first_node, tb.last_node));
            }
        }
        assert_eq!(a.take_events(), b.take_events());
    }

    #[test]
    fn live_members_keep_key_order_and_mixed_query_links_after_reuse() {
        let mut index = index(Precision::Double53);
        let mut expected = index.members().map(|m| (m.key, m.clone())).collect::<BTreeMap<_, _>>();
        // Include page boundaries, the storage cutoff and keys with the same
        // low word as a live actor but unrelated native references.
        let keys = [0x4000_0001, 64, u32::MAX, 0x3fff, 63, 0x4000, 65, 0x2000_4000];
        for (n, key) in keys.into_iter().enumerate() {
            let mut m = index.member(1).unwrap().clone();
            m.key = key;
            m.reference = 100 + n as u32;
            m.actor.flags &= !(1 << 26);
            index.register(m.clone()).unwrap();
            assert!(index.register(m.clone()).is_err());
            expected.insert(key, m);
        }
        assert!(index.members().eq(expected.values()));
        assert!(index.member(500).is_err());
        assert!(index.member(62).is_err());
        assert!(index.lease_load_fields(Vec::new()).is_err());
        let (mut outer, mut inner) = (None, None);
        for key in keys {
            assert_eq!(index.mark_member(&mut outer, key).unwrap(), Some(&expected[&key]));
            assert!(index.unregister(key).is_err());
        }
        index.mark_member(&mut inner, 1).unwrap();
        for key in keys {
            assert!(index.mark_member(&mut inner, key).unwrap().is_none());
        }
        crate::query::clear(&mut index, &mut inner).unwrap();
        assert_eq!(index.query_link(64).unwrap(), Some(0x4000_0001));
        crate::query::clear(&mut index, &mut outer).unwrap();
        assert!(index.query_links.is_empty());
        for key in keys {
            let mut m = index.unregister(key).unwrap();
            assert_eq!(expected.remove(&key), Some(m.clone()));
            assert!(index.member(key).is_err());
            assert!(index.members().eq(expected.values()));
            m.reference += 1 << 16;
            m.actor.flags ^= 0x80;
            expected.insert(key, m.clone());
            index.register(m).unwrap();
            assert_eq!(index.member(key).unwrap(), &expected[&key]);
            assert!(index.members().eq(expected.values()));
        }
    }

    #[test]
    fn load_leases_park_and_rebind_low_keys_before_live_attachment() {
        let mut index = index(Precision::Double53);
        let mut rows = Vec::new();
        for key in 1..=3 {
            index.remove(key).unwrap();
            let row = index.unregister(key).unwrap();
            index.register_load_reference(key, row.reference).unwrap();
            rows.push(row);
        }
        {
            let mut lease = index.lease_load_fields(rows[..2].to_vec()).unwrap();
            lease.index_mut().attach_loaded_fields(rows[2].clone()).unwrap();
            assert!(lease.index().members().eq(rows.iter()));
            lease.index_mut().member_mut(2).unwrap().height_bits = 9;
        }
        assert!(index.members().next().is_none());
        assert!(index.member(2).is_err());
        {
            let lease = index.lease_load_fields_by_ref(&[&rows[0], &rows[1]]).unwrap();
            assert!(lease.index().members().eq(rows[..2].iter()));
            assert!(lease.index().member(3).is_err());
        }
        for m in rows.iter().rev() {
            index.attach_loaded_fields(m.clone()).unwrap();
        }
        assert!(index.members().eq(rows.iter()));
    }

    #[test]
    fn nested_marks_clear_only_their_own_chain_and_validate_missing_actors() {
        let mut index = index(Precision::Double53);
        for _ in 0..3 {
            let (mut outer, mut inner) = (None, None);
            assert_eq!(index.mark_member(&mut outer, 1).unwrap().unwrap().key, 1);
            assert_eq!(index.mark_member(&mut outer, 2).unwrap().unwrap().key, 2);
            assert!(index.mark_member(&mut inner, 1).unwrap().is_none());
            assert_eq!(index.mark_member(&mut inner, 3).unwrap().unwrap().key, 3);
            assert!(index.mark_member(&mut inner, 3).unwrap().is_none());
            assert!(index.mark_member(&mut inner, 99).is_err());
            assert_eq!(inner, Some(3));
            crate::query::clear(&mut index, &mut inner).unwrap();
            assert_eq!(index.query_link(3).unwrap(), None);
            assert_eq!(index.query_link(2).unwrap(), Some(1));
            assert_eq!(index.query_link(1).unwrap(), Some(1));
            crate::query::clear(&mut index, &mut outer).unwrap();
            assert!(index.query_links.is_empty());
        }
    }

    #[test]
    fn non_wall_mover_crossing_a_cell_preserves_order_and_primary_cleanup() {
        let mut index = index(Precision::Double53);
        let cell = [1, 1];
        // A formerly primary member can lose its wall before leaving its
        // old cells. Removal must still clear its reference and rescan.
        index.set_primary(cell, 2).unwrap();
        let _ = index.take_events();
        let before = index.member(2).unwrap().actor.flags;
        let cleared = before & !(1 << 26);
        index.commit_position_fields(2, [3.75f32.to_bits(), 3f32.to_bits(), 0]).unwrap();
        assert_eq!(index.actors_at(cell).unwrap(), [2, 3, 1]);
        assert_eq!(index.actors_at([2, 1]).unwrap(), [2]);
        assert_eq!(index.tile(cell).unwrap().primary_reference, 0);
        assert_eq!(index.take_events(), [
            Event::Remove { cell, actor: 2 },
            Event::Primary { cell, before: 2, after: 0 },
            Event::MemberFlags { actor: 2, before, after: cleared },
            Event::Insert { cell, actor: 2 },
            Event::Insert { cell: [2, 1], actor: 2 },
            Event::MemberFlags { actor: 2, before: cleared, after: before },
        ]);
    }

    #[test]
    fn pose_only_commits_preserve_rows_node_order_and_fallback_effects() {
        for pc in [Precision::Single24, Precision::Double53, Precision::Extended64] {
            let (mut fast, mut normal) = (index(pc), index(pc));
            let facing = [0, (-1f32).to_bits()];
            let pos = [3.25f32.to_bits(), 3f32.to_bits(), (-0f32).to_bits()];
            assert!(fast.try_commit_deferred_mover(2, Some(facing), Some(pos)));
            normal.set_facing_fields(2, facing).unwrap();
            normal.commit_position_fields(2, pos).unwrap();
            assert_same(&mut fast, &mut normal);

            // A change in the listed cells can precede a centre tile change.
            for x in [3.75f32, 7., 3.] {
                let moved = [x.to_bits(), pos[1], pos[2]];
                assert!(!fast.try_commit_deferred_mover(2, None, Some(moved)));
                assert_same(&mut fast, &mut normal);
                fast.commit_position_fields(2, moved).unwrap();
                normal.commit_position_fields(2, moved).unwrap();
                assert_same(&mut fast, &mut normal);
            }
            assert!(!fast.try_commit_deferred_mover(2, Some(facing), Some([0, 0, f32::NAN.to_bits()])));
            assert_same(&mut fast, &mut normal);
            fast.set_thing_flags(2, 0x2000_0400).unwrap();
            normal.set_thing_flags(2, 0x2000_0400).unwrap();
            assert!(!fast.try_commit_deferred_mover(2, Some(facing), Some(pos)));
            assert_same(&mut fast, &mut normal);
        }
    }
}
