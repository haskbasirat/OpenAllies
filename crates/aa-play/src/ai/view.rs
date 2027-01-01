//! What one computer player looks at during a think: the live organizations,
//! buildings and trucks of every kingdom, with the per-definition tables the
//! SAI valuations read (combat values, property sets). Built from the shared
//! `World` only; nothing here writes the world.
use super::Bound;
use crate::combat;
use crate::data::{DefClass, DefId};
use crate::world::{ActorId, Controller, KingdomId, Order, OrgId, World};
use glam::Vec2;

#[derive(Clone, Debug)]
pub struct OrgView {
    pub id: OrgId,
    /// Index into `World::kingdoms`.
    pub owner: usize,
    pub def: DefId,
    pub pos: Vec2,
    /// `5788B0` current value: members weighted by health.
    pub cv: f32,
    pub health: f32,
    /// Morale / maximum morale (1 when the combat state is not prepared).
    pub morale: f32,
    pub speed: f32,
    pub sight: f32,
    pub engaged: bool,
    pub routing: bool,
    /// HQ organizations (property `hq`) and trucks: not military.
    pub military: bool,
    /// Member truck of an HQ organization (deployable).
    pub truck: Option<ActorId>,
    pub order: Order,
    pub members: usize,
    pub out_of_supply: bool,
    /// A member can build (BuilderComponent): `penalty_to_builder_cv`.
    pub builder: bool,
}

#[derive(Clone, Debug)]
pub struct BuildingView {
    pub id: ActorId,
    pub owner: Option<usize>,
    pub def: DefId,
    pub pos: Vec2,
    pub cv: f32,
    pub health: f32,
    pub city: bool,
    pub recruits: bool,
    pub queue: usize,
    pub supply_range: f32,
    pub radius: f32,
}

/// A static actor the player remembers that no longer stands (the region
/// kingdom record list `+18` read by `7BA1F0`: a target without an actor,
/// "Attack Region (no target -> region #n)" in the original's goal CSV).
#[derive(Clone, Debug)]
pub struct GhostView {
    pub def: DefId,
    pub owner: Option<usize>,
    pub pos: Vec2,
}

#[derive(Clone, Debug)]
pub struct TruckView {
    pub id: ActorId,
    pub owner: usize,
    pub org: Option<OrgId>,
    pub def: DefId,
    pub pos: Vec2,
    pub unpacks_to: DefId,
    pub deploying: bool,
    pub speed: f32,
}

pub struct View<'w> {
    pub world: &'w World,
    pub(super) sites: crate::deploy::SiteSearch<'w>,
    pub(super) placements: Option<&'w crate::movement::PlacementQueries>,
    pub me: usize,
    pub kingdom: KingdomId,
    pub team: u32,
    /// Per kingdom index: hostile to me (relation ENEMY, the player
    /// virtual +140 of 4E52A0) / allied (SELF or FRIEND, virtual +138).
    /// Neutral independents (farms, city blocks) are neither.
    pub hostile: Vec<bool>,
    pub allied: Vec<bool>,
    pub orgs: Vec<OrgView>,
    pub buildings: Vec<BuildingView>,
    pub trucks: Vec<TruckView>,
    /// Remembered static actors of the other sides that are gone.
    pub ghosts: Vec<GhostView>,
    /// Per resource (money, ammo, oil): net income per minute.
    pub income: [f32; 3],
    pub stockpile: [f32; 3],
}

pub fn kingdom_index(world: &World, id: KingdomId) -> Option<usize> {
    world.kingdoms.iter().position(|k| k.id == id)
}

pub fn has(props: &[String], p: &str) -> bool {
    props.iter().any(|q| q.eq_ignore_ascii_case(p))
}

/// 4D0180: a regiment publishes +68 on its maintenance tick. Between
/// updates this may differ from the sum of its individual members' HP.
/// Before the first publication the definition-based estimate is usable.
pub(super) fn published_cv(world: &World, id: OrgId) -> Option<f32> {
    world.combat.org(id).filter(|s| s.initialized && s.maximum_combat_value > 0.0).map(|s| s.current_combat_value)
}

