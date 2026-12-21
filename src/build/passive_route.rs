//! Shortest paths within a validated guide and to nearby alternatives.
use super::{planned_passives, Allocation, BuildSelection, Game, PlannedContext, TreeGraph};
use anyhow::{ensure, Result};
use serde::Serialize;
use std::collections::{btree_map::Entry, BTreeMap, BTreeSet, VecDeque};

#[derive(Serialize)]
pub struct PassiveTarget {
    pub id: u32,
    pub name: String,
    pub set: u8,
}

struct Step {
    skill: u32,
    name: String,
    previous: Vec<u32>,
}

#[derive(Serialize)]
pub struct PassiveCandidates {
    pub unspent: Vec<u32>,
    pub routes: Vec<Candidate>,
}

#[derive(Serialize)]
pub struct Candidate {
    pub id: u32,
    pub path: Vec<u32>,
}

pub struct PassivePlan {
    pub targets: Vec<PassiveTarget>,
    context: PlannedContext,
    weapon_specific: BTreeSet<u32>,
    start: Option<u32>,
    nodes: BTreeMap<u32, Step>,
}

const DISPLAY_STEPS: usize = 5;

#[derive(Serialize)]
pub struct NearbyCandidates {
    pub unspent: Vec<u32>,
    pub allocated: Vec<u32>,
    pub routes: Vec<NearbyRoute>,
}

#[derive(Serialize)]
pub struct NearbyRoute {
    pub id: u32,
    pub name: String,
    pub path: Vec<u32>,
    // Retain the exact priced path in spatial coordinates for the overlay.
    #[serde(skip)]
    steps: Vec<u32>,
    #[serde(skip)]
    next: String,
}

impl NearbyCandidates {
    pub fn route(
        &self,
        target: u32,
        observations: impl IntoIterator<Item = (u32, Allocation)>,
    ) -> Option<PassiveRoute> {
        let route = self.routes.iter().find(|r| r.id == target)?;
        let known: BTreeSet<_> = observations
            .into_iter()
            .filter_map(|(id, state)| (state == Allocation::Unallocated).then_some(id))
            .collect();
        Some(PassiveRoute {
            remaining: route.steps.len(),
            estimated: route.steps.iter().any(|id| !known.contains(id)),
            next: Some(route.next.clone()),
            steps: route.steps.iter().copied().take(DISPLAY_STEPS).collect(),
        })
    }
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct PassiveRoute {
    pub remaining: usize,
    pub estimated: bool,
    pub next: Option<String>,
    #[serde(skip)]
    pub steps: Vec<u32>,
}

impl PassivePlan {
    pub fn new(selection: &BuildSelection, graph: &TreeGraph) -> Result<Self> {
        let context = graph.planned_context(selection)?;
        let replacements = graph.effective_replacements(&context);
        let mut starts = graph.nodes.values().filter(|n| {
            n.is_class_start
                && (selection.nodes.contains(&n.id)
                    || context
                        .class
                        .is_some_and(|c| n.class_start_indices.contains(&(c as u32))))
        });
        // A class anchor costs nothing. Never infer one from proximity.
        let start = starts
            .next()
            .map(|n| n.id)
            .filter(|_| starts.next().is_none());
        let sets: BTreeMap<_, _> = match graph.game {
            Game::Poe2 => planned_passives(selection, graph)?
                .entries
                .into_iter()
                .filter(|(id, _, _)| graph.nodes[id].ascendancy.is_none())
                .map(|(id, _, set)| (id, set))
                .collect(),
            Game::Poe1 => {
                ensure!(
                    graph.can_project_selection(selection),
                    "Invalid classic tree selection"
                );
                // Cluster IDs have no base-tree geometry. Allocated masteries
                // may be visible on the tree but cannot connect two branches.
                selection
                    .nodes
                    .iter()
                    .filter_map(|&id| graph.main_tree_slot(id))
                    .filter(|id| !graph.nodes[id].is_mastery)
                    .map(|id| (id, 0))
                    .collect()
            }
        };
        let mut targets = Vec::new();
        let mut nodes = BTreeMap::new();
        let skills: BTreeMap<_, _> = selection
            .nodes
            .iter()
            .filter_map(|&id| graph.main_tree_slot(id).map(|slot| (slot, id)))
            .collect();
        for (&id, &set) in &sets {
            let node = &graph.nodes[&id];
            let replacement = replacements.get(&id).map(|&(_, r)| r);
            let name = replacement.map_or(&node.name, |r| &r.name).clone();
            if replacement
                .and_then(|r| r.is_notable)
                .unwrap_or(node.is_notable)
            {
                targets.push(PassiveTarget {
                    id,
                    name: name.clone(),
                    set,
                });
            }
            // Shared travel can lead into a weapon branch. A shared
            // allocation cannot depend on a set-specific predecessor.
            let previous = node
                .neighbors
                .iter()
                .copied()
                .filter(|n| Some(*n) == start || sets.get(n).is_some_and(|&s| s == 0 || s == set))
                .collect();
            nodes.insert(
                id,
                Step {
                    skill: skills[&id],
                    name,
                    previous,
                },
            );
        }
        targets.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(Self {
            targets,
            context,
            // Include set III, which is not part of the native guide.
            weapon_specific: selection
                .weapon_sets
                .iter()
                .filter(|a| a.set != 0)
                .filter_map(|a| graph.main_tree_slot(a.id))
                .collect(),
            start,
            nodes,
        })
    }

