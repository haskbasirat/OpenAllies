//! Travel queries use the ordered region graph. The route cache lives for
//! the lifetime of that graph.
use super::Regions;
use aa_mind::sai::travel::{self, TravelWorld, UNAVAILABLE_BITS};
use aa_mind::{Error, Result};
use aa_navigation::region_search::{NATIVE_QUEUE_LIMIT, RegionGraph, RegionNode, Request, State};
use aa_navigation::route_cache::{CostGraph, RouteCache, UNKNOWN_HOP};
use aa_numeric::{Binary, Precision};
use std::collections::HashMap;
use std::sync::Mutex;

#[derive(Clone, Debug)]
struct Planner {
    graph: CostGraph,
    state: State,
    cache: Option<RouteCache>,
    /// Costs of paths already walked since the last search. Each direction
    /// has its own binary32 sum, even when the path uses the same edges.
    // The planner only performs point lookups. Iteration order never
    // determines which path is searched or committed.
    costs: HashMap<(u32, u32), u32, aa_zones::set::FxBuild>,
}

/// The goal engine has a shared view of the map. Run its queries in
/// selection order and keep independent solver state when a map is cloned.
#[derive(Default, Debug)]
pub(super) struct Routes(Mutex<Option<Planner>>);

impl Clone for Routes {
    fn clone(&self) -> Self {
        Self(Mutex::new(self.0.lock().unwrap().clone()))
    }
}

impl Routes {
    pub(super) fn new(mut graph: RegionGraph) -> Self {
        graph.ready = true;
        let state = State {
            busy: false,
            output_linked: false,
        };
        Self(Mutex::new(Some(Planner {
            graph: CostGraph::new(graph),
            state,
            cache: None,
            costs: HashMap::default(),
        })))
    }

    pub(super) fn for_squares(regions: &Regions) -> Self {
        let nodes = regions
            .centers
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let edges = &regions.neighbours[i];
                RegionNode {
                    position_bits: [p.x.to_bits(), p.y.to_bits()],
                    category: regions.island[i],
                    neighbors: edges.iter().map(|&(r, _)| r).collect(),
                    distance_cache: edges.iter().map(|&(r, d)| (r, d.to_bits())).collect(),
                    visit_epoch: 0,
                    parent_neighbor: u8::MAX,
                }
            })
            .collect();
        Self::new(RegionGraph {
            nodes,
            epoch: 0,
            ready: true,
        })
    }
}

struct Query<'a> {
    routes: &'a Routes,
    speed: f32,
}

impl TravelWorld for Query<'_> {
    fn unavailable(&mut self, _: u32) -> Result<bool> {
        Ok(!self.speed.is_finite() || self.speed <= 0.0)
    }
    // The roster is rebuilt each think with the individual actor cache
    // invalidated. The shared 53F320 route cache still holds previous paths.
    fn cached_cost(&mut self, _: u32) -> Result<u32> {
        Ok(UNAVAILABLE_BITS)
    }
    fn cached_location(&mut self, _: u32) -> Result<u32> {
        Ok(0)
    }
    fn start_region(&mut self, actor: u32) -> Result<u32> {
        Ok(actor)
    }
    fn location_region(&mut self, location: u32) -> Result<u32> {
        Ok(location - 1)
    }
    fn speed(&mut self, _: u32) -> Result<Binary> {
        Binary::from_f32_bits(self.speed.to_bits()).map_err(|e| Error::World(e.to_string()))
    }
    fn route_cost(&mut self, start: u32, goal: u32, p: Precision) -> Result<u32> {
        if start == goal {
            return Ok(0);
        }
        let mut planner = self.routes.0.lock().unwrap();
        let Some(Planner {
            graph,
            state,
            cache,
            costs,
        }) = planner.as_mut()
        else {
            return Ok(UNAVAILABLE_BITS);
        };
        if let Some(&cost) = costs.get(&(start, goal)) {
            return Ok(cost);
        }
        if cache.is_none() {
            *cache = Some(
                RouteCache::build(graph.graph().nodes.len()).map_err(|e| Error::World(e.to_string()))?,
            );
        }
        // A new search can rewrite hops on other paths. Cached reads
        // leave the table alone, so repeated assignment passes can reuse
        // their path sums without revalidating the graph for every actor.
        if let Some(hops) = cache.as_ref()
            && hops
                .entry(start, goal)
                .map_err(|e| Error::World(e.to_string()))?
                == UNKNOWN_HOP
        {
            costs.clear();
        }
        let request = Request { start, goal, precision: p, queue_limit: Some(NATIVE_QUEUE_LIMIT) };
        let cost = graph.cost(request, state, cache.as_mut())
            .map_err(|e| Error::World(format!("SAI route query: {e}")))?;
        costs.insert((start, goal), cost);
        Ok(cost)
    }
}

impl Regions {
    /// A cost-only read is safe only when the real query would return
    /// immediately. A new graph search invalidates this map for all pairs.
    pub(in crate::ai) fn known_route_cost(&self, start: u32, goal: u32) -> Option<u32> {
        if start as usize >= self.len() || goal as usize >= self.len() {
            return None;
        }
        if start == goal {
            return Some(0);
        }
        self.routes.0.lock().unwrap().as_ref()?.costs.get(&(start, goal)).copied()
    }