/// The actor's own Performer value can reflect research or experience.
/// 4D0180 adds the live denizen inventory (+10) after weighting the
/// Performer by the body's remaining health.
pub(super) fn actor_cv(world: &World, id: ActorId, fallback: f32) -> f32 {
    let a = &world.actors[id as usize];
    let state = world.combat.actor(id).filter(|s| s.initialized);
    let maximum = state.map(|s| s.max_health).filter(|&m| m > 0.0).unwrap_or(world.data.def(a.def).health);
    let fraction = if maximum > 0.0 { f64::from(a.health) / f64::from(maximum) } else { 1.0 };
    let performer = state.map_or(fallback, |s| s.performer_value);
    let housed = world.books.actor(id).and_then(|b| b.denizen.as_ref()).map_or(0.0, |d| d.value);
    (f64::from(performer) * fraction + f64::from(housed)) as f32
}

impl<'w> View<'w> {
    pub fn build(world: &'w World, bound: &Bound, me: usize) -> Self {
        let kingdom = world.kingdoms[me].id;
        let team = world.kingdoms[me].team;
        let rel = |k: &crate::world::Kingdom| world.books.relation(&world.kingdoms, Some(kingdom), Some(k.id));
        let hostile = world.kingdoms.iter().map(|k| rel(k) == crate::books::ENEMY && !k.defeated).collect();
        let allied: Vec<bool> = world.kingdoms.iter().map(|k| matches!(rel(k), crate::books::SELF | crate::books::FRIEND)).collect();
        let data = &world.data;
        let max_health = |id: ActorId| -> f32 {
            let a = &world.actors[id as usize];
            world.combat.actor(id).filter(|c| c.initialized && c.max_health > 0.0).map(|c| c.max_health).unwrap_or(data.def(a.def).health)
        };
        // 4D0180 of standing actors: Performer +60 (57E430), Defender abilities
        // included; the table of definitions (bound.cv) is +1E4.
        let standing = standing_lookup(world);
        let fog = crate::fog::enabled(world);
        let others = |owner: Option<usize>| owner.is_some_and(|o| o != me && !allied.get(o).copied().unwrap_or(false));
        let organization = |org: &crate::world::Organization| {
            if !org.alive {
                return None;
            }
            let owner = kingdom_index(world, org.kingdom)?;
            if fog && others(Some(owner)) && !crate::fog::org_visible(world, org.id, Some(kingdom)) {
                return None;
            }
            let def = data.def(org.def);
            let published = published_cv(world, org.id);
            let mut cv = published.unwrap_or(0.0);
            let mut hp = 0.0f32;
            let mut speed = f32::MAX;
            let mut sight = 0.0f32;
            let mut sum = Vec2::ZERO;
            let mut members = 0usize;
            let mut truck = None;
            let mut engaged = false;
            let mut builder = def.has_component("BuilderComponent");
            for &m in &org.members {
                let Some(a) = world.actors.get(m as usize).filter(|a| a.alive && !a.removed) else { continue };
                let md = data.def(a.def);
                builder |= md.has_component("BuilderComponent");
                let maxh = max_health(m).max(1e-3);
                if published.is_none() {
                    cv += actor_cv(world, m, standing(a.def));
                }
                hp += (a.health / maxh).clamp(0.0, 1.0);
                if md.speed_max > 0.0 {
                    // 7A1C10 -> 7A1AE0 -> 4CEEA0 reads the organization's
                    // current speed cap, including formation and upgrades.
                    speed = speed.min(crate::movement::actor_max_speed(world, m));
                }
                sight = sight.max(md.sight_range).max(md.detection_range);
                sum += a.pos.truncate();
                members += 1;
                if md.class == Some(DefClass::Truck) && md.unpacks_to.is_some() {
                    truck = Some(m);
                }
                if a.combat.target.is_some() {
                    engaged = true;
                }
            }
            if members == 0 {
                return None;
            }
            let state = world.combat.org(org.id);
            let mut pos = sum / members as f32;
            if let Some(s) = state.filter(|s| s.initialized) {
                // The reactive AI checks actor state 4 and +118 (incoming
                // regiments and defenders). A member's target alone is
                // insufficient while its organization is chasing a goal.
                engaged = s.mind_engaged() || s.is_engaged();
                if s.position != Vec2::ZERO {
                    pos = s.position;
                }
            }
            let morale = match state {
                Some(s) if s.initialized && s.morale_max > 0.0 => (org.morale / s.morale_max).clamp(0.0, 1.0),
                _ => 1.0,
            };
            let props = &bound.props[org.def as usize];
            let military = !has(&def.properties, "hq") && truck.is_none() && !has(props, "economic_truck") && cv > 0.0;
            Some(OrgView {
                id: org.id,
                owner,
                def: org.def,
                pos,
                cv,
                // 4D0230(1): the members' health fractions over the layout's slots, so a
                // regiment still filling up (4 of 9 when it is recruited) counts as hurt: the
                // goal log's Recover 456.1 = (1 - (4/9)^3) * 500 on every fresh regiment.
                health: hp / def.slots.iter().filter(|(s, _)| *s != u32::MAX).count().max(members) as f32,
                morale,
                speed: if speed == f32::MAX { 0.0 } else { speed },
                sight,
                engaged,
                routing: state.is_some_and(|s| s.routing.is_some()),
                military,
                truck,
                order: org.order.clone(),
                members,
                out_of_supply: world.books.org(org.id).is_some_and(|b| b.out_of_supply),
                builder,
            })
        };
        let structures = |actors: &[crate::world::Actor]| {
            let mut buildings = Vec::new();
            let mut trucks = Vec::new();
            for a in actors.iter().filter(|a| a.alive && !a.removed) {
                let def = data.def(a.def);
                match def.class {
                    Some(DefClass::Building | DefClass::Other) => {
                        let city = def.city || has(&def.properties, "property_city");
                        if def.class != Some(DefClass::Building) && !city {
                            continue;
                        }
                        let owner = a.kingdom.and_then(|k| kingdom_index(world, k));
                        let mut pos = a.pos.truncate();
                        if fog && others(owner) {
                            match crate::fog::sighting(world, a.id, Some(kingdom)) {
                                crate::fog::Sighting::Remembered(m) => pos = m.pos.truncate(),
                                crate::fog::Sighting::Hidden if !known_static(world, a.id, kingdom) => continue,
                                _ => {}
                            }
                        }
                        let queue = a.queue.len().max(world.books.actor(a.id).map_or(0, |b| b.queue.items.len()));
                        let radius = def.blocking_size.map_or(4.0, |s| s[0].max(s[1]) * 0.5);
                        buildings.push(BuildingView {
                            id: a.id,
                            owner,
                            def: a.def,
                            pos,
                            cv: actor_cv(world, a.id, standing(a.def)),
                            health: (a.health / max_health(a.id).max(1e-3)).clamp(0.0, 1.0),
                            city,
                            recruits: !def.recruits.is_empty(),
                            queue,
                            supply_range: def.supply_range,
                            radius,
                        });
                    }
                    Some(DefClass::Truck) => {
                        let owner = a.kingdom.and_then(|k| kingdom_index(world, k));
                        let (Some(owner), Some(unpacks_to)) = (owner, def.unpacks_to) else { continue };
                        if fog && others(Some(owner)) && !crate::fog::actor_visible(world, a.id, Some(kingdom)) {
                            continue;
                        }
                        let deploying = truck_deploying(world, a.id);
                        trucks.push(TruckView { id: a.id, owner, org: a.org, def: a.def, pos: a.pos.truncate(), unpacks_to, deploying, speed: def.speed_max });
                    }
                    _ => {}
                }
            }
            (buildings, trucks)
        };
        // All reads use the same world snapshot. Keep each organization's
        // member sums on one worker and concatenate in roster order.
        let (orgs, (buildings, trucks)) = if world.orgs.len() >= 256 && rayon::current_num_threads() > 1 {
            use rayon::prelude::*;
            let meter = crate::perf_trace::BatchMeter::enabled();
            // Bound the number of partial vectors as old slots accumulate.
            // Both branches share the pool and publish in original ID order.
            let lanes = rayon::current_num_threads().min(8);
            let views = rayon::join(|| {
                let batch = world.orgs.len().div_ceil(lanes).max(32);
                let chunks: Vec<_> = world.orgs.par_chunks(batch).map(|chunk| {
                    let make = || chunk.iter().filter_map(organization).collect::<Vec<_>>();
                    match &meter {
                        Some(m) => m.measure(make),
                        None => make(),
                    }
                }).collect();
                let mut orgs = Vec::with_capacity(chunks.iter().map(Vec::len).sum());
                for chunk in chunks {
                    orgs.extend(chunk);
                }
                orgs
            }, || {
                // In long battles the actor array also includes all dead
                // slots. Split its scan and visibility checks independently
                // from the organization scan. Preserve actor ID order.
                if world.actors.len() < 2048 {
                    return structures(&world.actors);
                }
                let batch = world.actors.len().div_ceil(lanes).max(512);
                let chunks: Vec<_> = world.actors.par_chunks(batch).map(|actors| {
                    match &meter {
                        Some(m) => m.measure(|| structures(actors)),
                        None => structures(actors),
                    }
                }).collect();
                let mut buildings = Vec::with_capacity(chunks.iter().map(|(bs, _)| bs.len()).sum());
                let mut trucks = Vec::with_capacity(chunks.iter().map(|(_, ts)| ts.len()).sum());
                for (bs, ts) in chunks {
                    buildings.extend(bs);
                    trucks.extend(ts);
                }
                (buildings, trucks)
            });
            if let Some(m) = meter {
                m.report("ai_view");
            }
            views
        } else {
            (world.orgs.iter().filter_map(organization).collect(), structures(&world.actors))
        };
        // Fog of war (UI/fog owner hook): a computer player knows the other
        // sides' actors as its kingdom sees them. The region target scan
        // `7BB5E0` asks a mobile target (`79E380` of its definition) its
        // visibility (virtual +5C -> +70 `4D3B80`) and a static one virtual
        // +58(player, 1) (`4EE3C0`): visible, else +60 (`4EAB20`): seen by
        // the kingdom's side (+74) and either a static map object
        // (`4EA350`) or remembered (the kingdom's record, `4EA430`). The
        // EXPLORED start (`0x551F90` -> `0x54F400`) explores the map's
        // neutral static objects, so every city is known from the first
        // think while another side's base is known only once seen (the
        // original's goal CSV: five city attack goals at 0.19 s, the
        // enemy Corps HQ first at 270 s). A target it does not see is
        // ordered at its kingdom's record position (`0x7C7C30`/`0x4EA430`).
        let mut ghosts = Vec::new();
        if fog {
            for (id, m) in crate::fog::memories(world, Some(kingdom)) {
                if world.actors.get(id as usize).is_some_and(|a| a.alive && !a.removed) {
                    continue;
                }
                let owner = m.kingdom.and_then(|k| kingdom_index(world, k));
                if others(owner) {
                    ghosts.push(GhostView { def: m.def, owner, pos: m.pos.truncate() });
                }
            }
        }
        let k = &world.kingdoms[me];
        let mut income = k.income;
        if let Some(books) = world.books.kingdom(kingdom) {
            for (i, name) in ["money", "ammo", "oil"].iter().enumerate() {
                if let Some(r) = data.resource_index(name)
                    && let (Some(p), Some(c)) = (books.provided.get(r), books.consumed.get(r))
                {
                    income[i] = p - c;
                }
            }
        }
        View { world, sites: crate::deploy::SiteSearch::new(world), placements: None, me, kingdom, team, hostile, allied, orgs, buildings, trucks, ghosts, income, stockpile: k.stockpile }
    }

