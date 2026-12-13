//! Read allocations for the native guide when the character and planner can
//! use different pinned PoE2 layouts. Never translate a slot by its display name.
use super::*;
use image::RgbImage;
use vision::GuideLayout;

#[derive(Debug)]
pub(super) struct GuideEvidence {
    pub revision: Option<u32>,
    pub alternate_layout: Option<Arc<TreeGraph>>,
    pub states: Vec<(u32, Allocation)>,
    pub links: Vec<((u32, u32), vision::LinkEvidence)>,
}

struct LayoutProbe {
    epoch: u64,
    decision: Option<GuideLayout>,
    camera: Registration,
    surface: TreeSurface,
    checked: Instant,
}

impl LayoutProbe {
    fn applies(&self, epoch: u64, camera: &Registration, surface: TreeSurface) -> bool {
        self.epoch == epoch
            && self.surface == surface
            && (self.decision.is_some() || self.checked.elapsed() < Duration::from_secs(1))
            && (self.camera.scale / camera.scale - 1.).abs() < 0.04
            && (self.camera.tx - camera.tx).abs() < 16.
            && (self.camera.ty - camera.ty).abs() < 16.
    }
}

pub(super) struct NativeGuideScan {
    alternate: Arc<TreeGraph>,
    world: Arc<Vec<WorldNode>>,
    edges: Vec<WorldEdge>,
    shared_ids: HashSet<u32>,
    shared_geometry: HashSet<u32>,
    // A game window uses one layout while the tree is open. On a view that
    // cannot distinguish them, retry after the camera changes.
    choice: Mutex<Option<LayoutProbe>>,
}

impl NativeGuideScan {
    pub(super) fn new(planner: &TreeGraph, alternate: TreeGeometry) -> Option<Self> {
        let other = alternate.graph?;
        if planner.game != Game::Poe2
            || other.game != Game::Poe2
            || planner.tree_version == other.tree_version
        {
            return None;
        }
        let shared_ids: HashSet<_> = planner
            .nodes
            .values()
            .filter(|p| {
                p.is_playable()
                    && other
                        .nodes
                        .get(&p.id)
                        .is_some_and(|a| a.is_playable() && p.passive_id == a.passive_id)
            })
            .map(|p| p.id)
            .collect();

        // In a tie, a node's incident arcs and its neighbors must also occupy
        // the same positions for its allocation evidence to be transferable.
        let same_position = |id: &u32| {
            planner
                .nodes
                .get(id)
                .zip(other.nodes.get(id))
                .is_some_and(|(p, a)| (p.x, p.y) == (a.x, a.y))
        };
        let edge_shapes = |graph: &TreeGraph| {
            graph
                .edges
                .iter()
                .map(|e| {
                    (
                        (e.from.min(e.to), e.from.max(e.to)),
                        (e.center, e.shared_orbit),
                    )
                })
                .collect::<HashMap<_, _>>()
        };
        let left = edge_shapes(planner);
        let right = edge_shapes(&other);
        let shared_geometry = shared_ids
            .iter()
            .copied()
            .filter(|id| {
                let p = &planner.nodes[id];
                same_position(id)
                    && p.neighbors == other.nodes[id].neighbors
                    && p.neighbors.iter().all(|n| {
                        let edge = ((*id).min(*n), (*id).max(*n));
                        same_position(n) && left.get(&edge) == right.get(&edge)
                    })
            })
            .collect();
        let edges = other.edges.iter().map(WorldEdge::from).collect();
        Some(Self {
            alternate: other,
            world: alternate.world,
            edges,
            shared_ids,
            shared_geometry,
            choice: Mutex::default(),
        })
    }