    /// 7BB1C0. Placement and target searches walk the route slots (+74)
    /// backwards. The influence graph has a different neighbor order.
    /// The island check precedes enqueueing children, so a water region
    /// cannot bridge two nearby land regions in this search.
    pub(in crate::ai) fn route_regions(&self, start: u32, depth: u32) -> Vec<u32> {
        let planner = self.routes.0.lock().unwrap();
        let Some(p) = planner.as_ref() else { return Vec::new() };
        let nodes = &p.graph.graph().nodes;
        let Some(home) = nodes.get(start as usize) else { return Vec::new() };
        let mut seen = vec![false; nodes.len()];
        let mut result = vec![start];
        seen[start as usize] = true;
        let mut first = 0;
        for _ in 0..depth {
            let end = result.len();
            if end == first {
                break;
            }
            for i in first..end {
                for &next in nodes[result[i] as usize].neighbors.iter().rev() {
                    let n = next as usize;
                    if !seen[n] && nodes[n].category == home.category {
                        seen[n] = true;
                        result.push(next);
                    }
                }
            }
            first = end;
        }
        result
    }

    /// 7A1C10. Locations are one-based handles because zero means no
    /// location. Region zero is a real destination.
    pub(in crate::ai) fn travel_time(&self, start: u32, goal: u32, speed: f32) -> Result<Binary> {
        if start as usize >= self.len() || goal as usize >= self.len() {
            return Ok(Binary::from_i32(-1));
        }
        let mut query = Query {
            routes: &self.routes,
            speed,
        };
        travel::travel_time(&mut query, start, goal + 1, Precision::Double53)
    }
}

#[cfg(test)]
mod tests {
    use super::Regions;
    use crate::map::{BLOCKED, GameMap};

    #[test]
    fn landing_search_uses_reverse_route_slots_and_stays_on_the_same_island() {
        let map = GameMap {
            width: 3,
            height: 2,
            cell_size: 2.,
            flags: vec![0, BLOCKED, 0, 0, 0, 0],
            ..Default::default()
        };
        let regions = Regions::squares(&map, 1);
        assert_eq!(regions.route_regions(0, 0), [0]);
        assert_eq!(regions.route_regions(0, 1), [0, 4, 3]);
        assert_eq!(regions.route_regions(0, 2), [0, 4, 3, 5, 2]);
        assert_eq!(regions.route_regions(1, 2), [1]);
    }

    fn seconds(regions: &Regions, start: u32, end: u32, speed: f32) -> f32 {
        f32::from_bits(
            regions
                .travel_time(start, end, speed)
                .unwrap()
                .store_f32()
                .unwrap(),
        )
    }

    #[test]
    fn a_longer_detour_outweighs_straight_line_proximity() {
        let mut map = GameMap {
            width: 3,
            height: 4,
            cell_size: 2.,
            flags: vec![0; 12],
            ..Default::default()
        };
        for y in 0..3 {
            map.flags[3 * y + 1] = BLOCKED;
        }
        let r = Regions::squares(&map, 1);
        // Region 2 is four metres from the goal but must round the wall.
        // Region 9 has a direct six-metre route and arrives first.
        let detour = seconds(&r, 2, 0, 2.);
        assert_eq!(seconds(&r, 9, 0, 2.), 3.);
        assert!(detour > 3.);
        assert_eq!(seconds(&r, 2, 0, 4.), detour / 2.);
        assert_eq!(seconds(&r.clone(), 2, 0, 2.), detour);

        // Closing the crossing rebuilds the route cache for the new map.
        map.flags[10] = BLOCKED;
        let divided = Regions::squares(&map, 1);
        assert!(!divided.same_island(2, 0));
        assert_eq!(seconds(&divided, 2, 0, 2.), -0.5);
    }

    #[test]
    fn travel_uses_one_region_and_retains_precision_until_assignment() {
        let map = GameMap {
            width: 2,
            height: 1,
            cell_size: 2.,
            ..Default::default()
        };
        let r = Regions::squares(&map, 1);
        assert_eq!(seconds(&r, 0, 0, 3.), 0.);
        assert_eq!(seconds(&r, 0, 1, 0.), -1.);
        let time = r.travel_time(1, 0, 3.).unwrap();
        let distance = time
            .mul(
                &aa_numeric::Binary::from_i32(3),
                aa_numeric::Precision::Double53,
            )
            .unwrap();
        assert_eq!(
            distance.compare(&aa_numeric::Binary::from_i32(2)),
            std::cmp::Ordering::Equal
        );
    }

    #[test]
    fn new_search_removes_old_assignment_costs_until_they_are_read_again() {
        let map = GameMap { width: 5, height: 5, cell_size: 2., ..Default::default() };
        let r = Regions::squares(&map, 1);
        assert_eq!(r.known_route_cost(0, 1), None);
        let cost = seconds(&r, 0, 1, 1.).to_bits();
        assert_eq!(r.known_route_cost(0, 1), Some(cost));
        assert_eq!(r.known_route_cost(1, 0), None);
        seconds(&r, 24, 23, 1.);
        assert_eq!(r.known_route_cost(0, 1), None);
        assert_eq!(seconds(&r, 0, 1, 1.).to_bits(), cost);
        assert_eq!(r.known_route_cost(0, 1), Some(cost));
    }

    #[test]
    fn repeated_assignments_follow_the_route_table_across_new_searches() {
        let map = GameMap {
            width: 5,
            height: 5,
            cell_size: 2.,
            ..Default::default()
        };
        let r = Regions::squares(&map, 1);
        let mut bare = r.routes.0.lock().unwrap().clone().unwrap();
        let mut hops = super::RouteCache::build(r.len()).unwrap();
        let mut graph = bare.graph.graph().clone();
        let mut reference = aa_mind::sai::travel::RouteServices {
            graph: &mut graph,
            state: &mut bare.state,
            cache: Some(&mut hops),
        };
        for start in [0, 24, 12, 5, 19, 0, 24] {
            for goal in [24, 0, 24, 12, 1, 19, 0] {
                let expected = reference
                    .route_cost(start, goal, aa_numeric::Precision::Double53)
                    .unwrap();
                assert_eq!(seconds(&r, start, goal, 1.).to_bits(), expected);
            }
        }
    }
}
