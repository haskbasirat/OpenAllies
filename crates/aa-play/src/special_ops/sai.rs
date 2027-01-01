//! The computer players' general powers: the GENERAL_POWER goal (type 0x15,
//! vtable A9E9D8) that the SAI goal engine maintains across thinks
//! (`7A4A60` -> `7C40C0`):
//! - `7C40C0`: the Commander's abilities, in order, that the current ego has
//!   a GeneralPower for (ego `+884` by definition);
//! - `7C4490` -> `7C42F0`: shuffle from the first flagged power onward by
//!   squared base priority (SAI RNG `[B36528]+2C`), keeping the previous
//!   order if no power was flagged;
//! - `7C3A60`: in that order while the experience left covers each cost
//!   (`4CDD40`, the first that does not stops it), the power's location
//!   (`4AE190`: NEAR_ACTOR `4AD590`, ON_ACTOR `4AD3F0`, FOG `4AD8C0`) and its
//!   priority (`4AD2B0`: base, then CV `4A8030`, ActorValue `4ACFA0`,
//!   ActorEconomy `4AB560`, EnemyInfluence `4A82B0`, InfluenceRatio
//!   `4A83F0`, TimeSinceExplored `4A85B0`, EconomyGenerated `4AB7A0`; any
//!   factor below its minimum, or the total below the power's, gives 0;
//!   then the fuzzy factor times an SAI draw); the best above zero flags
//!   the power and adds to the goal's priority (`+38`);
//! - `7C3C10`: each flagged power is ordered (`61E270` on its target actor
//!   while it lives, else `61E2B0` at its location) with the attack flare
//!   of its Followup when it has a priority and a duration (`7B0610`, here
//!   the player's region flare `ai::Player::flares`).
//!
//! The loader `4AFD50` reads neither ActorEconomy (its words stay zero, so
//! it adds nothing) nor uses GeneralRequirements (no_*_actors and
//! requires_supply are read but no evaluation consults them). Keep the
//! evaluation order and its draws, then check eligibility before committing
//! to a power and sending troops to follow it up.
//!
//! The leaf values come from the opponent's tables: combat values
//! (`ai::AiState::bound`), the region analysis and its influence
//! (`ai::AiState::regions` / `influence`, mobile and settlement standing for
//! the region record's `+8` / `+14` vectors), the player's region scouting
//! times, and the `4AC240` / `4AAA30` valuations (`ai::value::Val`).
//! Evaluated once per goal-engine think of the player (`ai::Player::ge_count`).
use super::*;
use crate::ai::SaiRng;
use crate::ai::value::Val;
use aa_numeric::math;
use std::cell::OnceCell;

#[derive(Clone, Debug, Default)]
pub struct SaiState {
    /// Goal-engine think count last evaluated, by kingdom.
    seen: Vec<u32>,
    /// Uses issued (for tests and the HUD log).
    pub uses: u64,
}

/// `45D400`: FILD of the signed draw, +2^32 when negative, times binary64
/// 0x3DF0000000100000; extended, never stored.
fn unit(draw: u32) -> f64 {
    f64::from(draw) * f64::from_bits(0x3df0_0000_0010_0000)
}

/// What a flagged power is ordered on.
#[derive(Clone, Copy, Debug)]
enum Place {
    Actor(ActorId),
    Point(Vec2),
}

type PowerOrder = (usize, Place, PowerConfig);

/// 7C40C0 keeps the configured abilities in priority order. The first
/// flagged slot determines which suffix is redrawn on the next think.
#[derive(Clone, Debug, Default)]
pub struct PowerGoal {
    owner: Option<(usize, usize)>,
    order: Vec<usize>,
    first_flagged: Option<usize>,
    prepared: Option<Vec<PowerOrder>>,
}

/// Orders are fixed for a whole decision. Area queries can look up a
/// narrow X interval, but must sum actors in kingdom and roster order.
struct PowerCandidates {
    ordered: Vec<(ActorId, Vec2)>,
    by_x: OnceCell<Vec<(f32, usize)>>,
}