    pub fn contains(&self, id: u32) -> bool {
        self.nodes.contains_key(&id)
    }

    pub fn has_main_tree(&self) -> bool {
        self.start.is_some() || !self.nodes.is_empty()
    }

    /// Valid incoming guide edges, using calculator IDs even for replacement
    /// skills. Zero denotes the free class start. Character data stays in the page.
    pub fn guidance_steps(&self) -> Vec<(u32, &str, Vec<u32>)> {
        self.nodes
            .values()
            .map(|step| {
                let previous = step
                    .previous
                    .iter()
                    .filter_map(|id| {
                        if Some(*id) == self.start {
                            Some(0)
                        } else {
                            self.nodes.get(id).map(|s| s.skill)
                        }
                    })
                    .collect();
                (step.skill, step.name.as_str(), previous)
            })
            .collect()
    }

    fn unspent(&self, spent: &BTreeSet<u32>) -> Vec<u32> {
        self.nodes
            .iter()
            .filter(|(id, _)| !spent.contains(id))
            .map(|(_, n)| n.skill)
            .collect()
    }

    /// Search one numbered stretch at a time from all known shared allocations.
    /// If none are close, finish the first distance with an eligible notable.
    pub fn nearby(&self, graph: &TreeGraph, spent: &BTreeSet<u32>) -> NearbyCandidates {
        let replacements = graph.effective_replacements(&self.context);
        // Solved Exile 1.0 stores class-start allocations by position. Their
        // replacement skills still supply the displayed name and notable flag.
        let skill = |id: u32| {
            self.nodes
                .get(&id)
                .map(|s| s.skill)
                .or_else(|| {
                    replacements
                        .get(&id)
                        .filter(|(_, r)| {
                            graph.tree_version != super::POE2_1_0_TREE_VERSION
                                || r.ascendancy.is_some()
                        })
                        .map(|r| r.0)
                })
                .unwrap_or(id)
        };
        let name = |id: u32| {
            replacements
                .get(&id)
                .map_or(&graph.nodes[&id].name, |(_, r)| &r.name)
                .clone()
        };
        let shared = |id: u32| {
            graph.main_tree_slot(id) == Some(id)
                && !graph.nodes[&id].is_mastery
                && !self.weapon_specific.contains(&id)
        };
        let mut frontier: Vec<_> = spent.iter().copied().filter(|&id| shared(id)).collect();
        let allocated = frontier
            .iter()
            .filter(|id| !self.contains(**id))
            .copied()
            .map(skill)
            .collect();
        frontier.extend(self.start);
        let mut previous: BTreeMap<_, _> = frontier.iter().map(|&id| (id, id)).collect();
        let mut routes = Vec::new();
        let mut depth = 0;
        while !frontier.is_empty() && (depth < DISPLAY_STEPS || routes.is_empty()) {
            depth += 1;
            for from in std::mem::take(&mut frontier) {
                for &id in &graph.nodes[&from].neighbors {
                    if previous.contains_key(&id) || !shared(id) {
                        continue;
                    }
                    let node = &graph.nodes[&id];
                    // A keystone can change how the whole character works.
                    // Only leave one that has already been allocated.
                    if node.is_keystone {
                        continue;
                    }
                    previous.insert(id, from);
                    frontier.push(id);
                    if self.contains(id)
                        || !replacements
                            .get(&id)
                            .and_then(|(_, r)| r.is_notable)
                            .unwrap_or(node.is_notable)
                    {
                        continue;
                    }
                    let mut steps = Vec::with_capacity(depth);
                    let mut at = id;
                    while previous[&at] != at {
                        steps.push(at);
                        at = previous[&at];
                    }
                    steps.reverse();
                    routes.push(NearbyRoute {
                        id,
                        name: name(id),
                        path: steps.iter().copied().map(skill).collect(),
                        next: name(steps[0]),
                        steps,
                    });
                }
            }
        }
        routes.sort_by_key(|r| (r.path.len(), r.id));
        NearbyCandidates {
            unspent: self.unspent(spent),
            allocated,
            routes,
        }
    }

