//! Income, upkeep and stockpiles per kingdom, per minute like the original
//! (production applies only in supply; upkeep shortfalls). Owner: core.
//!
//! The original Kingdom economy, on the exact ports:
//! - contributions, Economy component refresh 0x570020: every economy
//!   thing keeps the provided and upkeep vectors it has added to its owner
//!   kingdom (`books::EconomyCache`); a refresh removes them and adds the new
//!   values only when they changed, through 0x4E4930 `adjust_providers` /
//!   0x4E48C0 `adjust_consumption` (aa-economy: per element, the shortage
//!   charges 0x4E1F60 removed and reapplied around each change, limited
//!   providers capped 0x4E3940), so the kingdom arrays drift exactly as the
//!   native ones. The values are the native getters (aa-actors
//!   `economy_values`): upkeep gate (member, destructed, unrecruitable
//!   organization), 56FB10 upkeep (an organization pays for every layout
//!   slot definition), 56F9A0 production eligibility and 56FC20 production
//!   (members through their organization, the packed form's values 56F960
//!   for an out-of-supply actor, RESOURCE_PRODUCTION modifier tables
//!   5019D0, NO_UPKEEP). The production queue reserves and releases its
//!   LIMITED_CONSUMED upkeep through the same 0x4E48C0 (`adjust_consumption`);
//! - GKingdom Tick 0x4E9C40 (aa-economy `Economy::tick`, PC53): stock +=
//!   (provided - consumed) * seconds/60 clamped [0, EconomyStockpileResourceMax],
//!   the shortage ratio and the kingdom_upkeep_shortage / repaired notices,
//!   the Commander's experience income 0x4CDFD0, then from world time 1.0 the
//!   victory checks 0x4E9960 / 0x4E9A40 (`crate::victory`);
//! - shortfall attrition 578660/562D10 (aa-combat `shortfall.rs`), in the
//!   organization's queue-1 maintenance tick 0x57C8E0: members of an
//!   out-of-supply supply_used organization of a kingdom in shortage lose
//!   elapsed * max_health * shortfall_damage_rate * (0.75 + u).
//!
//! The kingdom ticks are queue-0 deliveries (`crate::scheduler`), among the
//! production queues, newest registration first.
//!
//! Death immediately withdraws the actor's own contributions. For other
//! changes aa-play refreshes before the queue-0 deliveries and after a
//! production delivery that completed an item, for every dirty thing in
//! ascending native id order; the original refreshes at each state change as
//! it happens. The modifier context of an actor is its
//! definition's and map properties plus the kingdom technologies and
//! handicap, in that order.
use crate::data::{DefId, ResourceKind};
use crate::world::{ActorId, Event, KingdomId, OrgId, World};
use aa_actors::economy_values::{self as values, ActorSnapshot, Definition, GateWorld, Modifier, VectorKind};
use aa_body::F32;
use aa_economy::{Economy, F32Bits, X87Precision};

/// The simulation thread's x87 precision (PC53).
const PRECISION: aa_numeric::Precision = aa_numeric::Precision::Double53;

/// After the update's periodic deliveries (the kingdom ticks among them,
/// `crate::scheduler`): the HUD copy.
pub fn after_queue(world: &mut World) {
    let resources = hud_resources(world);
    for k in 0..world.kingdoms.len() as KingdomId {
        publish_resources(world, k, resources);
    }
}

// ---------------------------------------------------------------------------
// Kingdom arrays through aa-economy

fn catalog(world: &World) -> aa_economy::Catalog {
    let n = world.data.resources.len();
    aa_economy::Catalog {
        resources: world
            .data
            .resources
            .iter()
            .map(|r| aa_economy::ResourceDefinition {
                id: r.id.clone(),
                kind: match r.kind {
                    ResourceKind::Stockpiled => aa_economy::ResourceKind::Stockpiled,
                    ResourceKind::Upkeep => aa_economy::ResourceKind::Upkeep,
                    ResourceKind::LimitedConsumed => aa_economy::ResourceKind::LimitedConsumed,
                },
                limited_provider: r.limited_provider,
                purchase_cost: (0..n).map(|j| F32Bits(r.purchase_cost.get(j).copied().unwrap_or(0.0).to_bits())).collect(),
            })
            .collect(),
    }
}

fn limits(world: &World) -> aa_economy::Limits {
    aa_economy::Limits {
        // Native signed integer EconomyLimitedResourceMax.
        provided_maximum: world.data.rule_ci("EconomyLimitedResourceMax").map_or(i32::MAX, |v| v as i32),
        stockpiled_maximum: F32Bits(world.data.rule_ci("EconomyStockpileResourceMax").unwrap_or(f32::MAX).to_bits()),
    }
}

fn bits(v: &[f32]) -> Vec<F32Bits> {
    v.iter().map(|x| F32Bits(x.to_bits())).collect()
}

/// Run `f` on kingdom `k`'s arrays as an aa-economy `Economy` and store the
/// arrays back (the native stores are immediate, also after an error).
fn with_kingdom<R>(world: &mut World, k: KingdomId, f: impl FnOnce(&mut Economy) -> R) -> Option<R> {
    if k as usize >= world.kingdoms.len() {
        return None;
    }
    let n = world.data.resources.len();
    let catalog = catalog(world);
    let limits = limits(world);
    let kb = world.books.kingdom_mut(k, n);
    let state = aa_economy::State {
        raw_provided: bits(&kb.raw_provided[..n]),
        effective_provided: bits(&kb.provided[..n]),
        consumed: bits(&kb.consumed[..n]),
        stockpiled: bits(&kb.stockpiled[..n]),
    };
    let mut economy = Economy::new(catalog, state, limits, X87Precision::Double53).ok()?;
    let out = f(&mut economy);
    let s = economy.state();
    let kb = world.books.kingdom_mut(k, n);
    for (dst, src) in [
        (&mut kb.raw_provided, &s.raw_provided),
        (&mut kb.provided, &s.effective_provided),
        (&mut kb.consumed, &s.consumed),
        (&mut kb.stockpiled, &s.stockpiled),
    ] {
        for (d, v) in dst.iter_mut().zip(src) {
            *d = f32::from_bits(v.0);
        }
    }
    Some(out)
}

/// 0x4E48C0 on kingdom `k` (per element: shortage charges off, consumed +=
/// value, charges on). Used for actor upkeep and the production queue's
/// reservations.
pub fn adjust_consumption(world: &mut World, k: KingdomId, values: &[f32], add: bool) {
    let n = world.data.resources.len();
    let mut v = values.to_vec();
    v.resize(n, 0.0);
    with_kingdom(world, k, |e| e.adjust_consumption(&bits(&v), add).map(|_| ()));
}