impl PowerCandidates {
    fn within(&self, at: Vec2, radius: f32) -> Vec<ActorId> {
        let r2 = f64::from(radius * radius);
        let scan = || self.ordered.iter().filter_map(|&(id, pos)| {
            (radius < 0.0 || squared(at, pos) <= r2).then_some(id)
        }).collect();
        if self.ordered.len() < 96 || radius < 0.0 || !r2.is_finite() || !at.is_finite() {
            return scan();
        }
        let sorted = self.by_x.get_or_init(|| {
            let mut entries: Vec<_> = self.ordered.iter().enumerate()
                .filter_map(|(i, &(_, pos))| pos.x.is_finite().then_some((pos.x, i)))
                .collect();
            entries.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
            entries
        });
        // The squared radius rounds to f32 before comparison. Use the
        // exact same X difference and square as the final distance test.
        // Computing at.x +/- radius in f32 could reject a boundary point.
        let dx = |x: f32| f64::from(at.x) - f64::from(x);
        let first = sorted.partition_point(|&(x, _)| {
            let d = dx(x);
            d > 0. && d * d > r2
        });
        let last = sorted.partition_point(|&(x, _)| {
            let d = dx(x);
            d >= 0. || d * d <= r2
        });
        if last - first >= self.ordered.len() / 2 {
            return scan();
        }
        let mut hits: Vec<_> = sorted[first..last].iter()
            .filter_map(|&(_, i)| (squared(at, self.ordered[i].1) <= r2).then_some(i))
            .collect();
        hits.sort_unstable();
        hits.into_iter().map(|i| self.ordered[i].0).collect()
    }
}

/// The evaluation context of one player's think.
struct Eval<'a> {
    world: &'a World,
    me: KingdomId,
    player: &'a crate::ai::Player,
    val: Option<&'a Val<'a, 'a, 'a>>,
    rng: &'a mut SaiRng,
    // The world cannot change while this player scores general powers.
    // Build each relation mask only on demand and drop it after the think.
    candidates_by_mask: [OnceCell<PowerCandidates>; 8],
    actor_values: OnceCell<Vec<OnceCell<f32>>>,
}