    /// The calculator needs the guide's original skill IDs, including class
    /// replacements. Only the target and on-screen markers use spatial slots.
    pub fn candidates(&self, spent: &BTreeSet<u32>) -> PassiveCandidates {
        let unspent = self.unspent(spent);
        let mut routes: Vec<_> = self
            .targets
            .iter()
            .filter(|t| !spent.contains(&t.id))
            .filter_map(|t| {
                let steps = self.path(t.id, |id| spent.contains(&id))?;
                Some(Candidate {
                    id: t.id,
                    path: steps.into_iter().map(|id| self.nodes[&id].skill).collect(),
                })
            })
            .collect();
        routes.sort_by_key(|r| (r.path.len(), r.id));
        PassiveCandidates { unspent, routes }
    }

    pub fn route(
        &self,
        target: u32,
        observations: impl IntoIterator<Item = (u32, Allocation)>,
    ) -> Option<PassiveRoute> {
        if !self.targets.iter().any(|t| t.id == target) {
            return None;
        }
        let states: BTreeMap<_, _> = observations
            .into_iter()
            .filter(|(id, s)| self.nodes.contains_key(id) && *s != Allocation::Unknown)
            .collect();
        let mut steps = self.path(target, |id| states.get(&id) == Some(&Allocation::Allocated))?;
        let estimated = steps.iter().any(|id| !states.contains_key(id));
        let remaining = steps.len();
        steps.truncate(DISPLAY_STEPS);
        let next = steps.first().map(|id| self.nodes[id].name.clone());
        Some(PassiveRoute {
            remaining,
            estimated,
            next,
            steps,
        })
    }