/// 0x4E4930 on kingdom `k` (per element 0x4E3940).
pub fn adjust_providers(world: &mut World, k: KingdomId, values: &[f32], add: bool) {
    let n = world.data.resources.len();
    let mut v = values.to_vec();
    v.resize(n, 0.0);
    with_kingdom(world, k, |e| e.adjust_providers(&bits(&v), add).map(|_| ()));
}

fn add_upkeep_books(world: &mut World, k: KingdomId, values: &[f32], add: bool) {
    let n = world.data.resources.len();
    let kb = world.books.kingdom_mut(k, n);
    for (u, v) in kb.upkeep.iter_mut().zip(values) {
        *u = if add { *u + v } else { *u - v };
    }
}

// ---------------------------------------------------------------------------
// The value getters (aa-actors economy_values) over aa-play

/// The identity economy_values works with: actor `a` is `a + 1`, organization
/// `o` is `ORG | o` (never a native GTID).
const ORG: u32 = 0x8000_0000;
type Id = aa_actors::ActorId;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Thing {
    Actor(ActorId),
    Org(OrgId),
}
impl Thing {
    fn id(self) -> Id {
        match self {
            Thing::Actor(a) => Id::from_raw(a + 1),
            Thing::Org(o) => Id::from_raw(ORG | o),
        }
    }
    fn of(id: Id) -> Option<Self> {
        match id.raw() {
            0 => None,
            r if r & ORG != 0 => Some(Thing::Org(r & !ORG)),
            r => Some(Thing::Actor(r - 1)),
        }
    }
}

fn err(m: &str) -> values::Error {
    values::Error::World(m.into())
}
fn f(v: f32) -> F32 {
    F32(v.to_bits())
}
fn has(d: &crate::data::Def, bit: u32) -> bool {
    d.components & (1 << bit) != 0
}
const ORGANIZATION_COMPONENT: u32 = 7;
const PROPERTIES_COMPONENT: u32 = 6;
const ECONOMY_COMPONENT: u32 = 9;
const SUPPLY_COMPONENT: u32 = 11;
const TRANSPORT_COMPONENT: u32 = 24;
/// Native actor state bits (aa-actors `state::DESCRIPTORS`).
const STATE_OUT_OF_SUPPLY: u64 = 1 << 19;
/// Actor state 21: under construction (BuildActor 0x563160).
const STATE_CONSTRUCTING: u64 = 1 << 21;
const STATE_DEAD: u64 = 1 << 23;
const STATE_DISABLED: u64 = 1 << 39;

struct Values<'a> {
    world: &'a World,
}

impl Values<'_> {
    fn living_member(&self, o: OrgId, slot: usize) -> Option<ActorId> {
        let w = self.world;
        w.orgs.get(o as usize)?.members.iter().copied().find(|&m| {
            w.actors.get(m as usize).is_some_and(|a| a.alive && !a.removed && a.org == Some(o) && a.slot == Some(slot as u16))
        })
    }
    fn org_of(&self, raw: u32) -> Result<OrgId, values::Error> {
        match Thing::of(Id::from_raw(raw)) {
            Some(Thing::Org(o)) if (o as usize) < self.world.orgs.len() => Ok(o),
            _ => Err(err("not an organization")),
        }
    }
}

impl GateWorld for Values<'_> {
    type Definition = DefId;
    fn actor(&self, id: Id) -> Result<ActorSnapshot<DefId>, values::Error> {
        let w = self.world;
        match Thing::of(id) {
            Some(Thing::Actor(a)) => {
                let x = w.actors.get(a as usize).ok_or_else(|| err("no actor"))?;
                let d = w.data.def(x.def);
                let b = w.books.actor(a);
                let mut state = 0u64;
                if b.is_some_and(|b| b.out_of_supply) {
                    state |= STATE_OUT_OF_SUPPLY;
                }
                if b.is_some_and(|b| b.constructing) {
                    state |= STATE_CONSTRUCTING;
                }
                if b.is_some_and(|b| b.disabled) {
                    state |= STATE_DISABLED;
                }
                if !x.alive {
                    state |= STATE_DEAD;
                }
                Ok(ActorSnapshot {
                    definition: x.def,
                    // Thing+8 bit 0: destructed.
                    flags: u32::from(!x.alive || x.removed),
                    state_bits: state,
                    element_organization: x.org.filter(|&o| (o as usize) < w.orgs.len()).map(|o| Thing::Org(o).id()),
                    organization: None,
                    economy: has(d, ECONOMY_COMPONENT).then_some(id.raw()),
                    constructor18: has(d, SUPPLY_COMPONENT).then(|| f(b.map_or(0.0, |b| b.supply_stock))),
                    transport: has(d, TRANSPORT_COMPONENT).then_some(id.raw()),
                })
            }
            Some(Thing::Org(o)) => {
                let org = w.orgs.get(o as usize).ok_or_else(|| err("no organization"))?;
                let d = w.data.def(org.def);
                let mut state = 0u64;
                if w.books.org(o).is_some_and(|b| b.out_of_supply) {
                    state |= STATE_OUT_OF_SUPPLY;
                }
                Ok(ActorSnapshot {
                    definition: org.def,
                    flags: u32::from(!org.alive),
                    state_bits: state,
                    element_organization: None,
                    organization: Some(id.raw()),
                    economy: has(d, ECONOMY_COMPONENT).then_some(id.raw()),
                    constructor18: None,
                    transport: None,
                })
            }
            None => Err(err("null actor")),
        }
    }
    fn definition(&self, id: &DefId) -> Result<Definition<DefId>, values::Error> {
        let d = self.world.data.def(*id);
        let n = self.world.data.resources.len();
        let v = |x: &[f32]| -> Vec<F32> { (0..n).map(|i| f(x.get(i).copied().unwrap_or(0.0))).collect() };
        Ok(Definition {
            flags174: d.components,
            class178: d.recruitable,
            word17c: u32::from(!d.recruited_at.is_empty()),
            layout_kind18: has(d, ORGANIZATION_COMPONENT).then(|| d.leader_slot.map_or(-1, i32::from)),
            supply_required: d.supply_required,
            packed_definition: d.packs_to,
            cost: v(&d.cost_all),
            upkeep: v(&d.upkeep_all),
            production: v(&d.production_all),
        })
    }
}