impl Eval<'_> {
    fn draw(&mut self) -> u32 {
        self.rng.next_u32()
    }

    /// `4A7ED0`: the kingdoms in order whose relation the flags admit
    /// (me +138 allied, owned, me +140 enemy), each with `79EAF0`: the
    /// SAI's actors of the kingdom, organizations as their members, within
    /// `radius` of `at` (all with a negative radius), prepended.
    fn candidates(&self, friendly: bool, hostile: bool, owned: bool, at: Vec2, radius: f32) -> Vec<ActorId> {
        let w = self.world;
        let mask = usize::from(friendly) | (usize::from(hostile) << 1) | (usize::from(owned) << 2);
        let candidates = self.candidates_by_mask[mask].get_or_init(|| {
            let mut out = Vec::new();
            for k in &w.kingdoms {
                let kid = Some(k.id);
                if (friendly && allied(w, Some(self.me), kid)) || (owned && k.id == self.me) || (hostile && enemy(w, Some(self.me), kid)) {
                    // Prepending reverses the roster within each kingdom.
                    out.extend(w.actors.iter().rev()
                        .filter(|a| a.kingdom == kid && a.alive && !a.removed)
                        .map(|a| (a.id, a.pos.truncate())));
                }
            }
            PowerCandidates { ordered: out, by_x: OnceCell::new() }
        });
        candidates.within(at, radius)
    }

    /// `4A6A70`: must_be_friendly (owner +138 me), must_be_enemy (owner
    /// +140 me), must_be_owned.
    fn relation_ok(&self, r: &Requirements, a: ActorId) -> bool {
        let k = self.world.actors[a as usize].kingdom;
        (!r.friendly || allied(self.world, k, Some(self.me))) && (!r.enemy || enemy(self.world, k, Some(self.me))) && (!r.owned || k == Some(self.me))
    }

    /// `4A7B00`: health ratio (`4D0230`) at most max_percent_health; engaged
    /// (actor +100 bit 4 or +118) as required; any one required property.
    fn actor_ok(&self, r: &Requirements, a: ActorId) -> bool {
        let w = self.world;
        if f64::from(r.max_health) < health_ratio(w, a) {
            return false;
        }
        let engaged = engaged(w, a);
        if (r.must_be_engaged && !engaged) || (r.must_not_be_engaged && engaged) {
            return false;
        }
        r.properties.is_empty() || r.properties.iter().any(|p| has_property(w, OpTarget::Actor(a), p))
    }

    /// `4D0180`: the actor's combat value.
    fn cv(&self, a: ActorId) -> f32 {
        let bound = self.val.map_or(&self.world.ai.bound, |v| v.c.bound);
        bound.cv.get(self.world.actors[a as usize].def as usize).copied().unwrap_or(0.0)
    }

    /// `4AC240` (definition, owner, 1, 0, 0, 1, actor).
    fn value(&self, a: ActorId) -> f32 {
        let Some(val) = self.val else { return 0.0 };
        let values = self.actor_values.get_or_init(|| vec![OnceCell::new(); self.world.actors.len()]);
        *values[a as usize].get_or_init(|| {
            let x = &self.world.actors[a as usize];
            let mobile = self.world.data.def(x.def).speed_max > 0.0;
            val.actor_value(x.def, x.kingdom, self.cv(a), mobile, x.pos.truncate(), false)
        })
    }

    /// `4A8030` (CV) / `4ACFA0` (ActorValue): NEAR_ACTOR sums the considered
    /// actors in the ability's area, ON_ACTOR takes the target; each with
    /// the first matching category's multiplier, else the factor's; a zero
    /// multiplier adds nothing. Clamped to a non-negative maximum; None
    /// below the minimum. FOG passes without adding.
    fn actors_factor(&self, f: &Factor, pc: &PowerConfig, area: f32, actor: Option<ActorId>, at: Vec2, cv: bool) -> Option<f32> {
        let worth = |a: ActorId| if cv { self.cv(a) } else { self.value(a) };
        let multiplier = |a: ActorId| f.categories.iter().find(|c| self.relation_ok(c, a) && self.actor_ok(c, a)).map_or(f.multiplier, |c| c.multiplier);
        let mut sum = 0.0f32;
        match pc.location {
            1 => {
                for a in self.candidates(f.consider_friendly, f.consider_enemy, f.consider_owned, at, area) {
                    let m = multiplier(a);
                    if m != 0.0 {
                        sum = (f64::from(worth(a)) * f64::from(m) + f64::from(sum)) as f32;
                    }
                }
            }
            2 => {
                if let Some(a) = actor.filter(|&a| alive(self.world, OpTarget::Actor(a))) {
                    let m = multiplier(a);
                    if m != 0.0 {
                        sum = (f64::from(worth(a)) * f64::from(m)) as f32;
                    }
                }
            }
            _ => return Some(0.0),
        }
        bounded(f, f64::from(sum)).map(|v| v as f32)
    }

    /// The region at a point inside the map (`4282A0`, `7B9300`).
    fn region(&self, at: Vec2) -> Option<u32> {
        let [w, h] = map_extent(self.world);
        if !(at.x >= 0.0 && at.x < w && at.y >= 0.0 && at.y < h) {
            return None;
        }
        let regions = self.val.map(|v| v.c.regions).or(self.world.ai.regions.as_ref())?;
        (!regions.is_empty()).then(|| regions.region_at(at))
    }

    /// The player's region record (`7B9050`): (`7B9600` friendly, `7B9570`
    /// owned, `7B96E0` enemy) mobile and static influence.
    fn influence(&self, region: u32) -> (f64, f64, f64) {
        let inf = self.val.map_or(&self.world.ai.influence, |v| v.c.inf);
        let (mut friendly, mut owned, mut hostile) = (0.0f32, 0.0f32, 0.0f32);
        for k in (0..inf.kingdoms).rev() {
            let kid = Some(k as KingdomId);
            let mobile = inf.at(&inf.mobile, region, k);
            let fixed = inf.at(&inf.settlement, region, k);
            if kid == Some(self.me) {
                owned = mobile + fixed;
            }
            for v in [mobile, fixed] {
                if v > 0.0 {
                    if allied(self.world, Some(self.me), kid) {
                        friendly += v;
                    }
                    if enemy(self.world, Some(self.me), kid) {
                        hostile += v;
                    }
                }
            }
        }
        (f64::from(friendly), f64::from(owned), f64::from(hostile))
    }

    /// `4A82B0`: inside the map, pow(enemy influence, exponent) (0 without
    /// any) times the multiplier, bounded.
    fn enemy_influence(&self, pc: &PowerConfig, at: Vec2) -> Option<f32> {
        let Some(r) = self.region(at) else { return Some(0.0) };
        let f = &pc.enemy_influence;
        let (_, _, hostile) = self.influence(r);
        let v = if hostile as f32 != 0.0 { math::powf(hostile, f64::from(f.exponent)) } else { 0.0 };
        bounded(f, v * f64::from(f.multiplier)).map(|v| v as f32)
    }

    /// `4A83F0`: inside the map, friendly (owned only with
    /// count_owned_only) over enemy influence, stored binary32 (friendly
    /// times 999.99994 without enemies); above one pow with
    /// exponent_over_one, else when not zero with exponent_under_one;
    /// times the multiplier, bounded.
    fn influence_ratio(&self, pc: &PowerConfig, at: Vec2) -> Option<f32> {
        let Some(r) = self.region(at) else { return Some(0.0) };
        let f = &pc.influence_ratio;
        let (friendly, owned, hostile) = self.influence(r);
        let mine = if f.count_owned_only { owned } else { friendly };
        let ratio = if hostile != 0.0 { (mine / hostile) as f32 } else { (mine * f64::from(f32::from_bits(0x4479_ffff))) as f32 };
        let shaped = if ratio > 1.0 {
            math::powf(f64::from(ratio), f64::from(f.exponent_over_one))
        } else if ratio != 0.0 {
            math::powf(f64::from(ratio), f64::from(f.exponent_under_one))
        } else {
            0.0
        };
        bounded(f, shaped * f64::from(f.multiplier)).map(|v| v as f32)
    }

    /// `4A85B0`: inside the map, (GWorld+0xE0 - the region's explored time
    /// `7B8F00`) times the multiplier, bounded.
    fn time_since_explored(&self, pc: &PowerConfig, at: Vec2) -> Option<f32> {
        let Some(r) = self.region(at) else { return Some(0.0) };
        let f = &pc.time_since_explored;
        let seen = self.player.scouted.get(r as usize).copied().filter(|t| t.is_finite()).unwrap_or(0.0);
        bounded(f, (f64::from(native_now(self.world)) - f64::from(seen)) * f64::from(f.multiplier)).map(|v| v as f32)
    }

    /// `4AB7A0`: the `4AAA30` value of the resource amounts times the
    /// multiplier; None below the minimum (no maximum).
    fn economy_generated(&self, pc: &PowerConfig) -> Option<f32> {
        let f = &pc.economy_generated;
        let v = match self.val {
            Some(val) => {
                let n = self.world.data.resources.len();
                let mut delta = vec![0.0f32; n];
                for (id, amount) in &f.resources {
                    if let Some(i) = self.world.data.resource_index(id).filter(|&i| i < n) {
                        delta[i] = *amount;
                    }
                }
                val.econ_value(&delta, &val.income)
            }
            None => 0.0,
        };
        let v = f64::from(v) * f64::from(f.multiplier);
        (v >= f64::from(f.minimum)).then_some(v as f32)
    }

    /// `4AD2B0`: the base plus every factor (stored binary32 after each);
    /// 0 when a factor fails or the total is below the minimum; then the
    /// fuzzy factor times an SAI unit draw.
    fn priority(&mut self, op: &SpecialOp, pc: &PowerConfig, actor: Option<ActorId>, at: Vec2) -> f32 {
        let area = op.area;
        let mut total = pc.base;
        let add = |total: &mut f32, v: Option<f32>| -> bool {
            match v {
                Some(v) => {
                    *total = (f64::from(v) + f64::from(*total)) as f32;
                    true
                }
                None => false,
            }
        };
        if !add(&mut total, self.actors_factor(&pc.cv, pc, area, actor, at, true))
            || !add(&mut total, self.actors_factor(&pc.actor_value, pc, area, actor, at, false))
            // 4AB560 ActorEconomy: not loaded by 4AFD50, adds 0.
            || !add(&mut total, self.enemy_influence(pc, at))
            || !add(&mut total, self.influence_ratio(pc, at))
            || !add(&mut total, self.time_since_explored(pc, at))
            || !add(&mut total, self.economy_generated(pc))
        {
            return 0.0;
        }
        if total < pc.minimum {
            return 0.0;
        }
        let u = unit(self.draw());
        (u * f64::from(pc.fuzzy) + f64::from(total)) as f32
    }

    /// `4AD3F0` ON_ACTOR: the visible (virtual +58) live candidates of the
    /// Location requirements; the best priority above zero.
    fn on_actor(&mut self, op: &SpecialOp, pc: &PowerConfig) -> (f32, Option<Place>) {
        let r = &pc.actor_requirements;
        let mut best = 0.0f32;
        let mut place = None;
        for a in self.candidates(r.friendly, r.enemy, r.owned, Vec2::splat(-1.0), -1.0) {
            if !crate::ai::view::knows(self.world, a, self.me) || !alive(self.world, OpTarget::Actor(a)) {
                continue;
            }
            if !self.relation_ok(r, a) || !self.actor_ok(r, a) {
                continue;
            }
            let at = self.world.actors[a as usize].pos.truncate();
            let p = self.priority(op, pc, Some(a), at);
            // The AI profile's location filter can be broader than the
            // power's legal targets. Don't let an invalid winner hide a
            // lower-scoring valid target.
            if best < p && eligible(self.world, self.me, op, OpTarget::Actor(a)) {
                best = p;
                place = Some(Place::Actor(a));
            }
        }
        (best, place)
    }

    /// `4AD590` NEAR_ACTOR: around each visible live candidate,
    /// num_candidates points in a direction of the `[B39AF8]` table (draw %
    /// 2048) at a unit draw times the radius; for a summoning ability the
    /// spot must be open (`554500` within twice the candidate's radius,
    /// which may move it); inside the map; the best priority above zero.
    fn near_actor(&mut self, op: &SpecialOp, pc: &PowerConfig) -> (f32, Option<Place>) {
        let r = &pc.actor_requirements;
        let mut best = 0.0f32;
        let mut place = None;
        let summon = op.summon().and_then(|s| self.world.data.find(&s.object));
        // A general scores many candidate points in the same immutable
        // world. Share one ordered snapshot across all their ring searches.
        let blockers = OnceCell::<Vec<SpotBlocker>>::new();
        let [width, height] = map_extent(self.world);
        for a in self.candidates(r.friendly, r.enemy, r.owned, Vec2::splat(-1.0), -1.0) {
            if !crate::ai::view::knows(self.world, a, self.me) || !alive(self.world, OpTarget::Actor(a)) {
                continue;
            }
            if !self.relation_ok(r, a) || !self.actor_ok(r, a) {
                continue;
            }
            let count = pc.candidates as f32;
            if count <= 0.0 {
                continue;
            }
            let origin = self.world.actors[a as usize].pos.truncate();
            let actor_radius = self.world.data.def(self.world.actors[a as usize].def).blocking_size.map_or(0.0, |s| s[0]);
            let mut i = 0i32;
            while (i as f32) < count {
                i += 1;
                let [dx, dy] = aa_movement::formation::random_direction(self.draw());
                let distance = unit(self.draw()) * f64::from(pc.radius);
                let y_offset = (f64::from(dy) * distance) as f32;
                let mut at = Vec2::new((distance * f64::from(dx) + f64::from(origin.x)) as f32, (f64::from(y_offset) + f64::from(origin.y)) as f32);
                if let Some(def) = summon {
                    let list = blockers.get_or_init(|| spot_blockers(self.world).collect());
                    if !open_position_within(self.world, def, &mut at, actor_radius + actor_radius, Some(list)) {
                        continue;
                    }
                }
                if !(at.x >= 0.0 && at.x < width && at.y >= 0.0 && at.y < height) {
                    continue;
                }
                let p = self.priority(op, pc, None, at);
                if best < p {
                    best = p;
                    place = Some(Place::Point(at));
                }
            }
        }
        (best, place)
    }

    /// `4AD8C0` FOG: the centre of every region of the primary island; the
    /// best priority above zero.
    fn fog(&mut self, op: &SpecialOp, pc: &PowerConfig) -> (f32, Option<Place>) {
        let world = self.world;
        let Some(regions) = self.val.map(|v| v.c.regions).or(world.ai.regions.as_ref()) else { return (0.0, None) };
        let Some(primary) = regions.primary else { return (0.0, None) };
        let centers: Vec<Vec2> = (0..regions.len()).filter(|&r| regions.island[r] == primary).map(|r| regions.centers[r]).collect();
        let mut best = 0.0f32;
        let mut place = None;
        for at in centers {
            let p = self.priority(op, pc, None, at);
            if best < p {
                best = p;
                place = Some(Place::Point(at));
            }
        }
        (best, place)
    }

    /// `4AE190`.
    fn locate(&mut self, op: &SpecialOp, pc: &PowerConfig) -> (f32, Option<Place>) {
        match pc.location {
            1 => self.near_actor(op, pc),
            2 => self.on_actor(op, pc),
            3 => self.fog(op, pc),
            _ => (0.0, None),
        }
    }
}

