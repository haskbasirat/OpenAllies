//! Native periodic and deferred world queues (50B330/50B020).
//!
//! One owner commits queue mutations. Host callbacks are required; these queues
//! do not infer actor behavior, world time, wall time, or parallel execution.
//! The native skip on every thousandth deferred event and periodic removal
//! cursor behavior are intentional. Errors can follow committed effects.

use aa_numeric::{Fast as Binary, Precision};
use aa_simulation::NativeRng;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

pub type Owner = u64;
mod nodes;
use nodes::{Nodes, Slot};
pub mod restoration;
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Numeric(#[from] aa_numeric::Error),
    #[error("queue bucket count must be within the positive signed native domain")]
    BucketCount,
    #[error("unknown queue or queue kind")]
    QueueKind,
    #[error("queue allocation failed")]
    Allocation,
    #[error("event identity exhausted")]
    Identity,
    #[error("nested queue dispatch is outside the proven ownership contract")]
    NestedDispatch,
    #[error("invalid event cursor")]
    InvalidCursor,
    #[error("world step must be finite and positive")]
    Step,
    #[error("required queue callback failed: {0}")]
    Callback(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventId(u64);
impl EventId {
    /// Portable node identity; never a native pointer or saved Updatable ID.
    pub fn raw(self) -> u64 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Clock {
    pub begin_bits: u32,
    pub end_bits: u32,
    pub step_bits: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Periodic,
    Deferred,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Delivery {
    pub queue: u8,
    pub owner: Owner,
    pub data: u32,
    pub elapsed_bits: Option<u32>,
}

pub trait Callbacks {
    fn deliver(&mut self, queues: &mut Queues, event: Delivery) -> Result<()>;
}

/// One queue update in progress ([`Queues::begin_update`]).
#[derive(Debug)]
pub struct Dispatch {
    id: u8,
    kind: Kind,
    elapsed_bits: Option<u32>,
    /// Deferred deliveries of this update (the thousandth is skipped).
    count: u32,
    /// A delivery was handed out: the next step first applies the native
    /// post-callback advance.
    delivered: bool,
}

/// One event, doubly linked in its bucket like the native entries (50ABC0 /
/// 50B250 unlink in constant time): `next` is the delivery order, `prev`
/// only serves the unlink.
#[derive(Clone, Copy, Debug)]
struct Node {
    id: EventId,
    queue: u8,
    bucket: usize,
    owner: Owner,
    data: u32,
    next: Option<Slot>,
    prev: Option<Slot>,
}

#[derive(Clone, Debug)]
struct Queue {
    kind: Kind,
    current: usize,
    buckets: Vec<Option<Slot>>,
    last_end_bits: u32,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueSnapshot {
    pub id: u8,
    pub kind: Kind,
    pub current: usize,
    pub last_end_bits: u32,
    pub buckets: Vec<Vec<(Owner, u32)>>,
}

/// Most probes ask whether a component is scheduled at all. For the
/// game's packed keys, one word covers all 32 components of an object.
/// Larger object IDs and arbitrary host keys use the ordinary owner map.
#[derive(Default)]
struct Presence([Vec<u32>; 16]);

impl Presence {
    #[inline]
    fn address(owner: Owner) -> Option<(usize, usize, u32)> {
        // Only use this index if every bit of the key is represented.
        if owner & !0x0f1f_0000_0000_ffff != 0 {
            return None;
        }
        let kind = (owner >> 56) as usize;
        let object = owner as u16 as usize;
        let bit = 1u32 << ((owner >> 48) & 31);
        Some((kind, object, bit))
    }

    #[inline]
    fn contains(&self, owner: Owner) -> Option<bool> {
        let (kind, object, bit) = Self::address(owner)?;
        Some(self.0[kind].get(object).is_some_and(|word| word & bit != 0))
    }

    fn mark(&mut self, owner: Owner) {
        if let Some((kind, object, bit)) = Self::address(owner) {
            let words = &mut self.0[kind];
            if object >= words.len() {
                words.resize(object + 1, 0);
            }
            words[object] |= bit;
        }
    }

    fn clear(&mut self, owner: Owner) {
        if let Some((kind, object, bit)) = Self::address(owner) {
            self.0[kind][object] &= !bit;
        }
    }
}

/// Shared cancellation/current-node state matches the world's single +228
/// cursor. Numeric precision and both clocks are supplied explicitly.
pub struct Queues {
    queues: BTreeMap<u8, Queue>,
    // Indexes only. Dispatch traverses the bucket links, cancellation
    // walks the owner's newest-first vector and snapshots still visit
    // queues in sorted order. Never iterate these maps to make decisions.
    nodes: Nodes,
    owners: HashMap<Owner, Vec<Slot>>,
    presence: Presence,
    spare_owner_lists: Vec<Vec<Slot>>,
    next_id: u64,
    cursor: Option<Slot>,
    // Periodic callbacks may visit a lot of world state and evict the
    // current node. Save the successor while the node is already in hand.
    successor: Option<Slot>,
    dispatching: bool,
    pub clock: Clock,
    pub precision: Precision,
}

fn number(bits: u32) -> Result<Binary> {
    Ok(Binary::from_f32_bits(bits)?)
}

const STOCK_STEP: f32 = 0.0625;
const EPSILON: f32 = f32::from_bits(0x38d1_b717);

/// 4F0720: divide at incoming precision, spill to f64, ceil, signed conversion.
/// Finite f32 operands keep this quotient within normal f64 exponent bounds.
pub fn period_ticks(period_bits: u32, step_bits: u32, pc: Precision) -> Result<i32> {
    let step = number(step_bits)?;
    if step.is_zero() || step.is_negative_nonzero() {
        return Err(Error::Step);
    }
    let quotient = number(period_bits)?
        .div(&step, pc)?
        .mul(&Binary::from_i32(1), Precision::Double53)?;
    let integer = quotient.truncate_i32()?;
    if quotient.compare(&Binary::from_i32(integer)).is_gt() {
        integer.checked_add(1).ok_or(Error::BucketCount)
    } else {
        Ok(integer)
    }
}

impl Queues {
    pub fn new(clock: Clock, precision: Precision) -> Result<Self> {
        period_ticks(0, clock.step_bits, precision)?;
        number(clock.begin_bits)?;
        number(clock.end_bits)?;
        Ok(Self {
            queues: BTreeMap::new(),
            nodes: Nodes::default(),
            owners: HashMap::new(),
            presence: Presence::default(),
            spare_owner_lists: Vec::new(),
            next_id: 1,
            cursor: None,
            successor: None,
            dispatching: false,
            clock,
            precision,
        })
    }

    /// Caller-proven initialization count. The stock queue periods are supplied
    /// by world initialization, not hard-coded into this container.
    pub fn initialize(&mut self, id: u8, kind: Kind, count: i32) -> Result<()> {
        if count <= 0 || self.queues.contains_key(&id) {
            return Err(Error::BucketCount);
        }
        let mut buckets = Vec::new();
        buckets
            .try_reserve_exact(count as usize)
            .map_err(|_| Error::Allocation)?;
        buckets.resize(count as usize, None);
        self.queues.insert(
            id,
            Queue {
                kind,
                current: 0,
                buckets,
                last_end_bits: 0,
            },
        );
        Ok(())
    }

    /// Native periodic insertion50B2C0 consumes exactly one world RNG result,
    /// chooses its remainder bucket, and inserts at that bucket and owner's head.
    /// Actor availability predicates are caller-owned and precede this call.
    pub fn add_periodic(
        &mut self,
        id: u8,
        owner: Owner,
        data: u32,
        rng: &mut NativeRng,
    ) -> Result<EventId> {
        let q = self.queues.get(&id).ok_or(Error::QueueKind)?;
        if q.kind != Kind::Periodic {
            return Err(Error::QueueKind);
        }
        let bucket = rng.next_u32() as usize % q.buckets.len();
        self.insert(id, bucket, owner, data)
    }

    /// Native relative scheduling50AF10: a positive delay below (dt-epsilon)
    /// is raised to that value before adding the stored world begin time.
    pub fn add_after(
        &mut self,
        id: u8,
        owner: Owner,
        data: u32,
        delay_bits: u32,
    ) -> Result<EventId> {
        let when = self.deadline(delay_bits)?;
        self.add_at(id, owner, data, when)
    }

    #[inline]
    fn stock_clock(&self) -> bool {
        self.precision == Precision::Double53 && self.clock.step_bits == STOCK_STEP.to_bits()
    }

    fn deadline(&self, delay_bits: u32) -> Result<u32> {
        if self.stock_clock() {
            // All sums of finite f32 inputs fit the binary64 exponent range.
            // Keep both native stores: first the clamped delay, then the
            // absolute time. A nonfinite result takes the checked path.
            let mut delay = f32::from_bits(delay_bits) as f64;
            const MIN: f64 = STOCK_STEP as f64 - EPSILON as f64;
            if delay > 0.0 && delay < MIN {
                delay = (MIN as f32) as f64;
            }
            let when = (f32::from_bits(self.clock.begin_bits) as f64 + delay) as f32;
            if when.is_finite() {
                return Ok(when.to_bits());
            }
        }
        self.checked_deadline(delay_bits)
    }

    fn checked_deadline(&self, delay_bits: u32) -> Result<u32> {
        let mut delay = number(delay_bits)?;
        if delay.compare(&Binary::from_i32(0)).is_gt() {
            let minimum =
                number(self.clock.step_bits)?.sub(&number(EPSILON.to_bits())?, self.precision)?;
            if delay.compare(&minimum).is_lt() {
                delay = number(minimum.store_f32()?)?;
            }
        }
        Ok(number(self.clock.begin_bits)?
            .add(&delay, self.precision)?
            .store_f32()?)
    }

    /// Native absolute scheduling50BA50. It uses max(world.begin, queue.last_end),
    /// subtracts epsilon, stores f32, caps delays above ten seconds, then ceil/dt.
    /// The ten-second behavior is an original scheduling rule, not a storage cap.
    pub fn add_at(&mut self, id: u8, owner: Owner, data: u32, when_bits: u32) -> Result<EventId> {
        let q = self.queues.get(&id).ok_or(Error::QueueKind)?;
        if q.kind != Kind::Deferred {
            return Err(Error::QueueKind);
        }
        let offset = self.deferred_offset(q.last_end_bits, when_bits)?;
        let mut bucket = q.current + offset;
        let mut count = q.buckets.len();
        if offset >= count {
            count = self.grow_deferred(id, offset)?;
        }
        // The ring now has more than offset buckets, so it can wrap at most once.
        if bucket >= count {
            bucket -= count;
        }
        self.insert(id, bucket, owner, data)
    }

    fn deferred_offset(&self, last_end_bits: u32, when_bits: u32) -> Result<usize> {
        if self.stock_clock() {
            let begin = f32::from_bits(self.clock.begin_bits);
            let last = f32::from_bits(last_end_bits);
            if begin.is_finite() && last.is_finite() {
                // PC53 rounds both subtractions as f64. Spill to f32 before
                // the cap. Dividing the stored value by 1/16 is exact.
                let origin = if last > begin { last } else { begin };
                let relative =
                    (f32::from_bits(when_bits) as f64 - origin as f64 - EPSILON as f64) as f32;
                if relative.is_finite() {
                    let ticks = relative.min(10.0) as f64 * 16.0;
                    if ticks >= i32::MIN as f64 {
                        return Ok(ticks.ceil().max(0.0) as usize);
                    }
                }
            }
        }
        self.checked_offset(last_end_bits, when_bits)
    }

    fn checked_offset(&self, last_end_bits: u32, when_bits: u32) -> Result<usize> {
        let begin = number(self.clock.begin_bits)?;
        let last = number(last_end_bits)?;
        let origin = if last.compare(&begin).is_gt() {
            last
        } else {
            begin
        };
        let relative_bits = number(when_bits)?
            .sub(&origin, self.precision)?
            .sub(&number(EPSILON.to_bits())?, self.precision)?
            .store_f32()?;
        let relative_bits = if number(relative_bits)?
            .compare(&number(10.0_f32.to_bits())?)
            .is_gt()
        {
            10.0_f32.to_bits()
        } else {
            relative_bits
        };
        Ok(period_ticks(relative_bits, self.clock.step_bits, self.precision)?.max(0) as usize)
    }

    fn grow_deferred(&mut self, id: u8, offset: usize) -> Result<usize> {
        let q = self.queues.get_mut(&id).ok_or(Error::QueueKind)?;
        let old = q.buckets.len();
        debug_assert!(offset >= old);
        let count = offset
            .checked_add(1)
            .filter(|n| *n <= i32::MAX as usize)
            .ok_or(Error::BucketCount)?;
        let mut grown = Vec::new();
        grown
            .try_reserve_exact(count)
            .map_err(|_| Error::Allocation)?;
        grown.resize(count, None);
        //50B710 keeps the current index, relocates wrapped heads after the old
        //end, then fills the newly inserted gap. Relative timing is preserved.
        for (index, head) in q.buckets.iter().copied().enumerate() {
            let target = (q.current + (index + old - q.current) % old) % count;
            grown[target] = head;
            if target == index {
                continue;
            }
            let mut cursor = head;
            while let Some(node) = cursor {
                let value = self.nodes.get_mut(node).ok_or(Error::InvalidCursor)?;
                value.bucket = target;
                cursor = value.next;
            }
        }
        q.buckets = grown;
        Ok(count)
    }

    fn insert(&mut self, id: u8, bucket: usize, owner: Owner, data: u32) -> Result<EventId> {
        self.link(id, bucket, owner, data, None)
            .map(|(event, _)| event)
    }

    // Ordinary registrations prepend to the bucket. Restoration passes the
    // previous file entry to append in file order. Both prepend to the owner.
    fn link(
        &mut self,
        id: u8,
        bucket: usize,
        owner: Owner,
        data: u32,
        tail: Option<Slot>,
    ) -> Result<(EventId, Slot)> {
        let next_id = self.next_id.checked_add(1).ok_or(Error::Identity)?;
        let owners = self
            .owners
            .entry(owner)
            .or_insert_with(|| self.spare_owner_lists.pop().unwrap_or_default());
        owners.try_reserve(1).map_err(|_| Error::Allocation)?;
        let q = self.queues.get_mut(&id).ok_or(Error::QueueKind)?;
        let event = EventId(self.next_id);
        let next = if tail.is_some() {
            None
        } else {
            q.buckets[bucket]
        };
        let slot = self.nodes.insert(Node {
            id: event,
            queue: id,
            bucket,
            owner,
            data,
            next,
            prev: tail,
        })?;
        owners.insert(0, slot);
        if owners.len() == 1 {
            self.presence.mark(owner);
        }
        if let Some(previous) = tail {
            let last = self.nodes.get_mut(previous).ok_or(Error::InvalidCursor)?;
            debug_assert!(last.next.is_none());
            last.next = Some(slot);
        } else {
            q.buckets[bucket] = Some(slot);
        }
        if let Some(head) = next {
            self.nodes.get_mut(head).ok_or(Error::InvalidCursor)?.prev = Some(slot);
        }
        self.next_id = next_id;
        Ok((event, slot))
    }

    /// Native Updatable+C nonnull test across all queues. The live links here
    /// are authoritative; saved constructor head words are not queried later.
    #[inline]
    pub fn has_owner(&self, owner: Owner) -> bool {
        self.presence
            .contains(owner)
            .unwrap_or_else(|| self.owners.get(&owner).is_some_and(|ids| !ids.is_empty()))
    }
    /// The one authoritative live cancellation-chain head (Updatable+4).
    pub fn owner_head(&self, owner: Owner) -> Option<EventId> {
        let slot = *self.owners.get(&owner)?.first()?;
        Some(self.nodes.get(slot)?.id)
    }

    pub fn has(&self, owner: Owner, queue: u8, data: u32) -> bool {
        self.owners.get(&owner).is_some_and(|ids| {
            ids.iter().any(|&slot| {
                self.nodes
                    .get(slot)
                    .is_some_and(|node| node.queue == queue && node.data == data)
            })
        })
    }

    /// Native `50B220(queue, data)` (added for the post-load stage,
    /// research/phase8-saved-components): the walk starts at the owner's most
    /// recent event (Updatable+4) and follows that event's BUCKET successor
    /// (entry +8), matching any owner's event; the owner's events in other
    /// buckets are not seen. [`Self::has`] (the owner-list test) is unchanged.
    /// Proven by 8 native runs (native-post-load.json `updatable_has_50b220`).
    pub fn has_from_owner_head(&self, owner: Owner, queue: u8, data: u32) -> bool {
        let mut cursor = self.owners.get(&owner).and_then(|ids| ids.first()).copied();
        while let Some(slot) = cursor {
            let Some(node) = self.nodes.get(slot) else {
                return false;
            };
            if node.queue == queue && node.data == data {
                return true;
            }
            cursor = node.next;
        }
        false
    }

    /// Native `50B1C0(queue, data)`: the owner's own list (Updatable+4, entry
    /// +10) from its most recent event, every matching event cancelled in that
    /// order (`50ADE0`, with the `4F1A70` cursor move of [`Self::cancel`]);
    /// returns the count. Proven by 7 native runs (native-post-load.json
    /// `updatable_remove_50b1c0`).
    pub fn remove_matching(&mut self, owner: Owner, queue: u8, data: u32) -> Result<u32> {
        let Some(ids) = self.owners.get(&owner) else {
            return Ok(0);
        };
        let mut matching = ids.iter().copied().filter(|&slot| {
            self.nodes
                .get(slot)
                .is_some_and(|node| node.queue == queue && node.data == data)
        });
        let Some(first) = matching.next() else {
            return Ok(0);
        };
        // Snapshot before touching the links. A single match needs no heap storage.
        let rest: Vec<_> = matching.collect();
        let count = u32::try_from(rest.len() + 1).map_err(|_| Error::Identity)?;
        for slot in std::iter::once(first).chain(rest) {
            self.unlink(slot)?;
        }
        Ok(count)
    }

    pub fn cancel_owner(&mut self, owner: Owner) -> Result<()> {
        if self.presence.contains(owner) == Some(false) {
            return Ok(());
        }
        let Some(mut slots) = self.owners.remove(&owner) else {
            return Ok(());
        };
        // No callbacks run here. Detach once and unlink newest-first without
        // repeatedly finding and compacting the same owner's vector.
        for i in 0..slots.len() {
            if let Err(error) = self.unlink_bucket(slots[i]) {
                slots.drain(..i);
                self.owners.insert(owner, slots);
                return Err(error);
            }
        }
        self.retire_owner(owner, slots);
        Ok(())
    }

    fn retire_owner(&mut self, owner: Owner, mut slots: Vec<Slot>) {
        self.presence.clear(owner);
        if slots.capacity() <= 8 && self.spare_owner_lists.len() < 128 {
            slots.clear();
            self.spare_owner_lists.push(slots);
        }
    }

    /// The first cancellation by ID indexes all live events. Subsequent
    /// lookups are constant time, and stale IDs are always a no-op.
    pub fn cancel(&mut self, id: EventId) -> Result<()> {
        if let Some(slot) = self.nodes.slot(id) {
            self.unlink(slot)?;
        }
        Ok(())
    }

    // An internal link must point to a live node. Only a stale public ID is a no-op.
    fn unlink(&mut self, slot: Slot) -> Result<(Owner, u32)> {
        let (owner, data) = self.unlink_bucket(slot)?;
        if let std::collections::hash_map::Entry::Occupied(mut owned) = self.owners.entry(owner) {
            owned.get_mut().retain(|value| *value != slot);
            if owned.get().is_empty() {
                let list = owned.remove();
                self.retire_owner(owner, list);
            }
        }
        Ok((owner, data))
    }

    fn unlink_bucket(&mut self, slot: Slot) -> Result<(Owner, u32)> {
        let node = self.nodes.remove(slot)?;
        if self.cursor == Some(slot) {
            self.cursor = node.next;
            // The native post-callback advance must pass over this new
            // cursor, even if another cancellation moves it again.
            self.successor = None;
        } else if self.successor == Some(slot) {
            self.successor = node.next;
        }
        match node.prev {
            None => {
                let q = self.queues.get_mut(&node.queue).ok_or(Error::QueueKind)?;
                q.buckets[node.bucket] = node.next;
            }
            Some(previous) => {
                self.nodes
                    .get_mut(previous)
                    .ok_or(Error::InvalidCursor)?
                    .next = node.next;
            }
        }
        if let Some(next) = node.next {
            self.nodes.get_mut(next).ok_or(Error::InvalidCursor)?.prev = node.prev;
        }
        Ok((node.owner, node.data))
    }

    /// Callback failure leaves committed removals/deliveries intact, does not
    /// advance the bucket, and clears the dispatch guard for an explicit retry.
    pub fn update<C: Callbacks + ?Sized>(&mut self, id: u8, callbacks: &mut C) -> Result<()> {
        if self.dispatching {
            return Err(Error::NestedDispatch);
        }
        self.dispatching = true;
        let result = self.update_inner(id, callbacks);
        self.dispatching = false;
        result
    }

    fn update_inner<C: Callbacks + ?Sized>(&mut self, id: u8, callbacks: &mut C) -> Result<()> {
        let mut dispatch = self.start_dispatch(id)?;
        while let Some(event) = self.step_dispatch(&mut dispatch)? {
            callbacks.deliver(self, event)?;
        }
        self.finish_dispatch(dispatch)
    }

    fn start_dispatch(&mut self, id: u8) -> Result<Dispatch> {
        let q = self.queues.get(&id).ok_or(Error::QueueKind)?;
        let kind = q.kind;
        self.cursor = q.buckets[q.current];
        self.successor = None;
        let elapsed_bits = if kind == Kind::Periodic {
            Some(
                Binary::from_i32(q.buckets.len() as i32)
                    .mul(&number(self.clock.step_bits)?, self.precision)?
                    .store_f32()?,
            )
        } else {
            None
        };
        Ok(Dispatch {
            id,
            kind,
            elapsed_bits,
            count: 0,
            delivered: false,
        })
    }

    /// The next delivery of `dispatch`, applying the native advance that
    /// follows the previous delivery's callback first.
    fn step_dispatch(&mut self, d: &mut Dispatch) -> Result<Option<Delivery>> {
        if d.kind == Kind::Deferred {
            loop {
                if d.delivered {
                    let q = self.queues.get(&d.id).ok_or(Error::QueueKind)?;
                    self.cursor = q.buckets[q.current]; //Includes new heads inserted by callbacks.
                }
                d.delivered = true;
                let Some(slot) = self.cursor else {
                    return Ok(None);
                };
                // Both lists must already be unlinked when the callback runs.
                let (owner, data) = self.unlink(slot)?;
                d.count += 1;
                if d.count == 1000 {
                    d.count = 0; //The native skips every thousandth deferred callback.
                    continue;
                }
                return Ok(Some(Delivery {
                    queue: d.id,
                    owner,
                    data,
                    elapsed_bits: None,
                }));
            }
        }
        if d.delivered {
            //Cancellation itself advances the native cursor. The dispatcher
            //then advances again: the successor of a removed current entry
            //is skipped for this visit, as in50B371..380.
            if let Some(next) = self.successor {
                self.cursor = Some(next);
            } else if let Some(current) = self.cursor {
                self.cursor = self.nodes.get(current).ok_or(Error::InvalidCursor)?.next;
            }
        }
        d.delivered = true;
        let Some(slot) = self.cursor else {
            return Ok(None);
        };
        let node = self.nodes.get(slot).ok_or(Error::InvalidCursor)?;
        self.successor = node.next;
        Ok(Some(Delivery {
            queue: d.id,
            owner: node.owner,
            data: node.data,
            elapsed_bits: d.elapsed_bits,
        }))
    }

    fn finish_dispatch(&mut self, d: Dispatch) -> Result<()> {
        let q = self.queues.get_mut(&d.id).ok_or(Error::QueueKind)?;
        q.current = (q.current + 1) % q.buckets.len();
        if d.kind == Kind::Deferred {
            q.last_end_bits = self.clock.end_bits;
        }
        Ok(())
    }

    /// Step-by-step form of [`Self::update`] for a host that keeps the queues
    /// inside its own world and needs `&mut` access to that world between
    /// deliveries (the same native order, cursor moves and thousandth-callback
    /// skip): call [`Self::next_delivery`] until it returns `None`, run each
    /// delivery's leaf in between (it may add or cancel events on these
    /// queues), then [`Self::end_update`]. After a failed leaf, call
    /// [`Self::abort_update`]: the committed effects stay and the bucket does
    /// not advance, as with [`Self::update`].
    pub fn begin_update(&mut self, id: u8) -> Result<Dispatch> {
        if self.dispatching {
            return Err(Error::NestedDispatch);
        }
        let d = self.start_dispatch(id)?;
        self.dispatching = true;
        Ok(d)
    }
    pub fn next_delivery(&mut self, dispatch: &mut Dispatch) -> Result<Option<Delivery>> {
        let result = self.step_dispatch(dispatch);
        if result.is_err() {
            self.dispatching = false;
        }
        result
    }
    pub fn end_update(&mut self, dispatch: Dispatch) -> Result<()> {
        self.dispatching = false;
        self.finish_dispatch(dispatch)
    }
    pub fn abort_update(&mut self, dispatch: Dispatch) {
        let _ = dispatch;
        self.dispatching = false;
    }

    pub fn snapshot(&self) -> Vec<QueueSnapshot> {
        self.queues
            .iter()
            .map(|(&id, q)| QueueSnapshot {
                id,
                kind: q.kind,
                current: q.current,
                last_end_bits: q.last_end_bits,
                buckets: q
                    .buckets
                    .iter()
                    .map(|head| {
                        let mut cursor = *head;
                        let mut values = Vec::new();
                        while let Some(slot) = cursor {
                            let n = self.nodes.get(slot).expect("live bucket link");
                            values.push((n.owner, n.data));
                            cursor = n.next;
                        }
                        values
                    })
                    .collect(),
            })
            .collect()
    }
}

#[cfg(test)]
mod dispatch_tests {
    use super::*;

    fn queues() -> Queues {
        let clock = Clock {
            begin_bits: 0,
            end_bits: 0,
            step_bits: 0.0625f32.to_bits(),
        };
        let mut q = Queues::new(clock, Precision::Double53).unwrap();
        q.initialize(3, Kind::Deferred, 2).unwrap();
        q
    }

    #[test]
    fn stock_timers_match_checked_registers_and_stores() {
        let mut q = queues();
        let mut rng = NativeRng::new(0x3434_9384);
        for begin in [
            0.0f32,
            -0.0,
            0.0625,
            1035.3125,
            2048.0,
            65536.0,
            f32::MAX,
            f32::NAN,
        ] {
            q.clock.begin_bits = begin.to_bits();
            for delay in [
                0.0,
                -0.0,
                EPSILON,
                STOCK_STEP - EPSILON,
                STOCK_STEP,
                10.0,
                f32::MAX,
            ] {
                for bits in [
                    delay.to_bits().wrapping_sub(1),
                    delay.to_bits(),
                    delay.to_bits() + 1,
                ] {
                    assert_eq!(
                        q.deadline(bits).map_err(|e| e.to_string()),
                        q.checked_deadline(bits).map_err(|e| e.to_string())
                    );
                }
            }
            for last in [begin, begin + STOCK_STEP, begin - STOCK_STEP, f32::INFINITY] {
                for i in 0..=161 {
                    let edge = (begin + i as f32 * STOCK_STEP + EPSILON).to_bits();
                    for when in [
                        edge.wrapping_sub(1),
                        edge,
                        edge.wrapping_add(1),
                        rng.next_u32(),
                    ] {
                        assert_eq!(
                            q.deferred_offset(last.to_bits(), when)
                                .map_err(|e| e.to_string()),
                            q.checked_offset(last.to_bits(), when)
                                .map_err(|e| e.to_string()),
                            "begin {begin}, last {last}, time 0x{when:08x}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn packed_and_sparse_owner_keys_never_alias_or_clear_each_other() {
        let mut q = queues();
        let owners = [
            0,
            0x0500_0000_0000_0007,
            0x051f_0000_0000_0007,
            0x0520_0000_0000_0007,
            0x0500_0000_0001_0007,
            0x0500_1000_0000_0007,
            0x1500_0000_0000_0007,
            0x0f1f_0000_0000_ffff,
            u64::MAX,
        ];
        for owner in owners {
            assert!(!q.has_owner(owner));
            q.insert(3, 0, owner, 1).unwrap();
            q.insert(3, 1, owner, 2).unwrap();
            q.insert(3, 1, owner, 2).unwrap();
            assert_eq!(q.remove_matching(owner, 3, 1).unwrap(), 1);
            assert!(q.has_owner(owner));
        }
        for (i, owner) in owners.into_iter().enumerate() {
            q.cancel_owner(owner).unwrap();
            q.cancel_owner(owner).unwrap();
            for (j, &key) in owners.iter().enumerate() {
                assert_eq!(q.has_owner(key), j > i);
                assert_eq!(q.has_owner(key), q.owner_head(key).is_some());
            }
        }
    }

    #[test]
    fn periodic_advance_follows_cancellations_before_successor_slot_reuse() {
        let mut q = queues();
        q.initialize(0, Kind::Periodic, 1).unwrap();
        q.insert(0, 0, 1, 1).unwrap();
        let stale = q.insert(0, 0, 2, 2).unwrap();
        q.insert(0, 0, 2, 3).unwrap();
        q.insert(0, 0, 3, 4).unwrap();
        let mut d = q.begin_update(0).unwrap();
        assert_eq!(q.next_delivery(&mut d).unwrap().unwrap().data, 4);
        q.cancel_owner(2).unwrap();
        let new = q.insert(0, 0, 4, 5).unwrap();
        // First ID lookup comes after multiple unlinks and reuse.
        q.cancel(stale).unwrap();
        assert_eq!(q.owner_head(4), Some(new));
        assert_eq!(q.next_delivery(&mut d).unwrap().unwrap().data, 1);
        assert_eq!(q.next_delivery(&mut d).unwrap(), None);
        q.end_update(d).unwrap();
        q.cancel(new).unwrap();
        assert_eq!(q.snapshot()[0].buckets[0], [(3, 4), (1, 1)]);
    }

    #[test]
    fn deferred_unlinks_before_delivery_and_accepts_a_new_head() {
        let mut q = queues();
        q.insert(3, 0, 7, 1).unwrap();
        let first = q.insert(3, 0, 8, 2).unwrap();
        let mut d = q.begin_update(3).unwrap();
        let e = q.next_delivery(&mut d).unwrap().unwrap();
        assert_eq!((e.owner, e.data), (8, 2));
        assert!(!q.has_owner(8));
        q.cancel(first).unwrap();
        q.insert(3, 0, 9, 3).unwrap();
        for pair in [(9, 3), (7, 1)] {
            let e = q.next_delivery(&mut d).unwrap().unwrap();
            assert_eq!((e.owner, e.data), pair);
        }
        assert_eq!(q.next_delivery(&mut d).unwrap(), None);
        q.end_update(d).unwrap();
        assert!(q.owners.is_empty() && q.nodes.is_empty());
    }

    #[test]
    fn recycled_owner_storage_retains_neither_cancelled_ids_nor_delivery_state() {
        let mut q = queues();
        for round in 0..1024 {
            let id = q.insert(3, 0, round, 5).unwrap();
            q.cancel(id).unwrap();
            let next = q.insert(3, 0, round + 1, 6).unwrap();
            q.cancel(id).unwrap();
            assert_eq!(q.owner_head(round), None);
            assert_eq!(q.owner_head(round + 1), Some(next));
            assert_eq!(q.remove_matching(round + 1, 3, 6).unwrap(), 1);
            assert!(q.nodes.is_empty() && q.owners.is_empty());
        }
        assert_eq!(q.spare_owner_lists.len(), 1);
    }

    #[test]
    fn periodic_cursor_survives_reusing_the_current_and_next_slots() {
        let mut q = queues();
        q.initialize(0, Kind::Periodic, 1).unwrap();
        q.insert(0, 0, 1, 1).unwrap();
        q.insert(0, 0, 2, 2).unwrap();
        let next = q.insert(0, 0, 3, 3).unwrap();
        let current = q.insert(0, 0, 4, 4).unwrap();
        let mut dispatch = q.begin_update(0).unwrap();
        assert_eq!(q.next_delivery(&mut dispatch).unwrap().unwrap().data, 4);

        let old_slot = q.nodes.slot(current).unwrap();
        q.cancel(current).unwrap();
        let fresh = q.insert(0, 0, 5, 5).unwrap();
        assert_eq!(q.nodes.slot(fresh), Some(old_slot));
        assert_eq!(fresh.raw(), current.raw() + 1);
        q.cancel(next).unwrap();
        q.insert(3, 0, 6, 6).unwrap();
        q.cancel(current).unwrap();
        q.cancel(next).unwrap();

        // Cancellation left the cursor on #2. The native post-callback
        // advance skips it. The two new heads must survive stale cancels.
        assert_eq!(q.next_delivery(&mut dispatch).unwrap().unwrap().data, 1);
        assert_eq!(q.next_delivery(&mut dispatch).unwrap(), None);
        q.end_update(dispatch).unwrap();
        let state = q.snapshot();
        assert_eq!(state[0].buckets[0], [(5, 5), (2, 2), (1, 1)]);
        assert_eq!(state[1].buckets[0], [(6, 6)]);
    }

    #[test]
    fn restored_slots_use_fresh_ids_and_preserve_saved_and_owner_order() {
        let mut q = queues();
        let stale = q.insert(3, 0, 7, 1).unwrap();
        let buckets = vec![vec![(7, 2), (8, 3), (7, 4)], vec![(9, 5)]];
        q.restore_saved(restoration::SavedQueue {
            id: 3,
            kind: Kind::Deferred,
            current: 0,
            buckets: buckets.clone(),
        })
        .unwrap();
        q.cancel(stale).unwrap();
        assert_eq!(q.snapshot()[0].buckets, buckets);
        assert_eq!(q.owner_head(7).unwrap().raw(), stale.raw() + 3);
        q.cancel_owner(8).unwrap();
        q.cancel(q.owner_head(7).unwrap()).unwrap();
        assert_eq!(q.owner_head(7).unwrap().raw(), stale.raw() + 1);
        assert_eq!(q.snapshot()[0].buckets[0], [(7, 2)]);
    }

    #[test]
    fn matching_cancellation_keeps_other_owners_queues_and_data() {
        let mut q = queues();
        q.initialize(4, Kind::Deferred, 1).unwrap();
        let kept = q.insert(4, 0, 8, 2).unwrap();
        q.insert(3, 0, 8, 2).unwrap();
        q.insert(3, 0, 9, 2).unwrap();
        let single = q.insert(3, 0, 8, 1).unwrap();
        q.insert(3, 1, 8, 2).unwrap();
        q.insert(3, 0, 8, 2).unwrap();
        assert_eq!(q.remove_matching(8, 3, 2).unwrap(), 3);
        assert_eq!(q.remove_matching(8, 3, 2).unwrap(), 0);
        assert_eq!(q.owner_head(8), Some(single));
        let state = q.snapshot();
        assert_eq!(state[0].buckets[0], [(8, 1), (9, 2)]);
        assert!(state[0].buckets[1].is_empty());
        assert_eq!(q.remove_matching(8, 3, 1).unwrap(), 1);
        assert_eq!(q.owner_head(8), Some(kept));
        assert!(q.has(9, 3, 2));
    }
}