impl values::World for Values<'_> {
    fn resource_count(&self) -> Result<usize, values::Error> {
        Ok(self.world.data.resources.len())
    }
    /// 4CF110: an actor with a Properties component has a modifier context.
    fn actor_modifier(&self, id: Id) -> Result<Option<u32>, values::Error> {
        let w = self.world;
        let def = match Thing::of(id) {
            Some(Thing::Actor(a)) => w.actors.get(a as usize).map(|x| x.def),
            Some(Thing::Org(o)) => w.orgs.get(o as usize).map(|x| x.def),
            None => None,
        };
        Ok(def.filter(|&d| has(w.data.def(d), PROPERTIES_COMPONENT)).map(|_| id.raw()))
    }
    fn modifier(&self, context: u32) -> Result<Modifier, values::Error> {
        let w = self.world;
        let (def, kingdom, extra): (DefId, Option<KingdomId>, &[String]) = match Thing::of(Id::from_raw(context)) {
            Some(Thing::Actor(a)) => {
                let x = &w.actors[a as usize];
                (x.def, x.kingdom, w.books.actor(a).map_or(&[][..], |b| b.properties.as_slice()))
            }
            Some(Thing::Org(o)) => {
                let x = &w.orgs[o as usize];
                (x.def, Some(x.kingdom), &[][..])
            }
            None => return Err(err("null modifier context")),
        };
        let d = w.data.def(def);
        let n = w.data.resources.len();
        let has_property = |r: &String| d.properties.iter().chain(extra).any(|q| q.eq_ignore_ascii_case(r));
        let own = d
            .properties
            .iter()
            .chain(extra)
            .filter_map(|p| w.data.property(p))
            .filter(|p| p.required_properties.iter().all(|r| has_property(r)))
            .flat_map(|p| p.modifiers.iter());
        let techs: Vec<&crate::data::Modifier> = kingdom.map(|k| crate::production::technology_modifiers(w, k, &d.properties).collect()).unwrap_or_default();
        let mut flags = 0u32;
        let mut table: Vec<f32> = Vec::new();
        for m in own.chain(techs) {
            if m.kind == "FLAG" && m.flag.as_deref().is_some_and(|x| x.eq_ignore_ascii_case("NO_UPKEEP")) {
                flags |= 1 << 9;
            }
            if m.kind == "RESOURCE_PRODUCTION" {
                table.resize(n, 0.0);
                for (t, v) in table.iter_mut().zip(&m.production) {
                    *t += *v;
                }
            }
        }
        Ok(Modifier { flags, factor4c: F32::ZERO, factor60: F32::ZERO, production_adjustments: table.into_iter().map(f).collect() })
    }
    /// The TransportComponent caches the paid cost and the full upkeep of
    /// a recruit while it is carried. An empty or summoned flight pays zero.
    fn transport_vector(&self, transport: u32, kind: VectorKind) -> Result<Vec<F32>, values::Error> {
        let Some(Thing::Actor(a)) = Thing::of(Id::from_raw(transport)) else {
            return Err(err("not a transport actor"));
        };
        let payment = self.world.books.actor(a).and_then(|b| b.transport.as_ref()).and_then(|t| t.payment.as_ref());
        let Some(payment) = payment else {
            return Ok(vec![F32::ZERO; self.world.data.resources.len()]);
        };
        let values = match kind {
            VectorKind::Cost => &payment.cost,
            VectorKind::Upkeep => &payment.upkeep,
            VectorKind::Production => return Err(err("no transport production vector")),
        };
        Ok(values.iter().copied().map(F32).collect())
    }
    fn layout_slot_count(&self, organization: u32) -> Result<usize, values::Error> {
        let o = self.org_of(organization)?;
        Ok(self.world.data.def(self.world.orgs[o as usize].def).slots.len())
    }
    fn layout_slot_definition(&self, organization: u32, index: usize) -> Result<Option<DefId>, values::Error> {
        let o = self.org_of(organization)?;
        Ok(crate::production::slot_element(self.world, o, index).filter(|&d| d != crate::data::NO_DEF))
    }
    /// Organization +28: one member pointer per layout slot (null holes).
    fn member_count(&self, organization: u32) -> Result<usize, values::Error> {
        self.layout_slot_count(organization)
    }
    fn member(&self, organization: u32, index: usize) -> Result<Option<Id>, values::Error> {
        let o = self.org_of(organization)?;
        Ok(self.living_member(o, index).map(|m| Thing::Actor(m).id()))
    }
    fn store_member_production(&mut self, _economy: u32, _values: &[F32]) -> Result<(), values::Error> {
        Ok(())
    }
}

/// The 570020 inline upkeep gate: members (Element+10), destructed things
/// and organizations that are not recruitable pay nothing themselves.
/// BuildActor sites acquire their Economy component on construction completion.
fn upkeep_blocked(v: &Values<'_>, id: Id) -> bool {
    let Ok(a) = v.actor(id) else { return true };
    if a.element_organization.is_some() || a.flags & 1 != 0 || a.state_bits & STATE_CONSTRUCTING != 0 {
        return true;
    }
    if a.organization.is_some() {
        return v.definition(&a.definition).ok().and_then(|d| values::recruitable(&d).ok()).is_none_or(|r| !r);
    }
    false
}

fn floats(v: &[F32]) -> Vec<f32> {
    v.iter().map(|x| f32::from_bits(x.0)).collect()
}

/// 4CCE70: numeric equality (signed zeros equal).
fn equal(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x == y)
}

// ---------------------------------------------------------------------------
// 570020

fn cache(world: &World, t: Thing) -> crate::books::EconomyCache {
    match t {
        Thing::Actor(a) => world.books.actor(a).map(|b| b.economy.clone()).unwrap_or_default(),
        Thing::Org(o) => world.books.org(o).map(|b| b.economy.clone()).unwrap_or_default(),
    }
}
fn store(world: &mut World, t: Thing, c: crate::books::EconomyCache) {
    match t {
        Thing::Actor(a) => world.books.actor_mut(a).economy = c,
        Thing::Org(o) => world.books.org_mut(o).economy = c,
    }
}

/// Virtual +108: the owner kingdom.
fn owner(world: &World, t: Thing) -> Option<KingdomId> {
    let k = match t {
        Thing::Actor(a) => world.actors.get(a as usize)?.kingdom?,
        Thing::Org(o) => world.orgs.get(o as usize)?.kingdom,
    };
    ((k as usize) < world.kingdoms.len()).then_some(k)
}

