//! Bind the live strategic AI to 52BB40 / 52A930. Recovery shares the
//! rout placement rules but takes draws exclusively from the SAI stream.
use super::{ActorId, Ctx, OrgView, SaiRng};
use crate::world::World;
use crate::{books, ids, supply, zones};
use aa_mind::recover_select::{self, RecoverWorld, SupplyComponent, SupplyThing};
use aa_mind::rout_score::{self, RoutWorld, SupplySource};
use aa_movement::formation;
use aa_numeric::{Binary, Precision};
use glam::Vec2;

fn bits(p: Vec2) -> [u32; 2] {
    p.to_array().map(f32::to_bits)
}

fn point(b: [u32; 2]) -> Vec2 {
    Vec2::from_array(b.map(f32::from_bits))
}

/// The supplied radius can remain positive while a besieged or unfinished
/// source has no active zone. 58AC70 tests the first zone entry itself.
pub(super) fn active_source(c: &Ctx<'_, '_>, id: ActorId) -> bool {
    let w = c.view.world;
    let Some(a) = w.actor(id).filter(|a| a.alive) else { return false };
    if !matches!(crate::setup::relation(w, Some(c.view.kingdom), a.kingdom), books::SELF | books::FRIEND) {
        return false;
    }
    match w.fog.engine.as_ref() {
        Some(e) => e.supply_zone(id).is_some_and(|z| z.active()),
        None => w.data.def(a.def).supply_range > 0.0 && !w.books.actor(id).is_some_and(|b| b.constructing),
    }
}

pub(super) fn supply_exists(c: &Ctx<'_, '_>) -> bool {
    let w = c.view.world;
    if w.fog.engine.is_none() {
        return c.view.buildings.iter().any(|b| active_source(c, b.id));
    }
    w.kingdoms.iter().zip(&c.view.allied).any(|(k, &allied)| {
        allied && supply::registered_sources(w, k.id).any(|id| active_source(c, id))
    })
}

/// 54F8B0 with a null subject reads the tile's shared supply mask.
pub(in crate::ai) fn friendly_supply(c: &Ctx<'_, '_>, at: Vec2) -> bool {
    let w = c.view.world;
    let Some((x, y)) = w.map.cell_of(at) else { return false };
    if let Some(e) = w.fog.engine.as_ref() {
        return e.map.tiles.get((x + w.map.width * y) as usize).is_some_and(|t| {
            aa_zones::query::supply_shared(t.supply, e.kingdom(c.view.kingdom))
        });
    }
    c.view.buildings.iter().any(|b| active_source(c, b.id) && b.pos.distance_squared(at) < b.supply_range * b.supply_range)
}

struct Host<'a, 'b, 'w> {
    c: &'a Ctx<'b, 'w>,
    rng: &'a mut SaiRng,
    leader: ActorId,
    // For a world without an installed tile index, retain the position
    // of the candidate for the direct supply-distance check.
    candidate: Vec2,
}

/// Read the zone's actor directly without taking the engine out of the
/// world. Entry keys distinguish organizations from lone actors.
fn zone_owner(w: &World, key: u32) -> Option<u32> {
    if key & zones::ORG != 0 {
        w.orgs.get(((key & !zones::ORG) - 1) as usize).map(|o| o.kingdom)
    } else {
        w.actor(key.checked_sub(1)?)?.kingdom
    }
}

impl RoutWorld for Host<'_, '_, '_> {
    fn actor_position(&mut self, gtid: u32) -> aa_mind::Result<Option<[u32; 2]>> {
        let w = self.c.view.world;
        Ok(match w.ids.thing(gtid) {
            Some(ids::Thing::Actor(a)) => w.actor(a).map(|a| bits(a.pos.truncate())),
            Some(ids::Thing::Org(o)) => w.orgs.get(o as usize).map(|o| bits(o.anchor)),
            _ => None,
        })
    }

    fn angle(&mut self, from: [u32; 2], to: [u32; 2], p: Precision) -> aa_mind::Result<Binary> {
        rout_score::native_angle(from, to, p)
    }

    fn owner(&mut self) -> aa_mind::Result<u32> {
        Ok(self.c.view.kingdom)
    }

    fn zone(&mut self, tile: i32, owner: u32, kind: u32) -> aa_mind::Result<u32> {
        let w = self.c.view.world;
        let Some(e) = w.fog.engine.as_ref() else { return Ok(0) };
        let Some(t) = e.map.tiles.get(tile as usize) else { return Ok(0) };
        let mut entries = e.map.pool.iter(t.set).map_err(|err| aa_mind::Error::World(err.to_string()))?;
        let found = entries.find(|z| {
            z.flags & aa_zones::query::type_mask(kind) != 0 &&
                crate::setup::relation(w, zone_owner(w, z.actor), Some(owner)) == books::ENEMY
        });
        Ok(found.map_or(0, |z| z.actor))
    }

    fn friendly_zone(&mut self, tile: i32, owner: u32, organization: bool) -> aa_mind::Result<bool> {
        let w = self.c.view.world;
        let Some(e) = w.fog.engine.as_ref() else { return Ok(friendly_supply(self.c, self.candidate)) };
        let Some(t) = e.map.tiles.get(tile as usize) else { return Ok(false) };
        if !organization {
            return Ok(aa_zones::query::supply_shared(t.supply, e.kingdom(owner)));
        }
        let mut entries = e.map.pool.iter(t.set).map_err(|err| aa_mind::Error::World(err.to_string()))?;
        let subject = w.actors[self.leader as usize].org.map(zones::org_key);
        Ok(entries.any(|z| z.flags & 1 != 0 && Some(z.actor) != subject &&
            matches!(crate::setup::relation(w, zone_owner(w, z.actor), Some(owner)), books::SELF | books::FRIEND)))
    }

    fn kingdom_allied(&mut self, slot: usize, _: u32) -> aa_mind::Result<bool> {
        Ok(self.c.view.allied[slot])
    }

    fn random(&mut self) -> aa_mind::Result<u32> {
        Ok(self.rng.next_u32())
    }
}