/// A factor's maximum (when not negative and not above the value) and
/// minimum (None below it).
fn bounded(f: &Factor, mut v: f64) -> Option<f64> {
    if f.maximum >= 0.0 && f64::from(f.maximum) <= v {
        v = f64::from(f.maximum);
    }
    (v >= f64::from(f.minimum)).then_some(v)
}

/// Engaged: the actor attacks (actor +100 bit 4, +118), or its regiment is
/// engaging or engaged.
fn engaged(world: &World, a: ActorId) -> bool {
    if let Some(o) = world.actors[a as usize].org
        && let Some(s) = world.combat.org(o)
        && (s.engaging() || !s.engaged_by.is_empty())
    {
        return true;
    }
    world.actors[a as usize].combat.target.is_some()
}

/// `4D0230(1)`: a body's health over its maximum (extended).
fn health_ratio(world: &World, a: ActorId) -> f64 {
    let x = &world.actors[a as usize];
    let max = world.combat.actor(a).map(|c| c.max_health).filter(|&m| m > 0.0).unwrap_or(world.data.def(x.def).health);
    if max > 0.0 { f64::from(x.health) / f64::from(max) } else { 0.0 }
}

/// `7C42F0` from index 0: weights base² (binary32), their binary32 sum;
/// for each place a unit SAI draw times the sum (binary64) walks the
/// weights from it while each is below the rest, the found power swaps
/// in, the sum loses its weight.
fn ping_pong(list: &mut [(usize, PowerConfig)], rng: &mut SaiRng) {
    let n = list.len();
    if n < 2 {
        return;
    }
    let mut weights: Vec<f32> = Vec::with_capacity(n);
    let mut total = 0.0f32;
    for (_, p) in list.iter() {
        let w = p.base * p.base;
        weights.push(w);
        total += w;
    }
    for start in 0..n {
        let mut r = unit(rng.next_u32()) * f64::from(total);
        let mut j = start;
        if f64::from(weights[start]) < r {
            loop {
                r -= f64::from(weights[j]);
                if j + 1 >= n {
                    break;
                }
                j += 1;
                if f64::from(weights[j]) >= r {
                    break;
                }
            }
            if j != start {
                list.swap(start, j);
                weights.swap(start, j);
            }
        }
        total -= weights[start];
    }
}