    fn path(&self, target: u32, spent: impl Fn(u32) -> bool) -> Option<Vec<u32>> {
        // Reverse breadth-first search stops at the closest spent point.
        // Sorted graph neighbors make equal-cost routes stable across pans.
        let mut queue = VecDeque::from([target]);
        let mut toward = BTreeMap::from([(target, target)]);
        while let Some(mut id) = queue.pop_front() {
            if Some(id) == self.start || spent(id) {
                let mut steps = Vec::new();
                while id != target {
                    id = toward[&id];
                    steps.push(id);
                }
                return Some(steps);
            }
            for &previous in &self.nodes[&id].previous {
                if let Entry::Vacant(e) = toward.entry(previous) {
                    e.insert(id);
                    queue.push_back(previous);
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vision::Allocation::{Allocated, Unallocated, Unknown};
    use serde_json::json;

    fn fixture() -> (TreeGraph, BuildSelection) {
        let graph = TreeGraph::from_json(
            r#"{"tree":"Default","nodes":{
          "1":{"id":"root","name":"Start","classStartIndex":[4],"x":1,"y":1,"out":[2,9]},
          "2":{"id":"a","name":"A","x":2,"y":1,"out":[3]},
          "3":{"id":"b","name":"B","x":3,"y":1,"out":[4]},
          "4":{"id":"c","name":"C","x":4,"y":1,"out":[5]},
          "5":{"id":"d","name":"D","x":5,"y":1,"out":[6]},
          "6":{"id":"e","name":"Earlier","isNotable":true,"x":6,"y":1,"out":[7]},
          "7":{"id":"f","name":"F","x":7,"y":1,"out":[8]},
          "8":{"id":"g","name":"Goal","isNotable":true,"x":8,"y":1},
          "9":{"id":"h","name":"Shortcut","x":1,"y":3,"out":[8]}
        }}"#,
        )
        .unwrap();
        let selection = serde_json::from_value(json!({
            "id":"guide","name":"Guide","tree_version":5,"nodes":[1,8,7,6,5,4,3,2]
        }))
        .unwrap();
        (graph, selection)
    }

    #[test]
    fn guidance_exposes_only_on_plan_predecessors_for_the_next_point() {
        let (graph, selection) = fixture();
        let plan = PassivePlan::new(&selection, &graph).unwrap();
        let steps = plan.guidance_steps();
        assert!(steps.contains(&(2, "A", vec![0, 3])));
        assert!(steps.contains(&(8, "Goal", vec![7])));
        assert!(!steps.iter().any(|(id, _, _)| *id == 9));
    }

    #[test]
    fn off_build_uses_nearby_unplanned_notables_and_keeps_the_guide_intact() {
        let (mut graph, mut selection) = fixture();
        graph.nodes.get_mut(&9).unwrap().is_notable = true;
        selection.nodes.retain(|&id| id != 8);
        let plan = PassivePlan::new(&selection, &graph).unwrap();
        let off = plan.nearby(&graph, &Default::default());
        assert_eq!(off.routes.iter().map(|r| r.id).collect::<Vec<_>>(), [9, 8]);
        assert_eq!(off.routes[0].path, [9]);
        assert_eq!(off.routes[1].path, [9, 8]);
        assert_eq!(off.unspent, [2, 3, 4, 5, 6, 7]);
        let route = off.route(8, [(9, Unallocated)]).unwrap();
        assert_eq!(route.steps, [9, 8]);
        assert_eq!(route.next.as_deref(), Some("Shortcut"));
        assert!(route.estimated);
        assert!(off.route(6, []).is_none());
        let spent = [2, 9].into_iter().collect();
        let after = plan.nearby(&graph, &spent);
        assert_eq!(after.allocated, [9]);
        assert_eq!(after.routes.len(), 1);
        assert_eq!(after.routes[0].path, [8]);
        assert_eq!(after.unspent, [3, 4, 5, 6, 7]);
        assert_eq!(plan.candidates(&spent).routes[0].path, [3, 4, 5, 6]);
        assert!(plan.route(9, []).is_none());
    }

    #[test]
    #[ignore = "requires OVEREXILE_POE2_100_GRAPH pointing at the pinned PoE2 1.0 export"]
    fn monk_alternatives_use_the_placed_ids_accepted_by_the_planner() {
        let data =
            std::fs::read_to_string(std::env::var("OVEREXILE_POE2_100_GRAPH").unwrap()).unwrap();
        let graph = TreeGraph::from_pinned_json(&data).unwrap();
        let selection = serde_json::from_value(json!({
            "id":"acolyte","name":"Ice Shot","tree_version":100,"ascendancy":"Acolyte of Chayula",
            "nodes":[74,44683,10364,42857,7576,33866,49220,14725,34233,32545,61196]
        }))
        .unwrap();
        let plan = PassivePlan::new(&selection, &graph).unwrap();
        let off = plan.nearby(&graph, &[49220].into_iter().collect());
        let route = off.routes.iter().find(|r| r.id == 36479).unwrap();
        assert_eq!(route.name, "Essence of the Storm");
        assert_eq!(route.path, [36778, 36479]);
        let after = plan.nearby(&graph, &[49220, 36778].into_iter().collect());
        assert_eq!(after.allocated, [36778]);
        assert_eq!(after.route(36479, []).unwrap().steps, [36479]);
    }

    #[test]
    fn off_build_does_not_cross_set_specific_or_unspent_keystone_passives() {
        let (mut graph, mut selection) = fixture();
        selection.nodes.retain(|&id| id != 8);
        selection.nodes.push(9);
        selection.weapon_sets = serde_json::from_value(json!([{"id":9,"set":1}])).unwrap();
        let plan = PassivePlan::new(&selection, &graph).unwrap();
        let off = plan.nearby(&graph, &[9].into_iter().collect());
        assert_eq!(off.routes[0].path, [2, 3, 4, 5, 6, 7, 8]);
        graph.nodes.get_mut(&5).unwrap().is_keystone = true;
        assert!(plan.nearby(&graph, &Default::default()).routes.is_empty());
        let off = plan.nearby(&graph, &[5].into_iter().collect());
        assert_eq!(off.routes[0].path, [6, 7, 8]);
        graph.nodes.get_mut(&7).unwrap().is_mastery = true;
        assert!(plan
            .nearby(&graph, &[5].into_iter().collect())
            .routes
            .is_empty());
    }

    #[test]
    fn automatic_candidates_price_complete_routes_and_exclude_spent_or_unreachable_notables() {
        let (graph, mut selection) = fixture();
        let plan = PassivePlan::new(&selection, &graph).unwrap();
        let initial = plan.candidates(&Default::default());
        assert_eq!(initial.unspent, [2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(initial.routes[0].path, [2, 3, 4, 5, 6]);
        assert_eq!(initial.routes[1].path, [2, 3, 4, 5, 6, 7, 8]);
        let after = plan.candidates(&[6, 9].into_iter().collect());
        assert_eq!(after.routes.len(), 1);
        assert_eq!(after.routes[0].id, 8);
        assert_eq!(after.routes[0].path, [7, 8]);
        selection.nodes.retain(|id| *id != 7);
        let gap = PassivePlan::new(&selection, &graph).unwrap();
        assert!(gap.candidates(&[6].into_iter().collect()).routes.is_empty());
    }

    #[test]
    fn route_counts_the_whole_path_but_only_marks_the_next_five() {
        let (graph, selection) = fixture();
        let plan = PassivePlan::new(&selection, &graph).unwrap();
        let route = plan.route(8, [(9, Allocated), (3, Unknown)]).unwrap();
        assert_eq!(route.steps, [2, 3, 4, 5, 6]);
        assert_eq!(route.remaining, 7);
        assert!(route.estimated);
        let route = plan
            .route(
                8,
                [
                    (4, Allocated),
                    (2, Allocated),
                    (5, Unallocated),
                    (6, Unallocated),
                    (7, Unallocated),
                    (8, Unallocated),
                ],
            )
            .unwrap();
        assert_eq!(route.steps, [5, 6, 7, 8]);
        assert_eq!(route.remaining, 4);
        assert!(!route.estimated);
        assert_eq!(plan.route(8, [(8, Allocated)]).unwrap().remaining, 0);
        assert!(plan.route(2, []).is_none());
        assert!(plan.route(999, []).is_none());
    }

    #[test]
    fn route_never_crosses_weapon_sets_or_unplanned_gaps() {
        let (graph, mut selection) = fixture();
        selection.nodes.push(9);
        selection.weapon_sets =
            serde_json::from_value(json!([{"id":9,"set":2},{"id":8,"set":1}])).unwrap();
        let plan = PassivePlan::new(&selection, &graph).unwrap();
        assert_eq!(plan.route(8, [(9, Allocated)]).unwrap().remaining, 7);
        selection.nodes.retain(|&id| id != 3);
        let gap = PassivePlan::new(&selection, &graph).unwrap();
        assert!(gap.route(8, [(2, Allocated)]).is_none());
        assert_eq!(gap.route(8, [(6, Allocated)]).unwrap().steps, [7, 8]);
        selection.weapon_sets.clear();
        assert_eq!(
            PassivePlan::new(&selection, &graph)
                .unwrap()
                .route(8, [])
                .unwrap()
                .steps,
            [9, 8]
        );
    }

    #[test]
    fn classic_guide_ignores_generated_cluster_ids_and_does_not_travel_through_masteries() {
        let graph = TreeGraph::from_poe1_json(&json!({
          "tree":"Default","classes":[],"constants":{"skillsPerOrbit":[1,16],"orbitRadii":[0,100]},
          "groups":{"1":{"x":200,"y":300}},
          "nodes":{
            "1":{"skill":1,"name":"Start","classStartIndex":0,"group":1,"orbit":0,"orbitIndex":0,"out":["2","3"]},
            "2":{"skill":2,"name":"Life","group":1,"orbit":1,"orbitIndex":2,"out":["4"]},
            "3":{"skill":3,"name":"Mastery","isMastery":true,"group":1,"orbit":1,"orbitIndex":4,"out":["4"]},
            "4":{"skill":4,"name":"Goal","isNotable":true,"group":1,"orbit":1,"orbitIndex":6},
            "5":{"skill":5,"name":"Cluster","isNotable":true}
          }
        }).to_string()).unwrap();
        let selection = serde_json::from_value(json!({"game":"poe1","tree_version":330,
            "nodes":[1,2,3,4,5,999],"id":"classic","name":"Classic"}))
        .unwrap();
        let plan = PassivePlan::new(&selection, &graph).unwrap();
        assert_eq!(plan.targets.len(), 1);
        assert_eq!(plan.route(4, [(3, Allocated)]).unwrap().steps, [2, 4]);
    }

    #[test]
    #[ignore = "requires OVEREXILE_POE1_GRAPH pointing at the pinned PoE1 export"]
    fn ranger_to_finesse_on_the_classic_tree() {
        let data = std::fs::read_to_string(std::env::var("OVEREXILE_POE1_GRAPH").unwrap()).unwrap();
        let graph = TreeGraph::from_pinned_json_for(crate::game::Game::Poe1, &data).unwrap();
        let selection = serde_json::from_value(json!({"game":"poe1","tree_version":330,
            "nodes":[50459,39821,52904,444,61306,54142],"id":"ranger","name":"Ranger"}))
        .unwrap();
        let plan = PassivePlan::new(&selection, &graph).unwrap();
        assert_eq!(
            plan.route(54142, []).unwrap().steps,
            [39821, 52904, 444, 61306, 54142]
        );
    }

    #[test]
    fn route_requires_a_valid_start_or_an_observed_allocation() {
        let (graph, mut selection) = fixture();
        selection.nodes.retain(|&id| id != 1);
        let plan = PassivePlan::new(&selection, &graph).unwrap();
        assert!(plan.route(6, [(2, Unknown)]).is_none());
        assert_eq!(plan.route(6, [(4, Allocated)]).unwrap().steps, [5, 6]);
        selection.tree_version += 1;
        assert!(PassivePlan::new(&selection, &graph).is_err());
    }
}