    pub fn mine(&self, owner: Option<usize>) -> bool {
        owner == Some(self.me)
    }
    pub fn is_hostile(&self, owner: Option<usize>) -> bool {
        match owner {
            Some(i) => self.hostile.get(i).copied().unwrap_or(false),
            // An unowned side is neutral (the native default relation).
            None => false,
        }
    }
    pub fn computer(&self) -> bool {
        matches!(self.world.kingdoms[self.me].controller, Controller::Computer(_))
    }
}

/// Actor virtual +58 (player, 1): visible, or for a static actor (`4EE3C0`)
/// +60 `4EAB20`: seen by the kingdom's side and a static map object or
/// remembered.
pub(crate) fn knows(world: &World, actor: ActorId, kingdom: crate::world::KingdomId) -> bool {
    match crate::fog::sighting(world, actor, Some(kingdom)) {
        crate::fog::Sighting::Visible | crate::fog::Sighting::Remembered(_) => true,
        crate::fog::Sighting::Hidden => known_static(world, actor, kingdom),
    }
}

fn known_static(world: &World, actor: ActorId, kingdom: KingdomId) -> bool {
    let def = world.data.def(world.actors[actor as usize].def);
    crate::fog::actor_seen(world, actor, Some(kingdom)) && matches!(def.class, Some(DefClass::Building)) && crate::zones::def_detection(def).keeps_memory
}