/// 7C4490 resets the flags and redraws only the suffix starting at the
/// first previously flagged power. On creation 7C40C0 sets flag zero.
pub(crate) fn prepare_goal(val: &Val<'_, '_, '_>, player: &mut crate::ai::Player, rng: &mut SaiRng) {
    player.powers = plan(val.c.view.world, player, val.c.ego, Some(val), rng);
}

fn plan(world: &World, player: &crate::ai::Player, ego: &crate::ai::data::Ego, val: Option<&Val<'_, '_, '_>>, rng: &mut SaiRng) -> PowerGoal {
    let empty = || PowerGoal { prepared: Some(Vec::new()), ..Default::default() };
    let Some(data) = world.special_ops.data.as_ref() else { return empty() };
    let Some(c) = world.special_ops.commanders.get(player.kingdom as usize) else { return empty() };
    let Some(gi) = c.general else { return empty() };
    let general = &data.generals[gi];
    let owner = Some((gi, player.ego));
    let powers = data.powers(&ego.ids);
    let previous = &player.powers;
    let configured = |i: usize| {
        let ability = general.abilities.get(i)?;
        powers.iter().find(|p| p.ability.eq_ignore_ascii_case(&ability.id)).map(|p| (i, p.clone()))
    };
    let (mut list, start): (Vec<_>, _) = if owner == previous.owner {
        (previous.order.iter().copied().filter_map(configured).collect(), previous.first_flagged)
    } else {
        ((0..general.abilities.len()).filter_map(configured).collect(), Some(0))
    };
    if let Some(start) = start && let Some(suffix) = list.get_mut(start..) {
        ping_pong(suffix, rng);
    }
    let mut eval = Eval {
        world, me: player.kingdom, player, val, rng,
        candidates_by_mask: Default::default(), actor_values: OnceCell::new(),
    };
    let orders = decide(&mut eval, general, &list, c.experience);
    let first_flagged = orders.first().and_then(|(a, _, _)| list.iter().position(|(id, _)| id == a));
    PowerGoal { owner, order: list.iter().map(|(a, _)| *a).collect(), first_flagged, prepared: Some(orders) }
}

