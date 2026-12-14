//! Relationships between the public branch, its in-game wheel, and a selected guide.
use super::*;

#[derive(Clone, Debug)]
pub struct AscendancyWheel {
    pub branch: String,
    pub names: Vec<String>,
    pub start: u32,
    /// The published branch origin after expanding it on the main game tree.
    pub anchor: (f64, f64),
    pub nodes: Vec<u32>,
    pub edges: Vec<usize>,
    // These positions can represent different passives on identical wheels.
    variant_slots: BTreeSet<u32>,
}

#[derive(Debug)]
pub struct WheelPlan {
    pub compatible: bool,
    pub same_identity: bool,
    pub selected: BTreeSet<u32>,
}

impl AscendancyWheel {
    pub fn unique_skill(&self, slot: u32) -> bool {
        !self.variant_slots.contains(&slot)
    }

    pub fn plan(
        &self,
        selection: &BuildSelection,
        graph: &TreeGraph,
        identity: Option<&str>,
    ) -> Option<WheelPlan> {
        let branch = graph.planned_context(selection).ok()?.ascendancy?;
        let compatible = graph.ascendancy_bases.get(&branch).unwrap_or(&branch) == &self.branch;
        let selected = selection
            .nodes
            .iter()
            .filter_map(|&id| graph.spatial_slot(id))
            .filter(|n| n.ascendancy.as_ref() == Some(&self.branch))
            .map(|n| n.id)
            .collect();
        let same_identity = compatible
            && (self.names.len() == 1
                || identity.is_some_and(|name| {
                    graph
                        .ascendancy_names
                        .get(&branch)
                        .is_some_and(|n| n == name)
                }));
        Some(WheelPlan {
            compatible,
            same_identity,
            selected,
        })
    }

    pub fn observed_diagram(
        &self,
        observations: &[crate::vision::VisibleNode],
        lit_edges: &BTreeSet<(u32, u32)>,
        graph: &TreeGraph,
        identity: Option<&str>,
    ) -> Option<AscendancyGuide> {
        let branch = identity
            .filter(|name| self.names.iter().any(|s| s == name))
            .and_then(|name| graph.ascendancy_id(name).ok());
        let allocated: Vec<_> = observations
            .iter()
            .filter(|n| n.allocation == Allocation::Allocated)
            .map(|n| n.id)
            .collect();
        let mut diagram = ascendancy_diagram(
            &allocated,
            graph,
            Some(branch.as_deref().unwrap_or(&self.branch)),
        )
        .ok()??;
        if branch.is_none() {
            diagram.name = self.names.join(" / ");
        }
        // A shared footprint identifies the slots but cannot tell a base skill
        // from its replacement. The guide still has its exact skill names.
        for (node, &slot) in diagram.nodes.iter_mut().zip(&self.nodes) {
            node.observed = Some(
                observations
                    .iter()
                    .any(|n| n.id == slot && n.allocation != Allocation::Unknown),
            );
            if branch.is_none() && !self.unique_skill(slot) {
                node.name.clear();
            }
            if node.start {
                node.name.clone_from(&diagram.name);
            }
        }
        for path in &mut diagram.paths {
            path.selected = lit_edges.contains(&path.slots);
        }
        Some(diagram)
    }
}

pub(super) fn layouts(
    game: Game,
    classes: &[ExportClass],
    nodes: &BTreeMap<u32, TreeNode>,
    edges: &[TreeEdge],
    bases: &BTreeMap<String, String>,
    overrides: &BTreeMap<u32, TreeOverride>,
) -> Vec<AscendancyWheel> {
    let branches: BTreeMap<_, _> = classes
        .iter()
        .enumerate()
        .flat_map(|(class, c)| {
            c.ascendancies
                .iter()
                .filter_map(move |b| Some((b.id.as_deref()?, (class, b, b.name.as_deref()?))))
        })
        .collect();
    let mut result = Vec::new();
    for start in nodes
        .values()
        .filter(|n| n.is_ascendancy_start && n.passive_id.is_some())
    {
        let Some(branch) = start.ascendancy.as_ref() else {
            continue;
        };
        let Some(&(class, export, name)) = branches.get(branch.as_str()) else {
            continue;
        };
        let anchor = match game {
            Game::Poe2 => {
                let Some((x, y)) = export.offset_x.zip(export.offset_y) else {
                    continue;
                };
                if !x.is_finite() || !y.is_finite() || x.abs().max(y.abs()) > 10000. {
                    continue;
                }
                (-x, -y)
            }
            Game::Poe1 => {
                let Some(anchor) = nodes
                    .values()
                    .find(|n| n.class_start_indices.contains(&(class as u32)))
                else {
                    continue;
                };
                (anchor.x, anchor.y)
            }
        };
        let slots: Vec<_> = nodes
            .values()
            .filter(|n| {
                n.ascendancy.as_ref() == Some(branch) && (n.is_playable() || n.id == start.id)
            })
            .map(|n| n.id)
            .collect();
        if !(6..=64).contains(&slots.len()) {
            continue;
        }
        let links: Vec<_> = edges
            .iter()
            .enumerate()
            .filter_map(|(i, e)| {
                (slots.binary_search(&e.from).is_ok() && slots.binary_search(&e.to).is_ok())
                    .then_some(i)
            })
            .collect();
        if links.len() < 4 || links.len() > 128 {
            continue;
        }
        let mut names = vec![name.to_owned()];
        let mut variant_slots = BTreeSet::new();
        for (alternate, _) in bases.iter().filter(|(_, base)| *base == branch) {
            if let Some(&(_, _, name)) = branches.get(alternate.as_str()) {
                names.push(name.to_owned());
                variant_slots.extend(
                    overrides
                        .values()
                        .filter(|o| o.ascendancy.as_ref() == Some(alternate))
                        .map(|o| o.slot),
                );
            }
        }
        result.push(AscendancyWheel {
            branch: branch.clone(),
            names,
            start: start.id,
            anchor,
            nodes: slots,
            edges: links,
            variant_slots,
        });
    }
    result
}