/// A truck is on its way to unpack or unpacking. An HQ regiment's truck
/// drives under its organization's order (the movement owner resets the
/// organization to Idle when the deploy fails, the truck's own order may
/// still read Deploy).
pub(crate) fn truck_deploying(world: &World, truck: crate::world::ActorId) -> bool {
    let Some(a) = world.actor(truck) else { return false };
    if world.books.actor(truck).is_some_and(|b| b.deploy.is_some()) {
        return true;
    }
    match a.org {
        Some(o) => matches!(world.orgs[o as usize].order, Order::Deploy { .. }),
        None => matches!(a.order, Order::Deploy { .. }),
    }
}

/// The value of a standing actor per definition (`4D0180` reads Performer
/// `+60`, `57E430`: [`combat::performer_values`]), from the combat state once
/// that is prepared.
pub fn standing_values(world: &World) -> Vec<f32> {
    match world.combat.extras.as_ref() {
        Some(e) => e.defs.iter().map(|d| d.performer_value).collect(),
        None => combat::performer_values(&world.data, &combat::Rules::from_data(&world.data)),
    }
}

/// A prepared battle already owns the performer table. Unprepared worlds
/// still need the same fallback calculation once per view.
pub(super) fn standing_lookup(world: &World) -> impl Fn(DefId) -> f32 + '_ {
    let prepared = world.combat.extras.as_deref();
    let fallback = prepared.is_none().then(|| standing_values(world));
    move |d| match prepared {
        Some(e) => e.defs.get(d as usize).map_or(0., |v| v.performer_value),
        None => fallback.as_ref().and_then(|v| v.get(d as usize)).copied().unwrap_or(0.),
    }
}