/// The thing has an Economy component.
fn economy_thing(world: &World, t: Thing) -> bool {
    let def = match t {
        Thing::Actor(a) => world.actors[a as usize].def,
        Thing::Org(o) => world.orgs[o as usize].def,
    };
    has(world.data.def(def), ECONOMY_COMPONENT)
}

/// Fingerprint of what the thing's values depend on (aa-play's stand-in for
/// the native refresh triggers).
fn key(world: &World, t: Thing) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut mix = |v: u64| {
        h ^= v;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    };
    let tech = |k: Option<KingdomId>| {
        k.and_then(|k| world.books.kingdom(k)).map_or((0u64, 0u64), |b| (b.tech_revision, u64::from(b.handicap.is_some())))
    };
    match t {
        Thing::Actor(a) => {
            let x = &world.actors[a as usize];
            let b = world.books.actor(a);
            mix(1);
            mix(u64::from(x.def));
            mix(x.kingdom.map_or(u64::MAX, u64::from));
            mix(u64::from(x.alive) | u64::from(x.removed) << 1);
            mix(x.org.map_or(u64::MAX, u64::from));
            mix(x.slot.map_or(u64::MAX, u64::from));
            mix(b.map_or(0, |b| u64::from(b.out_of_supply) | u64::from(b.supply_stock > 0.0) << 1 | u64::from(b.constructing) << 3 | u64::from(b.disabled) << 4));
            mix(b.map_or(0, |b| b.properties.len() as u64));
            if let Some(transport) = b.and_then(|b| b.transport.as_ref()).filter(|t| t.payment.is_some()) {
                mix(u64::from(transport.cargo));
            }
            let (rev, hc) = tech(x.kingdom);
            mix(rev);
            mix(hc);
        }
        Thing::Org(o) => {
            let x = &world.orgs[o as usize];
            mix(2);
            mix(u64::from(x.def));
            mix(u64::from(x.kingdom));
            mix(u64::from(x.alive));
            mix(world.books.org(o).map_or(0, |b| u64::from(b.out_of_supply)));
            let (rev, hc) = tech(Some(x.kingdom));
            mix(rev);
            mix(hc);
        }
    }
    h
}

fn remove_upkeep(world: &mut World, c: &mut crate::books::EconomyCache, k: Option<KingdomId>) {
    c.pays = false;
    if let Some(k) = k {
        adjust_consumption(world, k, &c.upkeep, false);
        add_upkeep_books(world, k, &c.upkeep, false);
        c.upkeep.iter_mut().for_each(|v| *v = 0.0);
    }
}
fn remove_provided(world: &mut World, c: &mut crate::books::EconomyCache, k: Option<KingdomId>) {
    c.provides = false;
    if let Some(k) = k {
        adjust_providers(world, k, &c.provided, false);
        c.provided.iter_mut().for_each(|v| *v = 0.0);
    }
}

/// 0x570020 for one thing.
fn refresh_thing(world: &mut World, t: Thing) {
    let mut c = cache(world, t);
    let owner = owner(world, t);
    // An ownership change: the vectors leave the kingdom they were added to.
    if c.kingdom.is_some() && c.kingdom != owner {
        let old = c.kingdom;
        if c.pays {
            remove_upkeep(world, &mut c, old);
        }
        if c.provides {
            remove_provided(world, &mut c, old);
        }
    }
    c.key = key(world, t);
    c.parent = match t {
        Thing::Actor(a) => world.actors[a as usize].org,
        Thing::Org(_) => None,
    };
    let Some(k) = owner else {
        store(world, t, c);
        return;
    };
    c.kingdom = Some(k);
    let id = t.id();
    let (blocked, upkeep, provides, provided) = {
        let mut v = Values { world };
        let blocked = upkeep_blocked(&v, id);
        let mut upkeep = Vec::new();
        if !blocked && values::cost_or_upkeep(&mut upkeep, Some(id), VectorKind::Upkeep, &v, PRECISION).is_err() {
            upkeep = vec![F32::ZERO; world.data.resources.len()];
        }
        let provides = values::eligible(id, &v).unwrap_or(false);
        let mut provided = Vec::new();
        if provides && values::production(&mut provided, Some(id), true, &mut v, PRECISION).is_err() {
            provided = vec![F32::ZERO; world.data.resources.len()];
        }
        (blocked, floats(&upkeep), provides, floats(&provided))
    };
    if blocked {
        if c.pays {
            remove_upkeep(world, &mut c, Some(k));
        }
    } else if !c.pays || !equal(&c.upkeep, &upkeep) {
        if c.pays {
            remove_upkeep(world, &mut c, Some(k));
        }
        c.upkeep = upkeep;
        adjust_consumption(world, k, &c.upkeep, true);
        add_upkeep_books(world, k, &c.upkeep, true);
        c.pays = true;
    }
    if provides {
        if !c.provides || !equal(&c.provided, &provided) {
            if c.provides {
                remove_provided(world, &mut c, Some(k));
            }
            c.provided = provided;
            adjust_providers(world, k, &c.provided, true);
            c.provides = true;
        }
    } else if c.provides {
        remove_provided(world, &mut c, Some(k));
    }
    store(world, t, c);
}

/// BeginDeath 0x4D7960 sets flag 0 and state 23. The state change calls
/// 0x4D4A90 -> 0x570020 immediately. A kingdom that already ticked keeps
/// that credit, but this actor stops contributing to the displayed rates.
pub(crate) fn actor_died(world: &mut World, actor: ActorId) {
    // BeginDeath runs once per queued death. A structure lost under siege
    // still yields salvage. A manual sale already removed the actor, so
    // sellable() excludes it even if its death was pending.
    if crate::player_orders::sellable(world, actor)
        && let Some(k) = owner(world, Thing::Actor(actor))
    {
        let def = world.actors[actor as usize].def;
        crate::player_orders::credit_salvage(world, k, def);
    }
    withdraw_on_death(world, Thing::Actor(actor));
}

/// The organization pays for its layout, including vacant slots, until
/// the last member dies. Release its upkeep before the end of that tick.
pub(crate) fn org_died(world: &mut World, org: OrgId) {
    withdraw_on_death(world, Thing::Org(org));
}

fn withdraw_on_death(world: &mut World, thing: Thing) {
    let applied = match thing {
        Thing::Actor(a) => world.books.actor(a).map(|b| &b.economy),
        Thing::Org(o) => world.books.org(o).map(|b| &b.economy),
    };
    let Some(k) = applied.and_then(|c| c.kingdom.filter(|_| c.provides || c.pays)) else { return };
    refresh_thing(world, thing);
    publish(world, k);
}

