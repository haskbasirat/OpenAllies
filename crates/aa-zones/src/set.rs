//! Interned zone sets (`.\Source\Sim\Zones.cpp`): the per-tile set of zone
//! sources `(actor, zone-type flags)` that covers a map tile.
//!
//! Native layout. A tile's `+4` word points at a reference-counted, globally
//! interned set object of one of two classes:
//! - leaf (vtable `0xA323E8`, 0x14 bytes): `{vtable, refs +4, actor +8,
//!   flags u16 +0xC, hash link +0x10}`, interned in the GWorld+0x19C table by
//!   `(actor, flags)` (`0x516360` lookup/create, `0x5162D0` constructor,
//!   `0x515FA0` insert, `0x514EF0` rehash, `0x516160`/`0x515C90` removal);
//! - union (vtable `0xA32388`, 0x20 bytes): `{vtable, refs +4, tail +8 (leaf or
//!   union), head +0xC (always a leaf), scratch back-link +0x10, hash link
//!   +0x14, hash sum +0x18, length +0x1C}`, interned in the GWorld+0x1A0 table
//!   (`0x5161C0` lookup/create, `0x515FF0` constructor, `0x514E90` insert,
//!   `0x514800` rehash, `0x5160D0`/`0x515D20` removal) under the structural
//!   equality `0x5154E0` (+ `0x514960`).
//!
//! Iteration order (every union virtual): the head, then the tail's head, and
//! so on, ending with the final leaf; [`ZonePool::entries`] returns it.
//!
//! Interning semantics proven by the oracle (research/phase8-zones/
//! native-zone-sets.json):
//! - `cons(tail, head)` returns the existing node with the same `(tail, head)`;
//!   when `tail` is a leaf it also returns an existing node `(head, tail)` (the
//!   swapped two-element list, `0x5154E0` second test). The deeper branch of
//!   `0x5154E0` (`0x514960`) needs a list holding one leaf twice, which the
//!   add/remove operations never build, so it never matches (not reached by the
//!   oracle either). Hence a two-element list keeps the order of the first
//!   equal set alive anywhere on the map, and longer lists inherit that order
//!   through their shared tails.
//! - Objects are destroyed when their reference count drops to zero (union
//!   destructor `0x5160D0` releases the head first, then the tail), so the
//!   interned order depends on which sets are alive. [`ZonePool`] keeps the
//!   same reference counts (tile references plus child references).
//!
//! Hash buckets, the auto-grow rehash sizes and object addresses are not
//! observable (each key has at most one live match) and are not modelled: the
//! native tables grow without bound, so no capacity limit is removed or kept.
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Native actor identity (the actor pointer; equality is identity).
pub type ActorKey = u32;

/// One leaf: a zone source actor and its zone-type flags (`1 << type`, OR-ed
/// for several zone types of the same actor).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Entry {
    pub actor: ActorKey,
    pub flags: u16,
}

/// Union node identifier inside a [`ZonePool`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct NodeId(pub u32);

/// A non-empty interned set: a leaf (identified by value) or a union node.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum SetRef {
    Leaf(Entry),
    Node(NodeId),
}

/// Inline the leaf payload so the tail tag fits alongside its flags. The
/// public SetRef layout, serialized representation and NodeIds stay intact.
#[derive(Clone, Copy, Debug)]
enum Tail {
    Leaf { actor: ActorKey, flags: u16 },
    Node(NodeId),
}

impl From<SetRef> for Tail {
    fn from(set: SetRef) -> Self {
        match set {
            SetRef::Leaf(Entry { actor, flags }) => Self::Leaf { actor, flags },
            SetRef::Node(id) => Self::Node(id),
        }
    }
}

#[derive(Clone, Debug)]
struct Node {
    tail: Tail,
    // Store the fields separately so the summary occupies Entry's padding.
    head_actor: ActorKey,
    head_flags: u16,
    all_flags: u16,
    refs: u32,
    /// The portion of refs held by other union objects. A live parent
    /// keeps every child reachable, so a checked root validates its chain.
    parents: u32,
    /// Store the first parent directly on its tail. Linear chains need
    /// no global hash entries except for the order-sensitive last pair.
    direct_parent: Option<NodeId>,
    len: u32,
    /// Negative membership filter, including the entire tail.
    actors: u64,
    /// For a union tail, the next node that might hold something other
    /// than sight, stopping at the last pair to check its final leaf too.
    next_non_sight: NodeId,
    /// Equivalent link for the supply-only reads of relay searches.
    next_supply: NodeId,
    /// Changes when this slot is freed. Cached edits never own references.
    generation: u32,
}

impl Node {
    #[inline]
    fn tail(&self) -> SetRef {
        match self.tail {
            Tail::Leaf { actor, flags } => SetRef::Leaf(Entry { actor, flags }),
            Tail::Node(id) => SetRef::Node(id),
        }
    }

    #[inline]
    fn masked_tail(&self, mask: u16) -> SetRef {
        match self.tail {
            Tail::Node(_) if mask == SUPPLY => SetRef::Node(self.next_supply),
            Tail::Node(_) if mask & SIGHT == 0 => SetRef::Node(self.next_non_sight),
            _ => self.tail(),
        }
    }

    #[inline]
    fn head(&self) -> Entry {
        Entry { actor: self.head_actor, flags: self.head_flags }
    }
}

const SIGHT: u16 = 0x42;
const SUPPLY: u16 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Edit {
    actor: ActorKey,
    flags: u16,
    remove: bool,
}