#[test]
fn performer_lookup_matches_the_full_table_before_and_after_preparation() {
    let (mut world, ..) = super::rai::tests::test_world_and_ai();
    let check = |w: &World| {
        let values = standing_values(w);
        let lookup = standing_lookup(w);
        for (i, v) in values.iter().enumerate() {
            assert_eq!(lookup(i as DefId).to_bits(), v.to_bits());
        }
        assert_eq!(lookup(u32::MAX).to_bits(), 0);
    };
    assert!(world.combat.extras.is_some());
    check(&world);
    world.combat.extras = None;
    check(&world);
}

#[test]
fn parallel_view_keeps_member_values_and_roster_order() {
    use crate::ai::rai::tests::{spawn_org, test_world_and_ai};
    let (mut world, _, _, _, bound, _) = test_world_and_ai();
    for i in 0..271 {
        let pos = Vec2::new((i % 64) as f32, (i / 64) as f32);
        let (org, actor) = spawn_org(&mut world, 3, 1, i % 2, pos);
        world.actors[actor as usize].health = (i % 79 + 1) as f32;
        world.orgs[org as usize].alive = i % 7 != 0;
        if i % 4 == 0 {
            let second = world.spawn_actor(1, Some(i % 2), (pos + Vec2::X).extend(0.), 0.);
            world.actors[second as usize].org = Some(org);
            world.orgs[org as usize].members.push(second);
        }
    }
    use crate::data::Def;
    std::sync::Arc::make_mut(&mut world.data).defs.extend([
        Def { class: Some(DefClass::Building), health: 125., ..Default::default() },
        Def { class: Some(DefClass::Truck), unpacks_to: Some(4), ..Default::default() },
    ]);
    // Include dead slots, several complete actor chunks and a partial tail.
    let template = world.actors[0].clone();
    for id in world.actors.len() as u32..2091 {
        let mut a = template.clone();
        a.id = id;
        a.def = 4 + id % 2;
        a.org = None;
        a.kingdom = Some((id / 2) % 2);
        a.alive = id % 3 == 0;
        a.removed = id % 7 == 0;
        a.pos.x = (id % 128) as f32;
        world.actors.push(a);
    }
    let read = |threads| rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap().install(|| {
        let view = View::build(&world, &bound, 0);
        let orgs = view.orgs.into_iter().map(|o| {
            (o.id, o.owner, o.members, o.pos.to_array().map(f32::to_bits), o.cv.to_bits(), o.health.to_bits(), o.speed.to_bits())
        }).collect::<Vec<_>>();
        let buildings = view.buildings.iter().map(|b| (b.id, b.owner, b.pos.x.to_bits(), b.health.to_bits())).collect::<Vec<_>>();
        let trucks = view.trucks.iter().map(|t| (t.id, t.owner, t.pos.x.to_bits(), t.deploying)).collect::<Vec<_>>();
        (orgs, buildings, trucks)
    });
    let serial = read(1);
    assert!(serial.0.len() > 200 && serial.0.windows(2).all(|w| w[0].0 < w[1].0));
    assert!(serial.1.len() > 200 && serial.1.windows(2).all(|w| w[0].0 < w[1].0));
    assert!(serial.2.len() > 200 && serial.2.windows(2).all(|w| w[0].0 < w[1].0));
    assert_eq!(serial, read(4));
}