    pub(super) fn observe(
        &self,
        image: &RgbImage,
        camera: &Registration,
        surface: TreeSurface,
        epoch: u64,
        planner: &TreeGraph,
        world: &[WorldNode],
        primary: &vision::AllocationScan,
    ) -> GuideEvidence {
        let mut cached = self.choice.lock().unwrap();
        let choice = if let Some(probe) = cached
            .as_ref()
            .filter(|p| p.applies(epoch, camera, surface))
        {
            probe.decision
        } else {
            // A distinctive new view may correct the previous registration.
            // A tie in the same opening provides no evidence of a layout switch.
            let decision = vision::native_guide_layout(image, surface, camera, world, &self.world)
                .or_else(|| {
                    cached
                        .as_ref()
                        .filter(|p| p.epoch == epoch)
                        .and_then(|p| p.decision)
                });
            *cached = Some(LayoutProbe {
                epoch,
                decision,
                camera: *camera,
                surface,
                checked: Instant::now(),
            });
            decision
        };
        drop(cached);
        let alternate_scan;
        let (scan, revision, ids) = match choice {
            Some(GuideLayout::Alternate) => {
                alternate_scan = vision::scan_tree_allocations(
                    image,
                    &self.world,
                    &self.edges,
                    camera,
                    surface,
                    Some(&self.alternate),
                );
                (
                    &alternate_scan,
                    Some(self.alternate.tree_version),
                    Some(&self.shared_ids),
                )
            }
            Some(GuideLayout::Planner) => (primary, Some(planner.tree_version), None),
            None => (primary, None, Some(&self.shared_geometry)),
        };
        let states = scan
            .observations
            .iter()
            .map(|o| o.node)
            .filter(|n| {
                n.allocation != Allocation::Unknown && ids.is_none_or(|ids| ids.contains(&n.id))
            })
            .map(|n| (n.id, n.allocation))
            .collect();
        let links = scan
            .links
            .iter()
            .filter(|((a, b), state)| {
                **state != vision::LinkEvidence::Unknown
                    && ids.is_none_or(|ids| ids.contains(a) && ids.contains(b))
            })
            .map(|(&edge, &state)| (edge, state))
            .collect();
        GuideEvidence {
            revision,
            states,
            links,
            alternate_layout: (choice == Some(GuideLayout::Alternate))
                .then(|| self.alternate.clone()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn tied_layouts_only_share_evidence_for_unchanged_ids_and_connections() {
        let mut data = json!({"tree":"Default","nodes":{
            "1":{"id":"unchanged","name":"Still here","x":0,"y":0},
            "2":{"id":"reused","name":"Old slot","x":100,"y":0},
            "3":{"id":"moved","name":"Moved","x":200,"y":0,"out":[4]},
            "4":{"id":"neighbor","name":"Changed connection","x":300,"y":0}
        }});
        let planner = TreeGraph::from_json(&data.to_string()).unwrap();
        data["nodes"]["2"]["id"] = json!("other_passive");
        data["nodes"]["3"]["y"] = json!(100);
        let mut other = TreeGraph::from_json(&data.to_string()).unwrap();
        other.tree_version = 100;
        let check = NativeGuideScan::new(
            &planner,
            TreeGeometry {
                graph: Some(Arc::new(other)),
                world: Arc::default(),
            },
        )
        .unwrap();
        assert!(!check.shared_ids.contains(&2));
        assert!(check.shared_ids.contains(&3));
        let primary = vision::AllocationScan {
            observations: (1..=4)
                .map(|id| vision::AllocationObservation {
                    node: VisibleNode {
                        id,
                        x: 0.,
                        y: 0.,
                        allocation: Allocation::Allocated,
                    },
                    partial_dim: false,
                })
                .collect(),
            ..Default::default()
        };
        let camera = Registration {
            scale: 0.1,
            tx: 250.,
            ty: 220.,
            confidence: 1.,
        };
        let evidence = check.observe(
            &RgbImage::new(400, 300),
            &camera,
            TreeSurface::default(),
            1,
            &planner,
            &[],
            &primary,
        );
        assert_eq!(evidence.revision, None);
        assert_eq!(evidence.states, [(1, Allocation::Allocated)]);
    }
}