pub fn think(world: &mut World) {
    let Some(ai) = world.ai.data.clone() else { return };
    let players: Vec<(usize, KingdomId, usize, u32)> = world.ai.players.iter().enumerate().map(|(i, p)| (i, p.kingdom, p.ego, p.ge_count)).collect();
    let now = world.time;
    for (pi, kingdom, ego, ge) in players {
        let i = kingdom as usize;
        if world.special_ops.sai.seen.len() <= i {
            world.special_ops.sai.seen.resize(i + 1, 0);
        }
        if world.special_ops.sai.seen[i] == ge {
            continue;
        }
        world.special_ops.sai.seen[i] = ge;
        if world.kingdoms.iter().find(|k| k.id == kingdom).is_none_or(|k| k.defeated) {
            continue;
        }
        // An independent caller can advance the goal count without
        // invoking the main goal engine. Evaluate it here only in that case.
        if world.ai.players[pi].powers.prepared.is_none() {
            let Some(ego) = ai.egos.get(ego) else { continue };
            let mut rng = world.ai.rng.unwrap_or_else(|| SaiRng::from_seed(world.ai.seed));
            let goal = standalone(world, pi, kingdom, ego, &mut rng);
            world.ai.players[pi].powers = goal;
            world.ai.rng = Some(rng);
        }
        let orders = world.ai.players[pi].powers.prepared.take().unwrap_or_default();
        // 7C3C10: order each flagged power, then its Followup flare.
        for (a, place, pc) in orders {
            let (target, at) = match place {
                Place::Actor(x) => {
                    if !world.actors.get(x as usize).is_some_and(|y| !y.removed) {
                        continue;
                    }
                    if !world.actors[x as usize].alive {
                        continue;
                    }
                    (AbilityTarget::Actor(x), world.actors[x as usize].pos.truncate())
                }
                Place::Point(p) => (AbilityTarget::Point(p), p),
            };
            // A unique summon may still be alive, or a target may have
            // become ineligible. A refused power must not create an attack
            // flare. The ordinary delivery check still runs next tick.
            let mut actor = match target {
                AbilityTarget::Actor(id) => Some(OpTarget::Actor(id)),
                AbilityTarget::Point(_) => None,
            };
            if admit_with(world, kingdom, a, &mut actor, false).is_err() {
                continue;
            }
            super::use_from_sai(world, kingdom, a, target);
            world.special_ops.sai.uses += 1;
            if pc.flare_priority != 0.0
                && pc.flare_duration > 0.0
                && let Some(r) = world.ai.regions.as_ref().map(|r| r.region_at(at))
            {
                // 7C3E34/7C3E44: even the actor power passes a null target
                // to 7B0610. It marks the actor's position at cast time.
                crate::ai::goals::add_flare(
                    &mut world.ai.players[pi],
                    crate::ai::goals::Key::Attack(r),
                    pc.flare_priority,
                    now + pc.flare_duration,
                );
            }
        }
    }
}