#[test]
fn planning_uses_the_active_formation_speed() {
    use crate::ai::rai::tests::{spawn_org, test_world_and_ai};
    use crate::data::{Formation, Modifier};
    let (mut world, _, _, _, bound, _) = test_world_and_ai();
    let data = std::sync::Arc::make_mut(&mut world.data);
    data.defs[1].speed_max = 2.5;
    data.defs[3].formations = vec![Formation { id: "column".into(), ..Default::default() }];
    data.formation_modifiers.insert("column".into(), vec![Modifier {
        kind: "MULTIPLY".into(), attribute: Some("SPEED_MAX".into()), amount: 0.25, ..Default::default()
    }]);
    let (org, _) = spawn_org(&mut world, 3, 1, 0, Vec2::splat(16.));
    world.player_orders.current_formation.insert(org, Some(0));
    assert_eq!(View::build(&world, &bound, 0).orgs[0].speed, 3.125);
    world.player_orders.current_formation.insert(org, None);
    assert_eq!(View::build(&world, &bound, 0).orgs[0].speed, 2.5);
}

/// Combat value table (`4618B0` per definition, organizations summed over
/// their slots) and lower-case property sets (own and members') per def.
pub fn tables(data: &crate::data::GameData) -> (Vec<f32>, Vec<Vec<String>>) {
    let rules = combat::Rules::from_data(data);
    let mut cv = combat::combat_values(data, &rules);
    let mut props: Vec<Vec<String>> = data.defs.iter().map(|d| d.properties.iter().map(|p| p.to_ascii_lowercase()).collect()).collect();
    for (i, def) in data.defs.iter().enumerate() {
        if def.class == Some(DefClass::Organization) && !def.slots.is_empty() {
            cv[i] = def.slots.iter().filter(|(d, _)| (*d as usize) < data.defs.len()).map(|(d, _)| cv[*d as usize]).sum();
            for (d, _) in &def.slots {
                if let Some(member) = data.defs.get(*d as usize) {
                    for p in &member.properties {
                        let p = p.to_ascii_lowercase();
                        if !props[i].contains(&p) {
                            props[i].push(p);
                        }
                    }
                }
            }
        }
    }
    (cv, props)
}