/// Read only the contribution keys here. Each chunk handles contiguous
/// actor and book entries. No kingdom totals are reduced on workers.
fn changed_contributions(world: &World, parallel: bool, sweep: Option<&std::sync::atomic::AtomicBool>) -> Vec<(u32, Thing)> {
    use rayon::prelude::*;
    let slot = |world: &World, t: Thing| -> u32 {
        let id = match t {
            Thing::Actor(a) => world.ids.actor(a),
            Thing::Org(o) => world.ids.org(o),
        };
        id.map_or(u32::MAX, |g| u32::from(g.slot()))
    };
    let n = world.actors.len();
    let indices = 0..n + world.orgs.len();
    let inspect = |i: usize| {
        let (thing, old, available) = if i < n {
            let actor = &world.actors[i];
            let books = world.books.actor(i as ActorId);
            if let Some(sweep) = sweep
                && books.is_some_and(|b| !b.queue.items.is_empty())
                && crate::production::lost_queue_owner(world, i as ActorId)
            {
                sweep.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            (Thing::Actor(i as ActorId), books.map(|b| &b.economy),
                actor.kingdom.is_some() && !actor.removed)
        } else {
            let o = (i - n) as OrgId;
            (Thing::Org(o), world.books.org(o).map(|b| &b.economy), world.orgs[i - n].alive)
        };
        let applied = old.is_some_and(|c| c.pays || c.provides);
        if !applied && (!available || !economy_thing(world, thing)) {
            return None;
        }
        old.is_none_or(|c| c.key != key(world, thing)).then(|| (slot(world, thing), thing))
    };
    let mut dirty: Vec<_> = if parallel {
        indices.into_par_iter().with_min_len(384).filter_map(inspect).collect()
    } else {
        indices.filter_map(inspect).collect()
    };
    dirty.sort_unstable();
    dirty
}

/// Commit once in ascending native ID order, with a member's refresh
/// followed by its organization's refresh.
pub fn refresh(world: &mut World) {
    let parallel = world.actors.len() >= 3072 && rayon::current_num_threads() > 1;
    let dirty = changed_contributions(world, parallel, None);
    apply_changes(world, dirty);
}

/// The economy commit adjusts balances and contribution caches, never
/// ownership, death state or production items. While the worker already has
/// each book, check if the following production sweep has anything to do.
/// If so, still run that whole pass in order after the balance updates.
pub(crate) fn refresh_and_sweep(world: &mut World) {
    if world.actors.len() < 3072 || rayon::current_num_threads() <= 1 {
        refresh(world);
        crate::production::sweep(world);
        return;
    }
    let sweep = std::sync::atomic::AtomicBool::new(false);
    let dirty = changed_contributions(world, true, Some(&sweep));
    apply_changes(world, dirty);
    if sweep.into_inner() {
        crate::production::sweep(world);
    }
}

fn apply_changes(world: &mut World, dirty: Vec<(u32, Thing)>) {
    for (_, t) in dirty {
        // The refresh below already copies the contribution vectors. Only
        // the previous organization is needed after a member transfer.
        let old_parent = match t {
            Thing::Actor(a) => world.books.actor(a).and_then(|b| b.economy.parent),
            Thing::Org(_) => None,
        };
        refresh_thing(world, t);
        if let Thing::Actor(a) = t {
            let parent = world.actors[a as usize].org;
            for o in [parent, old_parent.filter(|p| Some(*p) != parent)].into_iter().flatten() {
                if (o as usize) < world.orgs.len() {
                    refresh_thing(world, Thing::Org(o));
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 0x4E9C40

struct Leaves<'a> {
    world: &'a mut World,
    kingdom: KingdomId,
}

impl aa_economy::tick::TickWorld for Leaves<'_> {
    fn gtid_live(&mut self, gtid: u32) -> Result<bool, aa_economy::EconomyError> {
        Ok(self.world.ids.thing(gtid).is_some())
    }
    fn upkeep_shortage(&mut self, percent: i32) -> Result<(), aa_economy::EconomyError> {
        self.world.books.notices.push(crate::books::Notice::UpkeepShortage { kingdom: self.kingdom, percent });
        Ok(())
    }
    fn upkeep_repaired(&mut self) -> Result<(), aa_economy::EconomyError> {
        self.world.books.notices.push(crate::books::Notice::UpkeepRepaired { kingdom: self.kingdom });
        Ok(())
    }
    fn team_victory_check(&mut self) -> Result<(), aa_economy::EconomyError> {
        crate::victory::team_check(self.world, self.kingdom);
        Ok(())
    }
    fn percentage_victory_check(&mut self) -> Result<(), aa_economy::EconomyError> {
        crate::victory::city_check(self.world, self.kingdom);
        Ok(())
    }
    fn statistics_snapshot(&mut self) -> Result<(), aa_economy::EconomyError> {
        // Reached without the statistics object only: the tick takes the
        // `statistics_snapshot_of` path while it holds it.
        Ok(())
    }
    /// 0x58F530 + 0x45F240 on GKingdom +0x338.
    fn statistics_snapshot_of(&mut self, statistics: &aa_economy::statistics::Statistics) -> Result<(), aa_economy::EconomyError> {
        crate::statistics::take_snapshot(self.world, self.kingdom, statistics);
        Ok(())
    }
}

/// Kingdom `k`'s economy Updatable delivered by the periodic queue 0
/// (0x4E5DF0 registration, Tick 0x4E9C40) with `elapsed_bits` = buckets x
/// step (the tick step).
pub fn kingdom_tick(world: &mut World, k: KingdomId, elapsed_bits: u32) {
    if world.kingdoms.get(k as usize).is_none_or(|x| x.defeated) {
        return;
    }
    let n = world.data.resources.len();
    let seconds = F32Bits(elapsed_bits);
    let world_time = F32Bits(world.clock.begin.0);
    let rate = F32Bits(world.data.rule_ci("ExperienceFactionGainPeriodic").unwrap_or(1.0).to_bits());
    let catalog = catalog(world);
    let limits = limits(world);
    {
        let kb = world.books.kingdom_mut(k, n);
        let state = aa_economy::State {
            raw_provided: bits(&kb.raw_provided[..n]),
            effective_provided: bits(&kb.provided[..n]),
            consumed: bits(&kb.consumed[..n]),
            stockpiled: bits(&kb.stockpiled[..n]),
        };
        let Ok(mut economy) = Economy::new(catalog, state, limits, X87Precision::Double53) else {
            return;
        };
        let mut tick_state = aa_economy::tick::TickState {
            // Kingdom +0x190 (independent) suppresses the overdraw flag.
            suppress_overdrawn: world.kingdoms[k as usize].independent,
            shortage_ratio: F32Bits(kb.shortage_ratio.to_bits()),
            announced_ratio: F32Bits(kb.announced_ratio.to_bits()),
            snapshot_timer: F32Bits(kb.statistics.timer),
        };
        // GKingdom +0x32C leaves the books for the tick: the leaves read the
        // books, and a snapshot is handed the object.
        let mut statistics = world.books.kingdom_mut(k, n).statistics.objects.active.take();
        let mut singles = aa_economy::tick::RecruitSingles { charging: -1, items: Vec::new() };
        // Kingdom +0x230: the Commander of a kingdom with a general.
        let mut commander = world
            .special_ops
            .commanders
            .get(k as usize)
            .filter(|c| c.general.is_some())
            .map(|c| aa_economy::tick::CommanderExperience { balance: F32Bits(c.experience.to_bits()), maximum: F32Bits(c.maximum.to_bits()) });
        let parts = aa_economy::tick::TickParts {
            state: &mut tick_state,
            singles: &mut singles,
            commander: commander.as_mut().map(|experience| aa_economy::tick::CommanderParts {
                experience,
                owner_statistics: if statistics.is_some() { aa_economy::tick::OwnerStatistics::Kingdom } else { aa_economy::tick::OwnerStatistics::Absent },
            }),
            statistics: statistics.as_mut(),
        };
        let input = aa_economy::tick::TickInput { seconds, world_time, commander_experience_rate: rate };
        let mut leaves = Leaves { world, kingdom: k };
        let _ = economy.tick(input, parts, &mut leaves);
        let s = economy.state();
        let kb = world.books.kingdom_mut(k, n);
        kb.statistics.objects.active = statistics;
        kb.statistics.timer = tick_state.snapshot_timer.0;
        for (dst, src) in [
            (&mut kb.raw_provided, &s.raw_provided),
            (&mut kb.provided, &s.effective_provided),
            (&mut kb.consumed, &s.consumed),
            (&mut kb.stockpiled, &s.stockpiled),
        ] {
            for (d, v) in dst.iter_mut().zip(src) {
                *d = f32::from_bits(v.0);
            }
        }
        kb.shortage_ratio = f32::from_bits(tick_state.shortage_ratio.0);
        kb.announced_ratio = f32::from_bits(tick_state.announced_ratio.0);
        if let (Some(e), Some(c)) = (commander, world.special_ops.commanders.get_mut(k as usize)) {
            c.experience = f32::from_bits(e.balance.0);
        }
    }
}

/// Body Updatable 0x562E10 on queue 1: the gate 0x561C60 and supply state 0x4D7CE0,
/// then, out of supply (state 19) while the kingdom's shortage ratio (+0x1F0) is
/// above 0, the shortfall damage 0x562D10 at unit_shortfall_damage_rate (+0x2A8).
pub fn body_tick(world: &mut World, a: ActorId, seconds: f32) {
    if !crate::supply::body_supplies(world, a) {
        return;
    }
    crate::supply::body_supply_tick(world, a);
    if !world.books.out_of_supply(a) {
        return;
    }
    let actor = &world.actors[a as usize];
    let (def, kingdom) = (actor.def, actor.kingdom);
    let ratio = kingdom.and_then(|k| world.books.kingdom(k)).map_or(0.0, |k| k.shortage_ratio);
    if ratio <= 0.0 {
        return;
    }
    let rate = world.data.def(def).unit_shortfall_damage_rate;
    body_shortfall(world, a, rate, seconds, crate::trace::sites::BODY_SHORTFALL);
}

/// 0x562D10(rate, seconds): `base = rate * maximum health * seconds`, one draw, the
/// damage `(u - 0.25) * base + base`, through 0x5625C0.
fn body_shortfall(world: &mut World, a: ActorId, rate: f32, seconds: f32, site: &'static str) {
    let x = &world.actors[a as usize];
    let max = crate::supply::body_health(world, a).map_or_else(
        || crate::production::max_health(world, x.kingdom, x.def),
        |(_, maximum)| maximum,
    );
    // 562D10 stores the base, then keeps the draw and its product at
    // PC53 until the damage record is written (aa_combat::shortfall).
    let base = f64::from((f64::from(seconds) * f64::from(max) * f64::from(rate)) as f32);
    let u = crate::trace::native_unit_f64(world.random_u32_at(site));
    let amount = ((u - 0.25) * base + base) as f32;
    let x = &mut world.actors[a as usize];
    x.health = (x.health - amount).max(0.0);
    world.events.push(Event::Hit { target: a, damage: amount });
}

/// 578660 shortfall attrition of organization `o` in its maintenance tick
/// (`crate::supply::org_maintenance`, `seconds` = its elapsed time; the
/// 57C8E0 gate: supply_used, out of supply, kingdom shortage ratio above
/// zero).
pub fn shortfall(world: &mut World, o: OrgId, seconds: f32) {
    let Some(org) = world.orgs.get(o as usize) else { return };
    if !org.alive {
        return;
    }
    let d = world.data.def(org.def);
    if !d.supply_used || !world.books.org(o).is_some_and(|b| b.out_of_supply) {
        return;
    }
    let ratio = world.books.kingdom(org.kingdom).map_or(0.0, |k| k.shortage_ratio);
    if ratio <= 0.0 {
        return;
    }
    let rate = d.shortfall_damage_rate;
    // 0x578660 visits layout slots, including a captain recruited first
    // into the final slot. Each body gets the draw for its own slot.
    let mut members = org.members.clone();
    members.sort_by_key(|&m| crate::movement::member_slot(world, o, m));
    for m in members {
        let a = &world.actors[m as usize];
        if !a.alive || a.removed {
            continue;
        }
        body_shortfall(world, m, rate, seconds, crate::trace::sites::ORG_SHORTFALL);
    }
}

// The resource order is shared by every kingdom on this map. Resolve it
// once per HUD pass, keeping custom maps with a different order independent.
fn hud_resources(world: &World) -> [Option<usize>; 5] {
    ["money", "ammo", "oil", "unit_limit_provided", "unit_limit_consumed"].map(|id| world.data.resource_index(id))
}

/// Copy the books into `Kingdom` for the HUD: money stock, per-minute net
/// rates (provided - consumed, shortage purchases included) of money, ammo
/// and oil, and the unit limit (provided cap) and units used.
pub fn publish(world: &mut World, k: KingdomId) {
    let resources = hud_resources(world);
    publish_resources(world, k, resources);
}

fn publish_resources(world: &mut World, k: KingdomId, [money, ammo, oil, limit, used]: [Option<usize>; 5]) {
    let Some(kb) = world.books.kingdom(k) else { return };
    let Some(kingdom) = world.kingdoms.get_mut(k as usize) else { return };
    for (slot, i) in [money, ammo, oil].into_iter().enumerate() {
        if let Some(i) = i {
            kingdom.stockpile[slot] = kb.stockpiled.get(i).copied().unwrap_or(0.0);
            kingdom.income[slot] = kb.provided.get(i).copied().unwrap_or(0.0) - kb.consumed.get(i).copied().unwrap_or(0.0);
        }
    }
    kingdom.unit_limit = limit.and_then(|i| kb.provided.get(i).copied()).unwrap_or(0.0);
    kingdom.units_used = used.and_then(|i| kb.consumed.get(i).copied()).unwrap_or(0.0);
}

/// Per-minute (provided, consumed) of one resource for the HUD.
pub fn rates(world: &World, k: KingdomId, resource: &str) -> Option<(f32, f32)> {
    let i = world.data.resource_index(resource)?;
    let kb = world.books.kingdom(k)?;
    Some((kb.provided.get(i).copied()?, kb.consumed.get(i).copied()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{Def, GameData, ResourceDef};
    use crate::world::{Controller, Kingdom};

    #[test]
    fn shortfall_assigns_draws_by_layout_slot_and_rounds_only_the_final_amount() {
        let member = Def { health: 375.0, ..Default::default() };
        let regiment = Def { supply_used: true, shortfall_damage_rate: 0.01, ..Default::default() };
        let data = GameData { defs: vec![member, regiment], ..Default::default() };
        let mut world = World::empty(data.into(), Default::default(), 1);
        let org = crate::production::new_organization(&mut world, 1, 0, glam::Vec2::ZERO, 0.0, None);
        let [captain, tank] = [6, 0].map(|slot| {
            let id = world.spawn_actor(0, Some(0), glam::Vec3::ZERO, 0.0);
            world.actors[id as usize].org = Some(org);
            world.actors[id as usize].slot = Some(slot);
            world.actors[id as usize].health = 107.124245;
            world.orgs[org as usize].members.push(id);
            id
        });
        world.books.org_mut(org).out_of_supply = true;
        world.books.kingdom_mut(0, 0).shortage_ratio = 0.5;
        world.native_rng.state = 0xc7467d75;
        shortfall(&mut world, org, 1.0);
        assert_eq!(world.actors[tank as usize].health.to_bits(), 0x42cea5f2);
        assert_eq!(world.actors[captain as usize].health, 102.41523);
    }

    fn salvage_world() -> World {
        let mut data = GameData::default();
        data.resources.push(ResourceDef {
            id: "money".into(), kind: ResourceKind::Stockpiled, purchase_cost: vec![0.0], limited_by: None, limited_provider: false,
        });
        data.rules.insert("SellFactor".into(), 0.5);
        let construction = 1 << 15; // ConstructionComponent
        for (components, can_sell) in [(construction, true), (construction, false), (0, true)] {
            data.defs.push(Def {
                health: 750., destructible: true, components: components | (1 << ECONOMY_COMPONENT),
                can_sell, cost: [115., 0., 0.], ..Default::default()
            });
        }
        let mut world = World::empty(data.into(), Default::default(), 1);
        world.kingdoms.push(Kingdom {
            id: 0, name: String::new(), nation: String::new(), team: 0, color: [0; 3], controller: Controller::Human,
            stockpile: [0.0; 3], income: [0.0; 3], unit_limit: 0.0, units_used: 0.0, defeated: false, independent: false,
        });
        world
    }

    #[test]
    fn parallel_refresh_keeps_slot_order_including_former_contributors() {
        let mut w = salvage_world();
        for i in 0..850 {
            w.spawn_actor_no_overlaps(0, Some(0), glam::Vec3::X * i as f32, 0.);
        }
        let compare = |w: &World| {
            let serial = changed_contributions(w, false, None);
            let pool = rayon::ThreadPoolBuilder::new().num_threads(3).build().unwrap();
            let sweep = std::sync::atomic::AtomicBool::new(false);
            assert_eq!(serial, pool.install(|| changed_contributions(w, true, Some(&sweep))));
            assert_eq!(sweep.into_inner(), w.books.actors.iter().zip(&w.actors).any(|(b,a)| {
                !b.queue.items.is_empty() && (a.removed || a.kingdom.is_none()
                    || (!a.alive && w.combat.actor(a.id).is_none_or(|s| s.died_at.is_none())))
            }));
        };
        compare(&w);
        refresh(&mut w);
        for actor in w.actors.iter_mut().step_by(11) {
            actor.removed = true;
            actor.kingdom = None;
        }
        for i in (0..w.actors.len()).step_by(13) {
            w.books.actor_mut(i as ActorId).economy.pays = true;
        }
        w.books.actor_mut(11).queue.items.push(Default::default());
        assert!(!changed_contributions(&w, false, None).is_empty());
        compare(&w);
    }

    #[test]
    fn hud_uses_the_maps_resource_order_and_keeps_missing_slots() {
        let mut w = salvage_world();
        std::sync::Arc::make_mut(&mut w.data).resources = ["OIL", "unit_limit_consumed", "money", "unit_limit_provided"]
            .map(|id| ResourceDef {
                id: id.into(), kind: ResourceKind::Stockpiled, purchase_cost: vec![0.; 4], limited_by: None, limited_provider: false,
            }).into();
        w.kingdoms[0].stockpile[1] = 17.;
        w.kingdoms[0].income[1] = 2.;
        w.kingdoms.push(Kingdom { id: 1, ..w.kingdoms[0].clone() });
        for k in 0..2 {
            let kb = w.books.kingdom_mut(k, 4);
            kb.stockpiled = vec![5., 0., 100. + k as f32, 0.];
            kb.provided = vec![9., 0., 60., 80.];
            kb.consumed = vec![6., 11., 12., 0.];
        }
        after_queue(&mut w);
        for k in &w.kingdoms {
            assert_eq!(k.stockpile, [100. + k.id as f32, 17., 5.]);
            assert_eq!(k.income, [48., 2., 3.]);
            assert_eq!((k.unit_limit, k.units_used), (80., 11.));
        }
        w.books.kingdom_mut(1, 4).stockpiled[2] = 225.;
        publish(&mut w, 1);
        assert_eq!(w.kingdoms[1].stockpile, [225., 17., 5.]);
    }

    #[test]
    fn kingdom_tick_keeps_history_and_takes_the_next_snapshot_on_time() {
        let mut w = salvage_world();
        let table = &mut std::sync::Arc::make_mut(&mut w.data).statistics;
        table.production_start = 62;
        table.rate_start = 63;
        table.derived_start = 64;
        table.derived = vec![vec![(63, 2.)], vec![(64, 3.)]];
        crate::statistics::start_world(&mut w);
        w.books.kingdom_mut(0, 1).provided[0] = 10.;
        crate::statistics::start_snapshots(&mut w);
        let kb = w.books.kingdom_mut(0, 1);
        kb.provided[0] = 20.;
        kb.statistics.timer = 59.875_f32.to_bits();
        kingdom_tick(&mut w, 0, 0.0625_f32.to_bits());
        assert_eq!(w.books.kingdom(0).unwrap().statistics.snapshots.len(), 1);
        kingdom_tick(&mut w, 0, 0.0625_f32.to_bits());
        let stats = &w.books.kingdom(0).unwrap().statistics;
        assert_eq!(stats.timer, 0);
        assert_eq!(stats.snapshots.len(), 2);
        assert_eq!(stats.snapshots[0].derived, [20., 60.]);
        assert_eq!(stats.snapshots[1].derived, [40., 120.]);
        assert!(stats.objects.active.is_some());
    }

    #[test]
    fn building_upkeep_begins_on_completion() {
        // Kursk, kingdom 3: ammo use stays at 85 during construction,
        // then rises to 88 as the completed bunker gets its components.
        let mut world = salvage_world();
        std::sync::Arc::make_mut(&mut world.data).defs[0].upkeep_all = vec![3.0];
        let site = world.spawn_construction(0, Some(0), glam::Vec3::ZERO, 0.);
        adjust_consumption(&mut world, 0, &[85.], true);
        refresh(&mut world);
        assert_eq!(rates(&world, 0, "money").unwrap().1, 85.);
        world.books.actor_mut(site).constructing = false;
        refresh(&mut world);
        assert_eq!(rates(&world, 0, "money").unwrap().1, 88.);
    }

    #[test]
    fn structure_death_credits_salvage_to_its_owner_once() {
        // Expanded v16.1 LastFilm_0, kingdom 12, T6030 -> T6031. With no
        // order or queue refund, the mortally hit motor pool (cost 115)
        // credits 58 on top of the ordinary 85/minute income.
        let mut world = salvage_world();
        let building = world.spawn_actor_no_overlaps(0, Some(0), glam::Vec3::ZERO, 0.);
        world.books.kingdom_mut(0, 1).stockpiled[0] = f32::from_bits(0x42de_d402);
        adjust_providers(&mut world, 0, &[85.], true);
        kingdom_tick(&mut world, 0, 0.0625_f32.to_bits());
        crate::combat::script_kill(&mut world, building);
        crate::combat::tick(&mut world);
        assert_eq!(world.kingdoms[0].stockpile[0].to_bits(), 0x4329_80ac);
        refresh(&mut world);
        crate::combat::tick(&mut world);
        assert_eq!(world.books.kingdom(0).unwrap().stockpiled[0].to_bits(), 0x4329_80ac);
    }

    #[test]
    fn pending_death_does_not_refund_a_sale_twice_or_credit_unsellable_actors() {
        let mut world = salvage_world();
        let building = world.spawn_actor_no_overlaps(0, Some(0), glam::Vec3::ZERO, 0.);
        let permanent = world.spawn_actor_no_overlaps(1, Some(0), glam::Vec3::X, 0.);
        let mobile = world.spawn_actor_no_overlaps(2, Some(0), glam::Vec3::Y, 0.);
        for actor in [building, permanent, mobile] {
            crate::combat::script_kill(&mut world, actor);
        }
        crate::player_orders::command(&mut world, &crate::world::Command::Sell { kingdom: 0, building }).unwrap();
        assert_eq!(world.kingdoms[0].stockpile[0], 58.);
        crate::combat::tick(&mut world);
        assert_eq!(world.books.kingdom(0).unwrap().stockpiled[0], 58.);
    }

    #[test]
    fn death_after_kingdom_tick_ends_income_immediately_and_keeps_the_last_credit() {
        let mut data = GameData::default();
        data.resources.push(ResourceDef {
            id: "money".into(), kind: ResourceKind::Stockpiled, purchase_cost: vec![0.0], limited_by: None, limited_provider: false,
        });
        for rate in [60.0, 1000.0] {
            data.defs.push(Def {
                health: 6.0, destructible: true, components: 1 << ECONOMY_COMPONENT, production_all: vec![rate], ..Default::default()
            });
        }
        let mut world = World::empty(data.into(), Default::default(), 1);
        world.kingdoms.push(Kingdom {
            id: 0, name: String::new(), nation: String::new(), team: 0, color: [0; 3], controller: Controller::Human,
            stockpile: [0.0; 3], income: [0.0; 3], unit_limit: 0.0, units_used: 0.0, defeated: false, independent: false,
        });
        world.spawn_actor_no_overlaps(0, Some(0), glam::Vec3::ZERO, 0.0);
        let temporary = world.spawn_actor_no_overlaps(1, Some(0), glam::Vec3::X, 0.0);
        refresh(&mut world);
        kingdom_tick(&mut world, 0, 0.0625_f32.to_bits());
        let stock = world.books.kingdom(0).unwrap().stockpiled[0];
        // 0x4E9C40 rounds the minute fraction to binary32 before multiplying.
        assert_eq!(stock, 1060.0 * (0.0625_f32 / 60.0));
        crate::combat::script_kill(&mut world, temporary);
        crate::combat::tick(&mut world);
        assert_eq!(rates(&world, 0, "money"), Some((60.0, 0.0)));
        assert_eq!(world.kingdoms[0].income[0], 60.0);
        assert_eq!(world.books.kingdom(0).unwrap().stockpiled[0], stock);
        refresh(&mut world);
        kingdom_tick(&mut world, 0, 0.0625_f32.to_bits());
        assert_eq!(world.books.kingdom(0).unwrap().stockpiled[0], stock + 0.0625);
    }
}