impl RecoverWorld for Host<'_, '_, '_> {
    fn organization_virtual_4(&mut self) -> aa_mind::Result<()> {
        Ok(())
    }

    fn recover_kingdom_allied(&mut self, slot: usize, owner: u32) -> aa_mind::Result<bool> {
        self.kingdom_allied(slot, owner)
    }

    fn find_open_position(&mut self, position: &mut [u32; 2], radius: u32) -> aa_mind::Result<bool> {
        if let Some(queries) = self.c.view.placements {
            return Ok(queries.nearest(self.c.view.world, self.leader, position, radius).unwrap_or(false));
        }
        self.candidate = point(*position);
        Ok(self.c.view.world.map.cell_of(self.candidate).is_some() && self.c.land(self.candidate))
    }
}

pub(super) fn recover_point(c: &Ctx<'_, '_>, o: &OrgView, goal_region: Option<u32>, rng: &mut SaiRng) -> Option<(Vec2, ActorId)> {
    let w = c.view.world;
    let leader = crate::movement::pick_leader(&w.movement, w, o.id)?;
    let rule = |name: &str, default: f32| super::super::svar(w, name, default).to_bits();
    let weights = rout_score::Weights {
        base_value: rule("RecoverBaseValue", 201.0),
        factor_enemy_dist: rule("RecoverFactorEnemyDist", 0.0),
        factor_enemy_dist_cap: rule("RecoverFactorEnemyDistCap", 0.0),
        factor_enemy_angle: rule("RecoverFactorEnemyAngle", 1.0),
        factor_moved_dist: rule("RecoverFactorMovedDist", 1.0),
        factor_moved_dist_cap: rule("RecoverFactorMovedDistCap", 200.0),
        factor_supply_dist: rule("RecoverFactorSupplyDist", 0.0),
        factor_supply_dist_cap: rule("RecoverFactorSupplyDistCap", 0.0),
        penalty_enemy_zoc: rule("RecoverPenaltyEnemyZOC", 500.0),
        penalty_enemy_zog: rule("RecoverPenaltyEnemyZOG", 500.0),
        bonus_friendly_zos: rule("RecoverBonusFriendlyZOS", 0.0),
        bonus_supply_in_range: rule("RecoverBonusSupplyInRange", 0.0),
        fuzziness: rule("RecoverFuzziness", 40.0),
    };
    let mut engaged = Vec::new();
    if let Some(s) = w.combat.org(o.id) {
        engaged.extend(s.engaged_by.iter().filter_map(|&id| w.ids.org(id).map(|g| g.raw())));
        for &id in &s.defended_by {
            let gtid = match crate::combat::target_ref(w, id) {
                crate::combat::TargetRef::Org(org) => w.ids.org(org),
                crate::combat::TargetRef::Actor(actor) => w.ids.actor(actor),
            };
            if let Some(g) = gtid {
                engaged.push(g.raw());
            }
        }
    }

    // Both walks follow the kingdom's registration order. Only the
    // candidate walk drops inactive sources. The score reads the whole list.
    let mut kingdoms = vec![None; w.kingdoms.len()];
    let mut sources = vec![None; w.kingdoms.len()];
    for (slot, k) in w.kingdoms.iter().enumerate().filter(|(slot, _)| c.view.allied[*slot]) {
        let mut nodes = Vec::new();
        let mut list = Vec::new();
        let mut add = |id| {
            let Some(a) = w.actor(id).filter(|a| a.alive && a.kingdom == Some(k.id)) else { return };
            let position = bits(a.pos.truncate());
            let radius = w.fog.engine.as_ref().and_then(|e| e.parts.actors.get(id as usize))
                .and_then(|s| s.supply_radius).unwrap_or_else(|| w.data.def(a.def).supply_range.to_bits());
            let first_entry_word8 = match &w.fog.engine {
                Some(e) => e.supply_zone(id).map(|z| z.radius_bits),
                None => Some(radius),
            };
            let component = Some(SupplyComponent { radius, first_entry_word8 });
            nodes.push(Some(SupplyThing { gtid: id, position, component }));
            list.push(SupplySource { position, radius: Some(radius) });
        };
        if w.fog.engine.is_some() {
            supply::registered_sources(w, k.id).for_each(add);
        } else {
            for b in c.view.buildings.iter().rev().filter(|b| b.owner == Some(slot) && active_source(c, b.id)) {
                add(b.id);
            }
        }
        kingdoms[slot] = Some(nodes);
        sources[slot] = Some(list);
    }
    let geometry = zones::geometry(&w.map)?;
    let score = rout_score::Context {
        settings: rout_score::Settings { rout: weights, recover: weights },
        map: rout_score::MapGeometry { shift: geometry.shift, width: geometry.width },
        organization: bits(w.orgs[o.id as usize].anchor),
        engaged,
        kingdoms: sources,
    };
    let context = recover_select::Context {
        score,
        kingdoms,
        candidates: super::super::svar(w, "RecoverSupplyZoneCandidates", 5.0) as i32,
        directions: (0..formation::DIRECTION_COUNT).map(|i| formation::random_direction(i).map(f32::to_bits)).collect(),
        moved_from: goal_region.map(|r| bits(c.regions.centers[r as usize])),
    };
    let mut host = Host { c, rng, leader, candidate: o.pos };
    let (pos, provider) = recover_select::select(&context, &mut host, Precision::Double53).ok()??;
    Some((point(pos), provider))
}