/// Adjacent tiles share suffixes, especially under overlapping sight
/// circles. A second edit of an immutable suffix can reuse its live result
/// without searching and re-interning every link. Both IDs can be recycled.
#[derive(Clone, Copy, Debug)]
struct CachedEdit {
    source: NodeId,
    source_generation: u32,
    edit: Edit,
    result: NodeId,
    result_generation: u32,
}

const CACHE_SLOTS: usize = 512;

/// Floods repeatedly ask about the same actor on adjacent tiles. A live
/// union's entries are immutable, including those of its shared suffixes.
#[derive(Clone, Copy, Debug)]
struct Membership {
    id: NodeId,
    generation: u32,
    actor: ActorKey,
    mask: u16,
    present: bool,
}

const MEMBERSHIP_SLOTS: usize = 64;

#[inline]
fn actor_bit(actor: ActorKey) -> u64 {
    // Spread both consecutive IDs and aligned keys over the word.
    1u64 << (actor.wrapping_mul(0x9e37_79b9) >> 26)
}

/// FxHash (the rustc hasher) for the lookup tables the zone code hits on
/// every tile change. No table's iteration order is observable (see the
/// module doc), so the hasher only changes the speed.
#[derive(Clone, Copy, Debug, Default)]
pub struct FxHasher {
    hash: u64,
}

impl FxHasher {
    fn add(&mut self, word: u64) {
        self.hash = (self.hash.rotate_left(5) ^ word).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
}

impl std::hash::Hasher for FxHasher {
    fn write(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(8) {
            let mut w = [0u8; 8];
            w[..chunk.len()].copy_from_slice(chunk);
            self.add(u64::from_le_bytes(w));
        }
    }
    fn write_u8(&mut self, i: u8) {
        self.add(u64::from(i));
    }
    fn write_u16(&mut self, i: u16) {
        self.add(u64::from(i));
    }
    fn write_u32(&mut self, i: u32) {
        self.add(u64::from(i));
    }
    fn write_u64(&mut self, i: u64) {
        self.add(i);
    }
    fn write_usize(&mut self, i: usize) {
        self.add(i as u64);
    }
    fn finish(&self) -> u64 {
        self.hash
    }
}

/// [`FxHasher`] builder.
pub type FxBuild = std::hash::BuildHasherDefault<FxHasher>;

/// Compact lookup key only. The ordered head and tail always live in the
/// node. A leaf pair has one key regardless of which order arrived first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Pair(u64, u64);

impl Pair {
    #[inline]
    fn new(tail: SetRef, head: Entry) -> Self {
        // FxHasher multiplies the last word by an odd constant. Put actor
        // IDs low so heads with common flags spread across table buckets.
        let leaf = |e: Entry| (u64::from(e.flags) << 32) | u64::from(e.actor);
        let h = leaf(head);
        match tail {
            SetRef::Node(id) => Self((1 << 63) | u64::from(id.0), h),
            SetRef::Leaf(entry) => {
                let t = leaf(entry);
                Self(t.min(h), t.max(h))
            }
        }
    }
}

/// The two global intern tables (GWorld+0x19C leaves, GWorld+0x1A0 unions).
#[derive(Clone, Debug, Default)]
pub struct ZonePool {
    nodes: Vec<Option<Node>>,
    free: Vec<(NodeId, u32)>,
    edits: Vec<Option<CachedEdit>>,
    membership: Vec<Option<Membership>>,
    by_pair: HashMap<Pair, NodeId, FxBuild>,
    leaves: HashMap<Entry, u32, FxBuild>,
    /// The walked prefix of [`Self::add`] / [`Self::remove`], kept between
    /// calls: a tile change makes dozens of them.
    prefix: Vec<NodeId>,
    /// Set only if a caller releases a borrowed child as though it owned
    /// the reference. Keep reporting stale tails before invoking callbacks.
    check_tails: bool,
}

/// The entries of a set in native iteration order ([`ZonePool::iter`]).
pub struct SetIter<'a> {
    pool: &'a ZonePool,
    cur: Option<SetRef>,
}

impl Iterator for SetIter<'_> {
    type Item = Entry;
    #[inline]
    fn next(&mut self) -> Option<Entry> {
        match self.cur? {
            SetRef::Leaf(e) => {
                self.cur = None;
                Some(e)
            }
            SetRef::Node(id) => {
                let n = self.pool.nodes[id.0 as usize].as_ref().expect("chain checked by ZonePool::iter");
                self.cur = Some(n.tail());
                Some(n.head())
            }
        }
    }
}

/// One interned object as reported by [`ZonePool::live`]: its entries in
/// iteration order and its reference count.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct LiveSet {
    pub entries: Vec<Entry>,
    pub refs: u32,
}

impl ZonePool {
    pub fn new() -> Self {
        Self::default()
    }

    #[inline]
    pub(crate) fn intact(&self) -> bool {
        !self.check_tails
    }

    #[inline]
    fn node(&self, id: NodeId) -> Result<&Node> {
        self.nodes
            .get(id.0 as usize)
            .and_then(Option::as_ref)
            .ok_or(Error::StaleZoneSet(id.0))
    }

    fn node_mut(&mut self, id: NodeId) -> Result<&mut Node> {
        self.nodes
            .get_mut(id.0 as usize)
            .and_then(Option::as_mut)
            .ok_or(Error::StaleZoneSet(id.0))
    }

    /// Native iteration order of a set (head first, final leaf last).
    pub fn entries(&self, set: Option<SetRef>) -> Result<Vec<Entry>> {
        let mut out = Vec::new();
        let mut cur = set;
        while let Some(s) = cur {
            match s {
                SetRef::Leaf(e) => {
                    out.push(e);
                    cur = None;
                }
                SetRef::Node(id) => {
                    let n = self.node(id)?;
                    out.push(n.head());
                    cur = Some(n.tail());
                }
            }
        }
        Ok(out)
    }