fn standalone(world: &World, pi: usize, me: KingdomId, ego: &crate::ai::data::Ego, rng: &mut SaiRng) -> PowerGoal {
    let player = &world.ai.players[pi];
    let view;
    let census;
    let ctx;
    let val;
    let valuation = match (world.ai.regions.as_ref(), crate::ai::view::kingdom_index(world, me)) {
        (Some(regions), Some(index)) => {
            view = crate::ai::view::View::build(world, &world.ai.bound, index);
            ctx = crate::ai::goals::Ctx { view: &view, bound: &world.ai.bound, ego, regions, inf: &world.ai.influence, now: world.time };
            census = crate::ai::value::Census::build(&ctx);
            val = Val::new(&ctx, &census);
            Some(&val)
        }
        _ => None,
    };
    plan(world, player, ego, valuation, rng)
}

#[test]
fn summon_snapshot_keeps_exact_contacts_and_first_free_ring_point() {
    use crate::data::Def;
    let circle = Def {
        health: 10., blocking: true, blocking_shape: Some("circle".into()),
        blocking_size: Some([1., 1.]), ..Default::default()
    };
    let rect = Def { blocking_shape: Some("Box".into()), blocking_size: Some([4., 2.]), ..circle.clone() };
    let data = GameData { defs: vec![circle, rect], ..Default::default() };
    let mut map = crate::map::GameMap { width: 32, height: 32, cell_size: 1., flags: vec![0; 1024], ..Default::default() };
    map.flags[24 * 32 + 24] = crate::map::BLOCKED;
    let mut world = World::empty(data.into(), map.into(), 1);
    for (def, x) in [(0, 8.), (1, 18.), (0, 27.), (1, 4.)] {
        world.spawn_actor_no_overlaps(def, None, Vec2::new(x, 10.).extend(0.), 0.);
    }
    world.actors[2].alive = false;
    world.actors[3].removed = true;
    let blockers: Vec<_> = spot_blockers(&world).collect();
    assert_eq!(blockers.len(), 2);
    for (x, expected) in [(4., true), (8., false), (10., true), (15., true), (16., false), (21., true), (27., true)] {
        assert_eq!(spot_open_in(&world, 0, Vec2::new(x, 10.), Some(&blockers)), expected);
    }
    for def in [0, 1] {
        for x in 0..32 {
            for y in [0., 9.5, 10., 11., 24., 31.] {
                let mut live = Vec2::new(x as f32, y);
                let mut cached = live;
                let found = open_position_within(&world, def, &mut live, 5., None);
                assert_eq!(open_position_within(&world, def, &mut cached, 5., Some(&blockers)), found);
                assert_eq!(cached.to_array().map(f32::to_bits), live.to_array().map(f32::to_bits));
            }
        }
    }
}