    /// As long as each live union holds a reference to its immutable tail,
    /// checking the root also validates all descendants. A malformed release
    /// falls back to checking the full chain before exposing any entry.
    #[inline]
    pub fn iter(&self, set: Option<SetRef>) -> Result<SetIter<'_>> {
        if let Some(SetRef::Node(id)) = set {
            let root = self.node(id)?;
            if self.check_tails {
                let mut tail = root.tail();
                while let SetRef::Node(next) = tail {
                    tail = self.node(next)?.tail();
                }
            }
        }
        Ok(SetIter { pool: self, cur: set })
    }

    /// Native order restricted to matching entries. All skipped leaves
    /// would fail the mask test before any actor read or world callback.
    #[inline]
    pub(crate) fn iter_masked(&self, set: SetRef, mask: u16) -> Result<impl Iterator<Item = Entry> + '_> {
        let mut iter = self.iter(Some(set))?;
        Ok(std::iter::from_fn(move || {
            if self.check_tails {
                return iter.find(|e| e.flags & mask != 0);
            }
            loop {
                let entry = match iter.cur? {
                    SetRef::Leaf(e) => {
                        iter.cur = None;
                        e
                    }
                    SetRef::Node(id) => {
                        let node = self.nodes[id.0 as usize].as_ref().expect("checked by ZonePool::iter");
                        if node.all_flags & mask == 0 {
                            iter.cur = None;
                            return None;
                        }
                        iter.cur = Some(node.masked_tail(mask));
                        node.head()
                    }
                };
                if entry.flags & mask != 0 {
                    return Some(entry);
                }
            }
        }))
    }

    /// True if any entry in this set has a flag selected by `mask`.
    #[inline]
    pub fn has_any_flags(&self, set: SetRef, mask: u16) -> Result<bool> {
        if self.check_tails {
            return Ok(self.iter(Some(set))?.any(|e| e.flags & mask != 0));
        }
        let flags = match set {
            SetRef::Leaf(e) => e.flags,
            SetRef::Node(id) => self.node(id)?.all_flags,
        };
        Ok(flags & mask != 0)
    }

    /// A clear bit proves absence; a hit still compares the original keys.
    #[inline]
    pub(crate) fn contains_flags(&self, mut set: SetRef, actor: ActorKey, mask: u16) -> Result<bool> {
        let matches = |e: Entry| e.actor == actor && e.flags & mask != 0;
        if self.check_tails {
            return Ok(self.iter(Some(set))?.any(matches));
        }
        let bit = actor_bit(actor);
        loop {
            match set {
                SetRef::Leaf(e) => return Ok(matches(e)),
                SetRef::Node(id) => {
                    let node = self.node(id)?;
                    if node.actors & bit == 0 || node.all_flags & mask == 0 {
                        return Ok(false);
                    }
                    if matches(node.head()) {
                        return Ok(true);
                    }
                    set = node.masked_tail(mask);
                }
            }
        }
    }

    /// Cache only the first shared suffix worth searching. The prefix is
    /// private to this tile and other callers may still query concurrently
    /// through contains_flags. Never cache errors or borrow a node reference.
    #[inline]
    pub(crate) fn contains_during_solve(&mut self, mut set: SetRef, actor: ActorKey, mask: u16) -> Result<bool> {
        if self.check_tails {
            return self.contains_flags(set, actor, mask);
        }
        let bit = actor_bit(actor);
        while let SetRef::Node(id) = set {
            let node = self.node(id)?;
            if node.actors & bit == 0 || node.all_flags & mask == 0 {
                return Ok(false);
            }
            if node.head_actor == actor && node.head_flags & mask != 0 {
                return Ok(true);
            }
            set = node.masked_tail(mask);
            if node.refs > 1 && node.len >= 4 {
                let generation = node.generation;
                let slot = id.0 as usize % MEMBERSHIP_SLOTS;
                if let Some(Some(hit)) = self.membership.get(slot)
                    && hit.id == id && hit.generation == generation
                    && hit.actor == actor && hit.mask == mask
                {
                    return Ok(hit.present);
                }
                let present = self.contains_flags(set, actor, mask)?;
                if self.membership.is_empty() {
                    self.membership.resize(MEMBERSHIP_SLOTS, None);
                }
                self.membership[slot] = Some(Membership { id, generation, actor, mask, present });
                return Ok(present);
            }
        }
        let SetRef::Leaf(e) = set else { unreachable!() };
        Ok(e.actor == actor && e.flags & mask != 0)
    }

    /// Set length (virtual `+0x10`: leaf `0x4F0500` = 1, union `0x5160B0` = +0x1C).
    pub fn len(&self, set: SetRef) -> Result<u32> {
        Ok(match set {
            SetRef::Leaf(_) => 1,
            SetRef::Node(id) => self.node(id)?.len,
        })
    }

    /// Tail (`+8`) of a union node; a leaf has none.
    pub fn tail(&self, set: SetRef) -> Result<SetRef> {
        match set {
            SetRef::Leaf(e) => Err(Error::StaleLeaf(e.actor, e.flags)),
            SetRef::Node(id) => Ok(self.node(id)?.tail()),
        }
    }

    pub fn refs(&self, set: SetRef) -> Result<u32> {
        match set {
            SetRef::Leaf(e) => self.leaves.get(&e).copied().ok_or(Error::StaleLeaf(e.actor, e.flags)),
            SetRef::Node(id) => Ok(self.node(id)?.refs),
        }
    }

    /// `0x516360`: intern a leaf; `None` for flags 0 (the native returns null
    /// without allocating).
    fn leaf(&mut self, actor: ActorKey, flags: u16) -> Option<SetRef> {
        if flags == 0 {
            return None;
        }
        let e = Entry { actor, flags };
        self.leaves.entry(e).or_insert(0);
        Some(SetRef::Leaf(e))
    }

    fn incref(
        nodes: &mut [Option<Node>],
        leaves: &mut HashMap<Entry, u32, FxBuild>,
        check_tails: &mut bool,
        s: SetRef,
        parent: bool,
    ) -> Result<()> {
        match s {
            SetRef::Leaf(e) => {
                let r = leaves.get_mut(&e).ok_or(Error::StaleLeaf(e.actor, e.flags))?;
                *r = r.wrapping_add(1);
            }
            SetRef::Node(id) => {
                let n = nodes.get_mut(id.0 as usize).and_then(Option::as_mut).ok_or(Error::StaleZoneSet(id.0))?;
                n.refs = n.refs.wrapping_add(1);
                n.parents = n.parents.wrapping_add(u32::from(parent));
                if n.refs == 0 {
                    *check_tails = true;
                }
            }
        }
        Ok(())
    }

    #[inline]
    fn release_leaf(&mut self, e: Entry) -> Result<()> {
        use std::collections::hash_map::Entry as Slot;
        let Slot::Occupied(mut slot) = self.leaves.entry(e) else {
            return Err(Error::StaleLeaf(e.actor, e.flags));
        };
        let refs = slot.get().wrapping_sub(1);
        if refs == 0 {
            // 0x516340 -> 0x516160: remove from the leaf table.
            slot.remove();
        } else {
            *slot.get_mut() = refs;
        }
        Ok(())
    }

    /// Native decrement-and-destroy. Walk the released tail iteratively,
    /// stopping at the first shared node. Each head still goes first.
    fn decref(&mut self, mut s: SetRef) -> Result<()> {
        let mut parent = false;
        while let SetRef::Node(id) = s {
            let n = self.node_mut(id)?;
            n.refs = n.refs.wrapping_sub(1);
            n.parents = n.parents.wrapping_sub(u32::from(parent));
            if n.refs != 0 {
                return Ok(());
            }
            // 0x516270 -> 0x5160D0: unlink, release head (+0xC), then tail (+8).
            let n = self.nodes[id.0 as usize].take().ok_or(Error::StaleZoneSet(id.0))?;
            if n.parents != 0 {
                self.check_tails = true;
                // A malformed borrowed release orphaned a live
                // parent. Keep its key even after ID recycling.
                if let Some(parent) = n.direct_parent {
                    let head = self.node(parent)?.head();
                    self.by_pair.insert(Pair::new(s, head), parent);
                }
            }
            let tail = n.tail();
            if let SetRef::Node(child) = tail
                && let Some(Some(link)) = self.nodes.get_mut(child.0 as usize)
                && link.direct_parent == Some(id)
            {
                link.direct_parent = None;
            } else {
                self.by_pair.remove(&Pair::new(tail, n.head()));
            }
            let generation = n.generation.wrapping_add(1);
            if generation == 0 {
                self.edits.clear();
                self.membership.clear();
            }
            self.free.push((id, generation));
            self.release_leaf(n.head())?;
            s = tail;
            parent = true;
        }
        let SetRef::Leaf(e) = s else { unreachable!() };
        self.release_leaf(e)
    }

    /// `0x5161C0(tail, head)`: interned union node (see module doc).
    fn cons(&mut self, tail: SetRef, head: Entry) -> Result<SetRef> {
        use std::collections::hash_map::Entry as Slot;
        // The first incoming link of a union tail is indexed directly.
        // Extra parents use the global table, as do all leaf pairs whose
        // structural equality also accepts the reversed order.
        let mut direct_child = None;
        if let SetRef::Node(id) = tail
            && let Some(Some(child)) = self.nodes.get(id.0 as usize)
        {
            if let Some(parent) = child.direct_parent {
                if self.node(parent)?.head() == head {
                    return Ok(SetRef::Node(parent));
                }
            } else if child.parents == 0 && !self.check_tails {
                direct_child = Some(id);
            }
        }
        let vacant = if direct_child.is_none() {
            match self.by_pair.entry(Pair::new(tail, head)) {
                Slot::Occupied(slot) => return Ok(SetRef::Node(*slot.get())),
                Slot::Vacant(slot) => Some(slot),
            }
        } else {
            None
        };
        let (len, actors, flags, next_non_sight, next_supply) = match tail {
            SetRef::Leaf(e) => (1, actor_bit(e.actor), e.flags, NodeId(0), NodeId(0)),
            SetRef::Node(id) => {
                let child = self.nodes.get(id.0 as usize).and_then(Option::as_ref).ok_or(Error::StaleZoneSet(id.0))?;
                let (next, supply) = if matches!(child.tail, Tail::Node(_)) {
                    (
                        if child.head_flags & !SIGHT == 0 { child.next_non_sight } else { id },
                        if child.head_flags & SUPPLY == 0 { child.next_supply } else { id },
                    )
                } else {
                    (id, id)
                };
                (child.len, child.actors, child.all_flags, next, supply)
            }
        };
        let slot = self.free.pop();
        let node = Node {
            tail: tail.into(), head_actor: head.actor, head_flags: head.flags, all_flags: flags | head.flags,
            refs: 0, parents: 0, direct_parent: None,
            len: len.wrapping_add(1), actors: actors | actor_bit(head.actor),
            next_non_sight, next_supply, generation: slot.map_or(0, |(_, generation)| generation),
        };
        let id = match slot {
            Some((id, _)) => {
                self.nodes[id.0 as usize] = Some(node);
                id
            }
            None => {
                self.nodes.push(Some(node));
                NodeId((self.nodes.len() - 1) as u32)
            }
        };
        // 0x515FF0 constructor: tail +8 first, then head +0xC.
        Self::incref(&mut self.nodes, &mut self.leaves, &mut self.check_tails, tail, true)?;
        Self::incref(&mut self.nodes, &mut self.leaves, &mut self.check_tails, SetRef::Leaf(head), true)?;
        if let Some(slot) = vacant {
            slot.insert(id);
        } else if let Some(child) = direct_child {
            self.nodes[child.0 as usize].as_mut().expect("live tail").direct_parent = Some(id);
        }
        Ok(SetRef::Node(id))
    }

    #[inline]
    fn cached_edit(&self, id: NodeId, source: &Node, edit: Edit) -> Option<SetRef> {
        // A shared suffix may be down to its last reference by this point.
        if source.len < 4 || self.check_tails {
            return None;
        }
        let hit = self.edits.get(id.0 as usize % CACHE_SLOTS)?.as_ref()?;
        if hit.source != id || hit.source_generation != source.generation || hit.edit != edit {
            return None;
        }
        let result = self.nodes[hit.result.0 as usize].as_ref()?;
        (result.generation == hit.result_generation).then_some(SetRef::Node(hit.result))
    }

    #[inline]
    fn remember_edit(&mut self, id: NodeId, edit: Edit, new: SetRef) {
        let Some(source) = &self.nodes[id.0 as usize] else { return };
        if source.refs < 2 || source.len < 4 || self.check_tails {
            return;
        }
        let SetRef::Node(result) = new else { return };
        let Some(target) = &self.nodes[result.0 as usize] else { return };
        if self.edits.is_empty() {
            self.edits.resize(CACHE_SLOTS, None);
        }
        self.edits[id.0 as usize % CACHE_SLOTS] = Some(CachedEdit {
            source: id, source_generation: source.generation, edit,
            result, result_generation: target.generation,
        });
    }

    fn prepend(&mut self, set: SetRef, actor: ActorKey, flags: u16) -> Result<SetRef> {
        let leaf = self.leaf(actor, flags).ok_or(Error::NativeNullLeaf)?;
        let SetRef::Leaf(l) = leaf else { unreachable!() };
        self.cons(set, l)
    }

    /// Set virtual `+0x48` (leaf `0x516410`, union `0x516480`): add `flags` to
    /// `actor`'s entry (OR) in place, or prepend a new entry. A new actor with
    /// flags 0 dereferences the null leaf `0x516360` returns
    /// ([`Error::NativeNullLeaf`]).
    pub fn add(&mut self, set: SetRef, actor: ActorKey, flags: u16) -> Result<Option<SetRef>> {
        match set {
            SetRef::Leaf(e) if e.actor == actor => Ok(self.leaf(actor, e.flags | flags)),
            SetRef::Leaf(_) => self.prepend(set, actor, flags).map(Some),
            SetRef::Node(start) => {
                if !self.check_tails && self.node(start)?.actors & actor_bit(actor) == 0 {
                    return self.prepend(set, actor, flags).map(Some);
                }
                self.edit_union(start, Edit { actor, flags, remove: false }).map(Some)
            }
        }
    }

    /// Set virtual `+0x4C` (leaf `0x516460`, union `0x516560`): XOR `flags` out
    /// of `actor`'s entry; an entry whose flags equal `flags` is removed.
    /// The leaf version does not compare the actor: it yields
    /// `(actor, leaf.flags ^ flags)`. The union version walks into the final
    /// leaf when no entry has `actor` (memory corruption in the original):
    /// [`Error::NativeAbsentActor`].
    pub fn remove(&mut self, set: SetRef, actor: ActorKey, flags: u16) -> Result<Option<SetRef>> {
        match set {
            SetRef::Leaf(e) => Ok(self.leaf(actor, e.flags ^ flags)),
            SetRef::Node(start) => self.edit_union(start, Edit { actor, flags, remove: true }).map(Some),
        }
    }

    /// Only edits to an existing actor distribute over shared tails. On a
    /// miss, the new actor must be prepended to the original root.
    fn edit_union(&mut self, start: NodeId, edit: Edit) -> Result<SetRef> {
        let Edit { actor, flags, remove } = edit;
        let changed = |old| if remove { old ^ flags } else { old | flags };
        self.prefix.clear();
        let mut id = start;
        let bit = actor_bit(actor);
        let mut new = loop {
            let node = self.node(id)?;
            // A bloom collision at the root need not force a walk to the
            // final pair. Once the remaining suffix cannot contain this
            // actor, a new head belongs on the original root.
            if !self.check_tails && node.actors & bit == 0 {
                if remove {
                    return Err(Error::NativeAbsentActor);
                }
                return self.prepend(SetRef::Node(start), actor, flags);
            }
            if let Some(hit) = self.cached_edit(id, node, edit) {
                break hit;
            }
            let (head, tail) = (node.head(), node.tail());
            if head.actor == actor {
                if remove && head.flags == flags {
                    break tail;
                }
                let leaf = self.leaf(actor, changed(head.flags)).ok_or(Error::NativeNullLeaf)?;
                let SetRef::Leaf(l) = leaf else { unreachable!() };
                if l == head && !self.check_tails {
                    return Ok(SetRef::Node(start));
                }
                break self.cons(tail, l)?;
            }
            match tail {
                SetRef::Node(next) => {
                    self.prefix.push(id);
                    id = next;
                }
                SetRef::Leaf(t) if t.actor == actor => {
                    if remove && t.flags == flags {
                        break SetRef::Leaf(head);
                    }
                    let leaf = self.leaf(actor, changed(t.flags)).ok_or(Error::NativeNullLeaf)?;
                    if leaf == tail && !self.check_tails {
                        return Ok(SetRef::Node(start));
                    }
                    break self.cons(leaf, head)?;
                }
                SetRef::Leaf(_) if remove => return Err(Error::NativeAbsentActor),
                SetRef::Leaf(_) => return self.prepend(SetRef::Node(start), actor, flags),
            }
        };
        // 0x516290: re-cons the walked prefix, nearest head first. No old
        // references are released until replace(), so all prefix IDs live.
        while let Some(parent) = self.prefix.pop() {
            self.remember_edit(id, edit, new);
            new = self.cons(new, self.node(parent)?.head())?;
            id = parent;
        }
        self.remember_edit(id, edit, new);
        Ok(new)
    }

    /// Tile reference update of `0x54FA10`/`0x54FA80`: when the new set differs,
    /// increment it first, then release the old one.
    pub fn replace(&mut self, slot: &mut Option<SetRef>, new: Option<SetRef>) -> Result<()> {
        if *slot != new {
            if let Some(n) = new {
                Self::incref(&mut self.nodes, &mut self.leaves, &mut self.check_tails, n, false)?;
            }
            if let Some(o) = *slot {
                self.decref(o)?;
            }
            *slot = new;
        }
        Ok(())
    }

    /// `0x54FA10` set part: `tile.set ? set.+0x48(actor, flags) :
    /// 0x516360(actor, flags)`, then the reference update.
    pub fn tile_add(&mut self, slot: &mut Option<SetRef>, actor: ActorKey, flags: u16) -> Result<()> {
        let Some(s) = *slot else {
            // Intern and acquire the first tile reference in one lookup.
            if flags != 0 {
                let entry = Entry { actor, flags };
                let refs = self.leaves.entry(entry).or_insert(0);
                *refs = refs.wrapping_add(1);
                *slot = Some(SetRef::Leaf(entry));
            }
            return Ok(());
        };
        let new = self.add(s, actor, flags)?;
        self.replace(slot, new)
    }

    /// `0x54FA80` set part: `tile.set.+0x4C(actor, flags)` (no null check: an
    /// empty tile dereferences null, [`Error::NativeNullSet`]).
    pub fn tile_remove(&mut self, slot: &mut Option<SetRef>, actor: ActorKey, flags: u16) -> Result<()> {
        let s = slot.ok_or(Error::NativeNullSet)?;
        let new = self.remove(s, actor, flags)?;
        self.replace(slot, new)
    }

    /// Every interned object (leaves and unions) with its entries and refs.
    /// Leaves created by `0x516360` and never referenced stay interned with 0.
    pub fn live(&self) -> Result<Vec<LiveSet>> {
        let mut out = Vec::new();
        for (e, r) in &self.leaves {
            out.push(LiveSet { entries: vec![*e], refs: *r });
        }
        for (i, n) in self.nodes.iter().enumerate() {
            if let Some(n) = n {
                out.push(LiveSet {
                    entries: self.entries(Some(SetRef::Node(NodeId(i as u32))))?,
                    refs: n.refs,
                });
            }
        }
        out.sort();
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pair_key_keeps_first_live_order_and_never_merges_longer_permutations() {
        let mut pool = ZonePool::new();
        let mut left = None;
        let mut right = None;
        let order = |pool: &ZonePool, slot| pool.iter(slot).unwrap().map(|e| e.actor).collect::<Vec<_>>();
        for id in [4, 1] {
            pool.tile_add(&mut left, id, 1).unwrap();
        }
        for id in [1, 4] {
            pool.tile_add(&mut right, id, 1).unwrap();
        }
        assert_eq!(left, right);
        assert_eq!(order(&pool, right), [1, 4]);
        pool.replace(&mut left, None).unwrap();
        pool.replace(&mut right, None).unwrap();
        for id in [1, 4, 9] {
            pool.tile_add(&mut left, id, 1).unwrap();
        }
        for id in [1, 9, 4] {
            pool.tile_add(&mut right, id, 1).unwrap();
        }
        assert_ne!(left, right);
        assert_eq!(order(&pool, left), [9, 4, 1]);
        assert_eq!(order(&pool, right), [4, 9, 1]);
        let largest = Entry { actor: u32::MAX, flags: u16::MAX };
        assert_ne!(Pair::new(SetRef::Leaf(largest), largest), Pair::new(SetRef::Node(NodeId(u32::MAX)), largest));
    }

    #[test]
    fn actor_filter_preserves_order_flags_and_refs_through_collisions_and_reuse() {
        // The slow pool always validates, never consults the filter and
        // rebuilds via the original head-to-tail walk.
        let mut fast = ZonePool::new();
        let mut slow = ZonePool { check_tails: true, ..Default::default() };
        let mut a = [None; 3];
        let mut b = a;
        let collision = (2..512).find(|&id| actor_bit(id) == actor_bit(1)).unwrap();
        let actors = [1, 2, 3, collision, 0x1000, 0x2000, u32::MAX];
        for pass in 0..4 {
            // Opposite creation orders share the first interned pair.
            for slot in [0, 1, 2] {
                for i in 0..actors.len() {
                    let actor = actors[if slot == 1 && i < 2 { 1 - i } else { i }];
                    let flag = 1 << pass;
                    fast.tile_add(&mut a[slot], actor, flag).unwrap();
                    slow.tile_add(&mut b[slot], actor, flag).unwrap();
                    assert_eq!(a, b);
                    let original = slow.entries(b[slot]).unwrap();
                    assert_eq!(fast.iter(a[slot]).unwrap().collect::<Vec<_>>(), original);
                    for key in actors {
                        for mask in [0, flag, 0x8000, u16::MAX] {
                            assert_eq!(
                                fast.contains_flags(a[slot].unwrap(), key, mask).unwrap(),
                                original.iter().any(|e| e.actor == key && e.flags & mask != 0)
                            );
                        }
                    }
                }
            }
            assert_eq!(a[0], a[1]);
            // Update head, middle and last leaf with another bit. Remove
            // them out of order so the next pass also exercises free IDs.
            for actor in [u32::MAX, collision, 1] {
                fast.tile_add(&mut a[0], actor, 0x8000).unwrap();
                slow.tile_add(&mut b[0], actor, 0x8000).unwrap();
                assert_eq!(fast.live().unwrap(), slow.live().unwrap());
                fast.tile_remove(&mut a[0], actor, 0x8000).unwrap();
                slow.tile_remove(&mut b[0], actor, 0x8000).unwrap();
            }
            for actor in actors {
                for slot in [1, 2, 0] {
                    fast.tile_remove(&mut a[slot], actor, 1 << pass).unwrap();
                    slow.tile_remove(&mut b[slot], actor, 1 << pass).unwrap();
                    assert_eq!(a, b);
                    assert_eq!(fast.live().unwrap(), slow.live().unwrap());
                }
            }
            assert!(!fast.check_tails);
            assert!(fast.live().unwrap().is_empty());
        }
    }

    #[test]
    fn sight_runs_keep_mixed_flags_and_last_leaf_visible() -> Result<()> {
        let mut pool = ZonePool::new();
        let mut tile = None;
        for actor in 1..=80 {
            let flags = match actor {
                1 => 1,
                32 => 0x50,
                39 => 0x41,
                48 => 0x100,
                64 => 0x11,
                _ => SIGHT,
            };
            pool.tile_add(&mut tile, actor, flags)?;
        }
        for flag in [0x10, 0x40] {
            let root = tile.unwrap();
            let entries = pool.entries(tile)?;
            for mask in [0, 1, 2, 4, 0x10, 0x11, 0x40, 0x100, 0x13c, 0x142, u16::MAX] {
                assert_eq!(pool.has_any_flags(root, mask)?, entries.iter().any(|e| e.flags & mask != 0));
                assert!(pool.iter_masked(root, mask)?.eq(entries.iter().copied().filter(|e| e.flags & mask != 0)));
                for actor in 1..=81 {
                    assert_eq!(pool.contains_flags(root, actor, mask)?,
                        entries.iter().any(|e| e.actor == actor && e.flags & mask != 0));
                }
            }
            pool.tile_remove(&mut tile, 32, flag)?;
        }
        Ok(())
    }

    #[test]
    fn linear_chains_only_index_the_leaf_pair_and_share_their_first_parent() -> Result<()> {
        let mut fast = ZonePool::new();
        let mut table = ZonePool { check_tails: true, ..Default::default() };
        let (mut a, mut b) = ([None; 6], [None; 6]);
        for actor in 1..=64 {
            fast.tile_add(&mut a[0], actor, 0x42)?;
            table.tile_add(&mut b[0], actor, 0x42)?;
        }
        assert_eq!(fast.by_pair.len(), 1);
        assert_eq!(table.by_pair.len(), 63);
        for index in 1..a.len() {
            let (left, right) = (a[0], b[0]);
            fast.replace(&mut a[index], left)?;
            table.replace(&mut b[index], right)?;
        }
        for pass in 0..3 {
            // Direct link, two different siblings in the table, then
            // repeated lookups of the direct and table-backed parents.
            for (i, actor) in [(1, 65), (2, 66), (3, 67), (4, 65), (5, 66)] {
                fast.tile_add(&mut a[i], actor, 1 << pass)?;
                table.tile_add(&mut b[i], actor, 1 << pass)?;
                assert_eq!(a, b);
            }
            assert_eq!(fast.by_pair.len(), 3);
            assert_eq!(a[1], a[4]);
            assert_eq!(a[2], a[5]);
            // Drop the direct link first, reuse its ID while siblings
            // still live, and check each subsequent parent contraction.
            for (i, actor) in [(1, 65), (4, 65), (3, 67), (2, 66), (5, 66)] {
                fast.tile_remove(&mut a[i], actor, 1 << pass)?;
                table.tile_remove(&mut b[i], actor, 1 << pass)?;
                if i == 4 {
                    fast.tile_add(&mut a[4], 68, 1)?;
                    table.tile_add(&mut b[4], 68, 1)?;
                    fast.tile_remove(&mut a[4], 68, 1)?;
                    table.tile_remove(&mut b[4], 68, 1)?;
                }
                assert_eq!(a, b);
                assert_eq!(fast.live()?, table.live()?);
            }
            assert_eq!(fast.by_pair.len(), 1);
        }
        for slot in &mut a {
            fast.replace(slot, None)?;
        }
        assert!(fast.by_pair.is_empty());
        assert!(fast.live()?.is_empty());
        Ok(())
    }

    #[test]
    fn shared_edits_ignore_recycled_sources_and_results() -> Result<()> {
        let mut pool = ZonePool::new();
        let mut tile = None;
        for actor in 1..=6 {
            pool.tile_add(&mut tile, actor, SIGHT)?;
        }
        let Some(SetRef::Node(id)) = tile else { unreachable!() };
        let mut second = None;
        pool.replace(&mut second, tile)?;
        let edit = Edit { actor: 6, flags: 2, remove: true };
        pool.tile_remove(&mut second, edit.actor, edit.flags)?;
        assert_eq!(pool.cached_edit(id, pool.node(id)?, edit), second);
        // Only the head changed. Free that result and put an unrelated
        // pair into its slot. Neither root has been retained by the cache.
        let old = second;
        pool.replace(&mut second, None)?;
        pool.tile_add(&mut second, 7, SIGHT)?;
        pool.tile_add(&mut second, 8, SIGHT)?;
        assert_eq!(second, old);
        assert_eq!(pool.cached_edit(id, pool.node(id)?, edit), None);
        let mut third = None;
        pool.replace(&mut third, tile)?;
        pool.tile_remove(&mut third, edit.actor, edit.flags)?;
        assert_eq!(pool.cached_edit(id, pool.node(id)?, edit), third);
        // The changed list keeps the original tail alive, so the next
        // allocation will reuse just the original root.
        let tail = pool.tail(third.unwrap())?;
        pool.replace(&mut tile, Some(tail))?;
        pool.tile_add(&mut tile, 9, SIGHT)?;
        assert_eq!(tile, Some(SetRef::Node(id)));
        assert_eq!(pool.cached_edit(id, pool.node(id)?, edit), None);
        assert_eq!(pool.tile_remove(&mut tile, 6, 2), Err(Error::NativeAbsentActor));
        for slot in [&mut tile, &mut second, &mut third] {
            pool.replace(slot, None)?;
        }
        assert!(pool.live()?.is_empty());
        Ok(())
    }

    #[test]
    fn flood_membership_reuses_only_a_live_matching_suffix() -> Result<()> {
        let mut pool = ZonePool::new();
        let mut shared = None;
        for actor in 1..=12 {
            pool.tile_add(&mut shared, actor, if actor == 1 { 0x10 } else { 1 })?;
        }
        let Some(SetRef::Node(id)) = shared else { unreachable!() };
        let mut separate = None;
        pool.replace(&mut separate, shared)?;
        pool.tile_add(&mut separate, 15, SIGHT)?;
        assert!(pool.contains_during_solve(separate.unwrap(), 1, 0x10)?);
        let cached = pool.membership[id.0 as usize % MEMBERSHIP_SLOTS].unwrap();
        assert_eq!(cached.id, id);
        assert!(cached.present);
        for actor in [1, 2, 12, 15] {
            for mask in [1, 0x10, SIGHT, u16::MAX] {
                for set in [shared.unwrap(), separate.unwrap()] {
                    let expected = pool.iter(Some(set))?.any(|e| e.actor == actor && e.flags & mask != 0);
                    assert_eq!(pool.contains_during_solve(set, actor, mask)?, expected);
                }
            }
        }
        assert!(pool.contains_during_solve(shared.unwrap(), 1, 0x10)?);
        pool.replace(&mut separate, None)?;
        pool.replace(&mut shared, None)?;
        // Same slot, actor and query mask. Another actor now owns control.
        for actor in 1..=12 {
            pool.tile_add(&mut shared, actor, if actor == 2 { 0x10 } else { 1 })?;
        }
        assert_eq!(shared, Some(SetRef::Node(id)));
        pool.replace(&mut separate, shared)?;
        assert!(!pool.contains_during_solve(shared.unwrap(), 1, 0x10)?);
        assert!(pool.contains_during_solve(shared.unwrap(), 2, 0x10)?);
        Ok(())
    }

    #[test]
    fn repeated_flags_and_empty_tile_updates_keep_reference_counts() -> Result<()> {
        let mut pool = ZonePool::new();
        let mut tile = None;
        pool.tile_add(&mut tile, 1, 0)?;
        assert_eq!(tile, None);
        for actor in 1..=128 {
            pool.tile_add(&mut tile, actor, SIGHT)?;
        }
        let original = pool.live()?;
        for actor in [1, 64, 128] {
            pool.tile_add(&mut tile, actor, 2)?;
            pool.tile_remove(&mut tile, actor, 0)?;
        }
        assert_eq!(pool.live()?, original);
        pool.replace(&mut tile, None)?;
        assert!(pool.live()?.is_empty());
        Ok(())
    }

    #[test]
    fn malformed_release_keeps_stale_tail_errors_before_any_match() {
        let mut pool = ZonePool::new();
        let mut slot = None;
        for actor in 1..=3 {
            pool.tile_add(&mut slot, actor, 1).unwrap();
        }
        let root = slot.unwrap();
        let tail = pool.tail(root).unwrap();
        let SetRef::Node(NodeId(id)) = tail else { panic!("expected a union") };
        // The tail is a borrowed child, not an additional tile reference.
        pool.replace(&mut Some(tail), None).unwrap();
        assert_eq!(pool.iter(slot).err(), Some(Error::StaleZoneSet(id)));
        assert_eq!(pool.contains_flags(root, 3, 1), Err(Error::StaleZoneSet(id)));
        assert_eq!(pool.contains_during_solve(root, 3, 1), Err(Error::StaleZoneSet(id)));
        assert_eq!(pool.contains_flags(root, 12, 1), Err(Error::StaleZoneSet(id)));
        assert_eq!(pool.has_any_flags(root, 0), Err(Error::StaleZoneSet(id)));
        assert_eq!(pool.iter_masked(root, 0).err(), Some(Error::StaleZoneSet(id)));
        assert_eq!(pool.add(root, 12, 1), Err(Error::StaleZoneSet(id)));
    }
}