#[test]
fn indexed_area_queries_match_roster_order_at_float_boundaries() {
    let mut ordered = vec![
        (1008, Vec2::new(3., 4.)),
        (1001, Vec2::new(-5., 0.)),
        (1007, Vec2::new(-0., 0.)),
        (1003, Vec2::ZERO),
        (1006, Vec2::new(5., 0.)),
        (1002, Vec2::new(f32::from_bits(5f32.to_bits() + 1), 0.)),
        (1010, Vec2::new(f32::NAN, 0.)),
        (1011, Vec2::new(2., f32::INFINITY)),
        (1012, Vec2::new(f32::NEG_INFINITY, 0.)),
    ];
    // The roster position, actor ID and sorted X need not agree.
    ordered.extend((0..751u32).map(|i| {
        (750 - i, Vec2::new((37 * i % 523) as f32 - 260., (71 * i % 29) as f32 - 13.))
    }));
    let index = PowerCandidates { ordered, by_x: OnceCell::new() };
    for at in [Vec2::ZERO, Vec2::new(71., 4.), Vec2::new(-112.25, 0.5), Vec2::splat(f32::NAN)] {
        for radius in [-1., -0., 0., 0.25, 5., 30., 700., f32::MAX, f32::INFINITY, f32::NAN] {
            let expected: Vec<_> = index.ordered.iter().filter_map(|&(id, pos)| {
                (radius < 0. || squared(at, pos) <= f64::from(radius * radius)).then_some(id)
            }).collect();
            assert_eq!(index.within(at, radius), expected, "{at:?} {radius}");
        }
    }
    assert!(index.by_x.get().is_some());
}

#[test]
fn cached_power_candidates_keep_order_radius_and_random_stream() {
    let data = GameData { defs: vec![crate::data::Def { health: 10., ..Default::default() }], ..Default::default() };
    let map = crate::map::GameMap { width: 32, height: 32, cell_size: 1., flags: vec![0; 1024], ..Default::default() };
    let mut world = World::empty(data.into(), map.into(), 1);
    for (id, team) in [(0, 0), (1, 1), (2, 0)] {
        world.kingdoms.push(crate::world::Kingdom {
            id, team, name: format!("k{id}"), nation: "rus".into(), color: [0; 3],
            controller: crate::world::Controller::Human, stockpile: [0.; 3], income: [0.; 3],
            unit_limit: 0., units_used: 0., defeated: false, independent: false,
        });
    }
    for (i, owner) in [Some(0), Some(1), Some(2), None, Some(1), Some(0), Some(1), Some(2)].into_iter().enumerate() {
        let pos = Vec2::new(10. + i as f32, 10.);
        world.spawn_actor_no_overlaps(0, owner, pos.extend(0.), 0.);
    }
    world.actors[1].alive = false;
    world.actors[5].removed = true;
    let player = crate::ai::Player::default();
    let mut rng = SaiRng::from_seed(123);
    let original = rng.state;
    let eval = Eval {
        world: &world, me: 0, player: &player, val: None, rng: &mut rng,
        candidates_by_mask: Default::default(), actor_values: OnceCell::new(),
    };
    for mask in 0..8 {
        let (friendly, hostile, owned) = (mask & 1 != 0, mask & 2 != 0, mask & 4 != 0);
        for radius in [-1f32, 0., 2., 3., 20., f32::NAN] {
            let at = Vec2::new(14., 10.);
            let mut expected = Vec::new();
            for k in &world.kingdoms {
                let kid = Some(k.id);
                if (friendly && allied(&world, Some(0), kid)) || (owned && k.id == 0) || (hostile && enemy(&world, Some(0), kid)) {
                    let mut list: Vec<_> = world.actors.iter()
                        .filter(|a| a.kingdom == kid && a.alive && !a.removed)
                        .filter(|a| radius < 0. || squared(at, a.pos.truncate()) <= f64::from(radius * radius))
                        .map(|a| a.id).collect();
                    list.reverse();
                    expected.extend(list);
                }
            }
            assert_eq!(eval.candidates(friendly, hostile, owned, at, radius), expected);
        }
    }
    assert_eq!(eval.rng.state, original);
}

/// 7C3A60: in priority order, while experience covers the cost.
fn decide(eval: &mut Eval<'_>, general: &General, list: &[(usize, PowerConfig)], balance: f32) -> Vec<PowerOrder> {
    let mut left = balance;
    let mut out = Vec::new();
    for (a, pc) in list {
        let op = &general.abilities[*a];
        // 4CDD40: the integer cost as a float.
        if left < op.cost {
            break;
        }
        left -= op.cost;
        let (best, place) = eval.locate(op, pc);
        if best > 0.0
            && let Some(place) = place
        {
            out.push((*a, place, pc.clone()));
        }
    }
    out
}
