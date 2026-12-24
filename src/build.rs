//! Browser build imports, public passive-tree data for both games, and PoE2 native guides.
//!
//! The embedded website remains the source of truth for calculated selections.
//! This module never connects to the browser or game processes.

use crate::{game::Game, geometry::CircularArc, vision::Allocation};
use anyhow::{bail, ensure, Context, Result};
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{btree_map::Entry, BTreeMap, BTreeSet, VecDeque};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use tempfile::{NamedTempFile, TempDir};

mod ascendancy;
pub use ascendancy::{AscendancyWheel, WheelPlan};
mod browser_bundle;
pub mod guides;
pub mod mobalytics;
pub mod native_selection;
pub mod passive_route;
mod poe1_tree;
mod search;
pub mod trade;
pub use browser_bundle::import_browser_bundle;

const ORIGIN_DB: &str = "storage/default/https+++app.solvedexile.com/ls/data.sqlite";
const SHARED_KEYS: &[&str] = &[
    "se:firstRunPromptDone",
    "se_save_local_chosen",
    "se:ws:layouts",
    "se:updatesSeenSlug",
];
const MAX_SNAPSHOT_BYTES: u64 = 128 * 1024 * 1024;
const MAX_VALUE_BYTES: usize = 16 * 1024 * 1024;
const MAX_IMPORT_BYTES: usize = 32 * 1024 * 1024;
const MAX_LOCAL_BUILDS: usize = 1024;
const MAX_CONFIG_BYTES: usize = 1024 * 1024;
const MAX_TREE_BYTES: usize = 32 * 1024 * 1024;
const MAX_TREE_NODES: usize = 100_000;

/// PoE2 0.5.5, retained for planners that have not converted to 1.0.
pub const TREE_VERSION: u32 = 5;
pub const POE2_1_0_TREE_VERSION: u32 = 100;
pub const POE1_TREE_VERSION: u32 = 330;
pub const POE1_TREE_EXPORT_URL: &str = "https://raw.githubusercontent.com/grindinggear/skilltree-export/550fb34ae7fca9ec4d760a2ac845bb2ba1032ec3/data.json";
const POE1_TREE_EXPORT_SHA256: &str =
    "9686b969bbd744a77f13eeadc57bb71be5032b0ed22be1ee4dbf2025649ccab0";
pub const TREE_EXPORT_PATCH: &str = "0.5.5";
pub const TREE_EXPORT_SHA256: &str =
    "b52be9c4f17e4114064255ef1b8c58292e9db0e395d95af235a8d3fef0d44642";
pub const TREE_EXPORT_URL: &str =
    "https://raw.githubusercontent.com/grindinggear/poe2-skilltree-export/bd87e6512c92b868542eddfb1ba4ea8b6dc2da36/data.json";

/// Official exports omit the planner revision. Identify their geometry by
/// digest, including for manually supplied files with arbitrary names.
pub struct TreeExport {
    pub game: Game,
    pub revision: u32,
    pub filename: &'static str,
    pub url: &'static str,
    sha256: &'static str,
}

pub const TREE_EXPORTS: &[TreeExport] = &[
    TreeExport { game: Game::Poe1, revision: POE1_TREE_VERSION, filename: "poe1-3.30.0.json",
        url: POE1_TREE_EXPORT_URL, sha256: POE1_TREE_EXPORT_SHA256 },
    TreeExport { game: Game::Poe2, revision: TREE_VERSION, filename: "poe2-0.5.5.json",
        url: TREE_EXPORT_URL, sha256: TREE_EXPORT_SHA256 },
    TreeExport { game: Game::Poe2, revision: POE2_1_0_TREE_VERSION, filename: "poe2-1.0.1.json",
        url: "https://raw.githubusercontent.com/grindinggear/poe2-skilltree-export/1a72b08b75823aae3110523a81f164a99511e7e7/data.json",
        sha256: "568b170cc9eccdefd9a83aef051d8e047eafca1badd6016e0e77e22a839e4e9b" },
];

const GUIDE_FILENAME: &str = "OverExile.build";
const GUIDE_NAME: &str = "OverExile";
const GUIDE_AUTHOR: &str = "OverExile";
const GUIDE_DESCRIPTION: &str =
    "OverExile managed guide — regenerated from the current Solved Exile build.";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WeaponSet {
    pub id: u32,
    /// 0 = shared. Master at Arms can also allocate a third weapon set.
    pub set: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuideSkill {
    pub id: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub support_skills: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildSelection {
    #[serde(default = "legacy_planner_game")]
    pub game: Game,
    pub id: String,
    pub name: String,
    pub tree_version: u32,
    pub nodes: Vec<u32>,
    #[serde(default)]
    pub weapon_sets: Vec<WeaponSet>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<GuideSkill>,
    #[serde(default)]
    pub ascendancy: Option<String>,
    #[serde(default)]
    pub search_ids: Vec<u32>,
    #[serde(default)]
    pub search_query: Option<String>,
    #[serde(default)]
    pub selected_ids: Vec<u32>,
}

pub(crate) fn legacy_planner_game() -> Game {
    Game::Poe2
}

#[derive(Debug, Clone)]
pub struct TreeNode {
    pub id: u32,
    pub passive_id: Option<String>,
    pub x: f64,
    pub y: f64,
    pub name: String,
    search_text: String,
    pub ascendancy: Option<String>,
    pub neighbors: Vec<u32>,
    pub is_class_start: bool,
    class_start_indices: Vec<u32>,
    pub is_ascendancy_start: bool,
    pub is_mastery: bool,
    allocatable_mastery: bool,
    pub is_blighted: bool,
    pub is_notable: bool,
    pub is_keystone: bool,
    pub is_jewel_socket: bool,
    pub is_generic_attribute: bool,
}

impl TreeNode {
    /// A passive that can be represented in the native planned tree, rather
    /// than a start, placeholder, mastery label, or anoint-only node.
    pub fn is_playable(&self) -> bool {
        self.passive_id.as_ref().is_some_and(|id| !id.is_empty())
            && !self.name.is_empty()
            && !self.is_class_start
            && !self.is_ascendancy_start
            && (!self.is_mastery || self.allocatable_mastery)
            && !self.is_blighted
    }

    /// A normal small passive, useful for matching the ordinary tree's
    /// repeating node features independently of special artwork.
    pub fn is_ordinary(&self) -> bool {
        self.is_playable()
            && !self.is_mastery
            && self.ascendancy.is_none()
            && !self.is_notable
            && !self.is_keystone
            && !self.is_jewel_socket
    }
}

#[derive(Debug, Clone)]
pub struct TreeEdge {
    pub from: u32,
    pub to: u32,
    pub center: Option<(f64, f64)>,
    /// True for the default orbit of a shared node group, not an explicit
    /// edge-specific center. The distinction resolves opposite orbit slots.
    pub shared_orbit: bool,
}

#[derive(Debug, Clone)]
pub struct TreeGraph {
    pub game: Game,
    ascendancy_names: BTreeMap<String, String>,
    ascendancy_classes: BTreeMap<String, usize>,
    // Alternate ascendancies may reuse one public base branch. These are
    // explicit export relationships, not matches based on names or bonuses.
    ascendancy_bases: BTreeMap<String, String>,
    overrides: BTreeMap<u32, TreeOverride>,
    pub ascendancy_wheels: Vec<AscendancyWheel>,
    pub edges: Vec<TreeEdge>,
    pub nodes: BTreeMap<u32, TreeNode>,
    pub tree_version: u32,
}

#[derive(Debug, Clone)]
struct TreeOverride {
    slot: u32,
    passive_id: String,
    name: String,
    search_text: String,
    class: usize,
    ascendancy: Option<String>,
    is_notable: Option<bool>,
}

/// Only an explicitly selected replacement or a declared/inferred
/// ascendancy establishes the planned class. A shared start alone is not
/// enough to identify which class's alternate skills the planner uses.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlannedContext {
    class: Option<usize>,
    ascendancy: Option<String>,
}

#[derive(Deserialize)]
struct ExportGraph {
    tree: String,
    #[serde(default)]
    classes: Vec<ExportClass>,
    nodes: BTreeMap<String, ExportNode>,
    #[serde(default)]
    groups: BTreeMap<u32, ExportGroup>,
    #[serde(default)]
    edges: Vec<ExportEdge>,
    #[serde(default, rename = "skillOverrides")]
    skill_overrides: BTreeMap<u32, ExportSkillOverride>,
    #[serde(default)]
    tree_version: Option<u32>,
}

#[derive(Deserialize)]
struct ExportGroup {
    x: Option<f64>,
    y: Option<f64>,
}

#[derive(Deserialize)]
struct ExportClass {
    #[serde(default)]
    ascendancies: Vec<ExportAscendancy>,
    #[serde(default, rename = "overridePairs", deserialize_with = "override_pairs")]
    override_pairs: BTreeMap<u32, u32>,
}
#[derive(Deserialize)]
struct ExportAscendancy {
    #[serde(rename = "offsetX")]
    offset_x: Option<f64>,
    #[serde(rename = "offsetY")]
    offset_y: Option<f64>,
    id: Option<String>,
    name: Option<String>,
    #[serde(default, rename = "overridePairs", deserialize_with = "override_pairs")]
    override_pairs: BTreeMap<u32, u32>,
}

// The official export represents an absent override set as either an
// empty object or an empty array. Nonempty sets are numeric slot→skill maps.
fn override_pairs<'de, D>(deserializer: D) -> std::result::Result<BTreeMap<u32, u32>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Pairs {
        Map(BTreeMap<String, u32>),
        Empty([(); 0]),
    }
    match Pairs::deserialize(deserializer)? {
        Pairs::Map(pairs) => pairs
            .into_iter()
            .map(|(slot, id)| {
                slot.parse()
                    .map(|slot| (slot, id))
                    .map_err(serde::de::Error::custom)
            })
            .collect(),
        Pairs::Empty(_) => Ok(BTreeMap::new()),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExportSkillOverride {
    id: Option<String>,
    skill: Option<u32>,
    name: Option<String>,
    stats: Option<Vec<String>>,
    ascendancy_id: Option<String>,
    is_notable: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExportNode {
    id: Option<String>,
    skill: Option<u32>,
    name: Option<String>,
    stats: Option<Vec<String>>,
    x: Option<f64>,
    y: Option<f64>,
    group: Option<u32>,
    orbit: Option<u32>,
    ascendancy_id: Option<String>,
    class_start_index: Option<Vec<u32>>,
    #[serde(default)]
    is_ascendancy_start: bool,
    #[serde(default)]
    is_mastery: bool,
    #[serde(default)]
    is_blighted: bool,
    #[serde(default)]
    is_notable: bool,
    #[serde(default)]
    is_keystone: bool,
    #[serde(default)]
    is_jewel_socket: bool,
    #[serde(default)]
    is_generic_attribute: bool,
    #[serde(rename = "in", default)]
    incoming: Vec<ExportNodeId>,
    #[serde(default)]
    out: Vec<ExportNodeId>,
    #[serde(default)]
    connections: Vec<ExportConnection>,
}

impl ExportNode {
    fn search_kind(&self) -> &'static str {
        if self.is_keystone {
            "keystone"
        } else if self.is_notable {
            "notable"
        } else if self.is_jewel_socket {
            "jewel socket"
        } else if self.is_mastery {
            "mastery"
        } else {
            ""
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ExportNodeId {
    Number(u32),
    String(String),
}

impl ExportNodeId {
    fn numeric(&self) -> Result<Option<u32>> {
        match self {
            Self::Number(id) => Ok(Some(*id)),
            Self::String(id) if id == "root" => Ok(None),
            Self::String(id) => Ok(Some(id.parse().context("Invalid numeric graph link")?)),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExportEdge {
    from: ExportNodeId,
    #[serde(flatten)]
    connection: ExportConnection,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExportConnection {
    to: ExportNodeId,
    orbit: Option<u32>,
    orbit_x: Option<f64>,
    orbit_y: Option<f64>,
}

fn shared_orbit_center(
    from: u32,
    to: u32,
    node_orbits: &BTreeMap<u32, (u32, u32)>,
    groups: &BTreeMap<u32, ExportGroup>,
    nodes: &BTreeMap<u32, TreeNode>,
) -> Option<(f64, f64)> {
    let &(group, orbit) = node_orbits.get(&from)?;
    if orbit == 0 || node_orbits.get(&to) != Some(&(group, orbit)) {
        return None;
    }
    let group = groups.get(&group)?;
    let center = (group.x?, group.y?);
    if ![center.0, center.1]
        .iter()
        .all(|v| v.is_finite() && v.abs() <= 1e7)
    {
        return None;
    }
    let a = nodes.get(&from)?;
    let b = nodes.get(&to)?;
    CircularArc::new((a.x, a.y), (b.x, b.y), center, true)?;
    Some(center)
}

impl TreeGraph {
    /// Reconstruct classic passive positions from the public group and orbit data.
    fn from_poe1_json(input: &str) -> Result<Self> {
        Self::assemble(poe1_tree::parse(input)?, Game::Poe1, POE1_TREE_VERSION)
    }

    /// The PoE2 export includes positions and separate native-guide string IDs.
    pub fn from_json(input: &str) -> Result<Self> {
        Self::from_poe2_json(input, TREE_VERSION)
    }

    fn from_poe2_json(input: &str, revision: u32) -> Result<Self> {
        ensure!(
            input.len() <= MAX_TREE_BYTES,
            "Passive tree export is too large"
        );
        let raw: ExportGraph =
            serde_json::from_str(input).context("Invalid passive tree export")?;
        Self::assemble(raw, Game::Poe2, revision)
    }

    fn assemble(raw: ExportGraph, game: Game, tree_version: u32) -> Result<Self> {
        ensure!(raw.tree == "Default", "Expected the default passive tree");
        ensure!(
            raw.tree_version
                .is_none_or(|version| version == tree_version),
            "Unsupported passive tree revision"
        );
        ensure!(
            !raw.nodes.is_empty() && raw.nodes.len() <= MAX_TREE_NODES,
            "Invalid passive node count"
        );

        let mut declared_edges = raw.edges;
        let mut nodes = BTreeMap::new();
        let mut node_orbits = BTreeMap::new();
        let mut edges = BTreeSet::new();
        let mut passive_ids = BTreeSet::new();
        for (key, node) in raw.nodes {
            if key == "root" {
                continue;
            }
            let id: u32 = key.parse().context("Invalid numeric passive tree key")?;
            let search_text = search::node_text(
                node.name.as_deref().unwrap_or_default(),
                node.stats.as_deref().unwrap_or_default(),
                node.search_kind(),
            );
            ensure!(
                node.skill.is_none_or(|skill| skill == id),
                "Conflicting passive node number"
            );
            let x = node.x.context("Missing passive node x coordinate")?;
            let y = node.y.context("Missing passive node y coordinate")?;
            ensure!(
                x.is_finite() && y.is_finite() && x.abs() <= 1e7 && y.abs() <= 1e7,
                "Invalid passive node coordinate"
            );
            let passive_id = node.id.filter(|id| !id.is_empty());
            if let Some(group_orbit) = node.group.zip(node.orbit) {
                node_orbits.insert(id, group_orbit);
            }
            if let Some(passive_id) = &passive_id {
                ensure!(
                    passive_ids.insert(passive_id.clone()),
                    "Duplicate documented passive ID"
                );
            }
            for link in node.incoming.iter().chain(&node.out) {
                if let Some(other) = link.numeric()? {
                    if id != other {
                        edges.insert((id.min(other), id.max(other)));
                    }
                }
            }
            // 1.0 moved orbit overrides from the top-level edge list onto
            // their source nodes. Both formats describe the same geometry.
            declared_edges.extend(node.connections.into_iter().map(|connection| ExportEdge {
                from: ExportNodeId::Number(id),
                connection,
            }));
            let old = nodes.insert(
                id,
                TreeNode {
                    id,
                    passive_id,
                    x,
                    y,
                    search_text,
                    name: node.name.context("Missing passive node name")?,
                    ascendancy: node.ascendancy_id.filter(|id| !id.is_empty()),
                    neighbors: Vec::new(),
                    is_class_start: node.class_start_index.is_some(),
                    class_start_indices: node.class_start_index.unwrap_or_default(),
                    is_ascendancy_start: node.is_ascendancy_start,
                    is_mastery: node.is_mastery,
                    allocatable_mastery: game == Game::Poe1 && node.is_mastery,
                    is_blighted: node.is_blighted,
                    is_notable: node.is_notable,
                    is_keystone: node.is_keystone,
                    is_jewel_socket: node.is_jewel_socket,
                    is_generic_attribute: node.is_generic_attribute,
                },
            );
            ensure!(old.is_none(), "Duplicate numeric passive node ID");
        }
        ensure!(!nodes.is_empty(), "No numeric passive nodes in export");
        let mut explicit_edges = BTreeMap::new();
        for ExportEdge {
            from,
            connection: edge,
        } in declared_edges
        {
            if let (Some(from), Some(to)) = (from.numeric()?, edge.to.numeric()?) {
                if from == to {
                    continue;
                }
                let (center, shared_orbit) = match (edge.orbit_x, edge.orbit_y) {
                    (Some(x), Some(y)) => {
                        ensure!(
                            x.is_finite() && y.is_finite() && x.abs() <= 1e7 && y.abs() <= 1e7,
                            "Invalid passive edge orbit center"
                        );
                        (Some((x, y)), false)
                    }
                    (None, None) if edge.orbit.is_none() => {
                        // No edge override means the default shared group
                        // orbit. In particular, an absent orbit is not the
                        // same as an explicit orbit:0 straight connector.
                        let center =
                            shared_orbit_center(from, to, &node_orbits, &raw.groups, &nodes);
                        (center, center.is_some())
                    }
                    (None, None) if edge.orbit == Some(0) => (None, false),
                    (None, None) => bail!("Missing passive edge orbit center"),
                    _ => bail!("Incomplete passive edge orbit center"),
                };
                let key = (from.min(to), from.max(to));
                edges.insert(key);
                ensure!(
                    explicit_edges
                        .insert(
                            key,
                            TreeEdge {
                                from,
                                to,
                                center,
                                shared_orbit
                            }
                        )
                        .is_none(),
                    "Duplicate explicit passive tree edge"
                );
            }
        }
        let mut graph_edges = Vec::with_capacity(edges.len());
        for (a, b) in edges {
            ensure!(
                nodes.contains_key(&a) && nodes.contains_key(&b),
                "Dangling passive tree link"
            );
            nodes.get_mut(&a).unwrap().neighbors.push(b);
            nodes.get_mut(&b).unwrap().neighbors.push(a);
            graph_edges.push(explicit_edges.remove(&(a, b)).unwrap_or_else(|| {
                let center = shared_orbit_center(a, b, &node_orbits, &raw.groups, &nodes);
                TreeEdge {
                    from: a,
                    to: b,
                    center,
                    shared_orbit: center.is_some(),
                }
            }));
        }
        for node in nodes.values_mut() {
            node.neighbors.sort_unstable();
        }
        let mut ascendancy_names = BTreeMap::new();
        let mut ascendancy_classes = BTreeMap::new();
        for (class_index, class) in raw.classes.iter().enumerate() {
            for branch in &class.ascendancies {
                let Some((id, name)) = branch.id.as_ref().zip(branch.name.as_ref()) else {
                    continue;
                };
                if id.is_empty() || name.is_empty() {
                    continue;
                }
                ascendancy_names.insert(id.clone(), name.clone());
                ensure!(
                    ascendancy_classes.insert(id.clone(), class_index).is_none(),
                    "Duplicate public ascendancy ID"
                );
            }
        }

        // Only explicit public replacement pairs establish corresponding
        // positions. skillOverrides itself has no geometry; for example,
        // a generic attribute choice can apply to many unrelated slots.
        // Keep replacement identities outside the registration node map.
        let mut overrides = BTreeMap::new();
        let mut ascendancy_bases = BTreeMap::new();
        for (class_index, class) in raw.classes.iter().enumerate() {
            let contexts = std::iter::once((None, &class.override_pairs)).chain(
                class.ascendancies.iter().filter_map(|branch| {
                    branch
                        .id
                        .as_deref()
                        .map(|id| (Some(id), &branch.override_pairs))
                }),
            );
            for (branch, pairs) in contexts {
                for (&slot, &id) in pairs {
                    let Some(base) = nodes.get(&slot) else {
                        // The pinned export includes two obsolete Druid
                        // pairs without an original spatial node. There is
                        // no position to recover, so never invent one.
                        continue;
                    };
                    let replacement = raw
                        .skill_overrides
                        .get(&id)
                        .context("Missing public replacement skill metadata")?;
                    ensure!(
                        base.is_playable() && !nodes.contains_key(&id),
                        "Invalid public replacement slot"
                    );
                    ensure!(
                        replacement.skill.is_none_or(|skill| skill == id),
                        "Conflicting replacement skill number"
                    );
                    let passive_id = replacement
                        .id
                        .as_ref()
                        .filter(|id| !id.is_empty())
                        .context("Missing documented replacement ID")?;
                    let name = replacement
                        .name
                        .as_ref()
                        .filter(|name| !name.is_empty())
                        .context("Missing replacement name")?;
                    ensure!(
                        passive_ids.insert(passive_id.clone()),
                        "Duplicate documented replacement ID"
                    );
                    ensure!(
                        replacement
                            .ascendancy_id
                            .as_deref()
                            .is_none_or(|id| Some(id) == branch),
                        "Conflicting replacement ascendancy"
                    );
                    if let Some(branch) = branch {
                        ensure!(
                            ascendancy_classes.get(branch) == Some(&class_index),
                            "Unknown replacement ascendancy"
                        );
                        if let Some(base_branch) = &base.ascendancy {
                            ensure!(
                                ascendancy_classes
                                    .get(base_branch)
                                    .is_none_or(|class| *class == class_index),
                                "Replacement points into another class's ascendancy"
                            );
                            if base_branch != branch {
                                let previous =
                                    ascendancy_bases.insert(branch.to_owned(), base_branch.clone());
                                ensure!(
                                    previous.as_ref().is_none_or(|prior| prior == base_branch),
                                    "Replacement uses inconsistent base ascendancy branches"
                                );
                            }
                        }
                    } else {
                        ensure!(
                            base.ascendancy.is_none(),
                            "Class replacement points into an ascendancy"
                        );
                    }
                    let old = overrides.insert(
                        id,
                        TreeOverride {
                            slot,
                            passive_id: passive_id.clone(),
                            name: name.clone(),
                            search_text: search::node_text(
                                name,
                                replacement.stats.as_deref().unwrap_or_default(),
                                if replacement.is_notable.unwrap_or(base.is_notable) {
                                    "notable"
                                } else {
                                    ""
                                },
                            ),
                            class: class_index,
                            ascendancy: branch.map(str::to_owned),
                            is_notable: replacement.is_notable,
                        },
                    );
                    ensure!(old.is_none(), "Ambiguous replacement skill position");
                }
            }
        }
        let ascendancy_wheels = ascendancy::layouts(
            game,
            &raw.classes,
            &nodes,
            &graph_edges,
            &ascendancy_bases,
            &overrides,
        );
        Ok(Self {
            ascendancy_wheels,
            ascendancy_names,
            ascendancy_classes,
            ascendancy_bases,
            overrides,
            edges: graph_edges,
            nodes,
            tree_version,
            game,
        })
    }

    /// Verify exact versioned export bytes before parsing. Use this for
    /// runtime downloads, cached copies, and manually supplied data files:
    /// the GGG JSON itself does not identify its patch.
    pub fn from_pinned_json(input: &str) -> Result<Self> {
        Self::from_pinned_json_for(Game::Poe2, input)
    }

    pub fn from_pinned_json_for(game: Game, input: &str) -> Result<Self> {
        use sha2::{Digest, Sha256};
        ensure!(
            input.len() <= MAX_TREE_BYTES,
            "Passive tree export is too large"
        );
        let checksum = format!("{:x}", Sha256::digest(input.as_bytes()));
        let export = TREE_EXPORTS
            .iter()
            .find(|e| e.game == game && e.sha256 == checksum)
            .with_context(|| {
                format!(
                    "Passive tree export does not match the pinned {} data",
                    game.as_str()
                )
            })?;
        match game {
            Game::Poe1 => Self::from_poe1_json(input),
            Game::Poe2 => Self::from_poe2_json(input, export.revision),
        }
    }

    pub fn can_project_selection(&self, selection: &BuildSelection) -> bool {
        match self.game {
            Game::Poe2 => planned_passives(selection, self).is_ok(),
            Game::Poe1 => {
                selection.game == self.game
                    && selection.tree_version == self.tree_version
                    && selection.weapon_sets.is_empty()
            }
        }
    }

    /// Text fallback for the real site's search input when its canvas
    /// result IDs aren't exposed. This is public stat/name matching, not
    /// the site's private search or node-power calculation.
    pub fn search_nodes(&self, query: &str) -> Vec<u32> {
        self.search_nodes_for_plan(query, None)
    }

    /// Match the effective public skill at each slot for the authoritative
    /// planned class/branch, or only base skills if the class is unknown.
    /// A class replacement supersedes the base node's name and stats.
    pub fn search_nodes_for_plan(&self, query: &str, context: Option<&PlannedContext>) -> Vec<u32> {
        let Some(query) = search::NodeQuery::parse(query) else {
            return Vec::new();
        };
        let replacements = context
            .map(|c| self.effective_replacements(c))
            .unwrap_or_default();
        let mut matches = Vec::new();
        for node in self.nodes.values().filter(|n| n.is_playable()) {
            let (id, text) = replacements
                .get(&node.id)
                .map_or((node.id, node.search_text.as_str()), |(id, replacement)| {
                    (*id, replacement.search_text.as_str())
                });
            match query.matches(id, text) {
                Some(true) => matches.push(id),
                Some(false) => (),
                None => return Vec::new(),
            }
        }
        matches.sort_unstable();
        matches
    }

    /// Resolve authoritative planned metadata before using any replacement
    /// pair. This is independent of the game character's unknown class.
    pub fn planned_context(&self, selection: &BuildSelection) -> Result<PlannedContext> {
        ensure!(
            selection.game == self.game && selection.tree_version == self.tree_version,
            "Selected build tree revision does not match the pinned public export"
        );
        if self.game == Game::Poe1 {
            // Generated cluster-jewel passives and bloodline specializations can coexist
            // with the main ascendancy. Only placed nodes supply base-tree geometry.
            let ascendancy = selection
                .ascendancy
                .as_deref()
                .and_then(|s| self.ascendancy_id(s).ok())
                .or_else(|| {
                    selection
                        .nodes
                        .iter()
                        .filter_map(|id| self.nodes.get(id)?.ascendancy.as_ref())
                        .find(|name| self.ascendancy_classes.contains_key(*name))
                        .cloned()
                });
            return Ok(PlannedContext {
                class: ascendancy
                    .as_ref()
                    .and_then(|s| self.ascendancy_classes.get(s))
                    .copied(),
                ascendancy,
            });
        }
        let mut context = PlannedContext {
            class: None,
            ascendancy: selection
                .ascendancy
                .as_deref()
                .map(|requested| self.ascendancy_id(requested))
                .transpose()?,
        };
        // Explicit replacement skills identify their class and sometimes
        // an alternate branch. Infer those first, regardless of list order.
        for id in &selection.nodes {
            if let Some(replacement) = self.overrides.get(id) {
                ensure!(
                    context.class.is_none_or(|class| class == replacement.class),
                    "Selection contains inconsistent class replacements"
                );
                context.class = Some(replacement.class);
                if let Some(branch) = &replacement.ascendancy {
                    ensure!(
                        context
                            .ascendancy
                            .as_ref()
                            .is_none_or(|current| current == branch),
                        "Selection contains inconsistent ascendancies"
                    );
                    context.ascendancy.get_or_insert_with(|| branch.clone());
                }
            }
        }
        // Base nodes may identify a branch or be reused by its explicitly
        // documented alternate. Never infer an alternate merely from its
        // shared base nodes.
        for &id in &selection.nodes {
            let node = self
                .spatial_slot(id)
                .context("Selected passive is not present in this tree revision")?;
            if let Some(branch) = &node.ascendancy {
                ensure!(
                    context
                        .ascendancy
                        .as_ref()
                        .is_none_or(|current| current == branch
                            || self.ascendancy_bases.get(current) == Some(branch)),
                    "Selection contains inconsistent ascendancies"
                );
                context.ascendancy.get_or_insert_with(|| branch.clone());
            }
        }
        if let Some(class) = context
            .ascendancy
            .as_ref()
            .and_then(|branch| self.ascendancy_classes.get(branch))
            .copied()
        {
            ensure!(
                context.class.is_none_or(|current| current == class),
                "Selection contains class replacements from another ascendancy"
            );
            context.class = Some(class);
        }
        if let Some(class) = context.class {
            for &id in &selection.nodes {
                let node = self.spatial_slot(id).unwrap(); // all slots checked above
                if node.is_class_start {
                    ensure!(
                        node.class_start_indices
                            .iter()
                            .any(|&candidate| candidate as usize == class),
                        "Selection class conflicts with a selected start anchor"
                    );
                }
            }
        }
        Ok(context)
    }

    fn effective_replacements(
        &self,
        context: &PlannedContext,
    ) -> BTreeMap<u32, (u32, &TreeOverride)> {
        let mut replacements = BTreeMap::new();
        if let Some(class) = context.class {
            replacements.extend(self.overrides.iter().filter_map(|(&id, r)| {
                (r.class == class && r.ascendancy.is_none()).then_some((r.slot, (id, r)))
            }));
        }
        if let Some(branch) = context.ascendancy.as_deref() {
            // If both contexts explicitly replace a slot, the specific
            // ascendancy metadata takes priority over its class metadata.
            replacements.extend(self.overrides.iter().filter_map(|(&id, r)| {
                (r.ascendancy.as_deref() == Some(branch)).then_some((r.slot, (id, r)))
            }));
        }
        replacements
    }

    fn spatial_slot(&self, id: u32) -> Option<&TreeNode> {
        self.nodes.get(
            &self
                .overrides
                .get(&id)
                .map_or(id, |replacement| replacement.slot),
        )
    }

    /// Resolve an original or explicitly replaced skill to a unique main
    /// tree position. This is only a geometric relationship: the actual
    /// passive's name and bonuses can differ for another class/ascendancy.
    pub fn main_tree_slot(&self, id: u32) -> Option<u32> {
        self.spatial_slot(id)
            .filter(|node| node.is_playable() && node.ascendancy.is_none())
            .map(|node| node.id)
    }

    fn ascendancy_id(&self, requested: &str) -> Result<String> {
        // Site selection may carry either the documented ID or the visible
        // ascendancy name. Exclude empty/unreleased placeholder branches.
        // Some public start node labels retain internal/older names
        // (e.g. Gambler), while class metadata has the current UI name.
        let class_matches: BTreeSet<_> = self
            .ascendancy_names
            .iter()
            .filter(|(id, name)| {
                id.eq_ignore_ascii_case(requested) || name.eq_ignore_ascii_case(requested)
            })
            .map(|(id, _)| id.clone())
            .collect();
        if class_matches.len() == 1 {
            return Ok(class_matches.into_iter().next().unwrap());
        }
        ensure!(
            class_matches.is_empty(),
            "Selected ascendancy name is ambiguous"
        );
        let mut matches = BTreeSet::new();
        for node in self.nodes.values() {
            if node.passive_id.is_none() {
                continue;
            }
            if let Some(id) = &node.ascendancy {
                if id.eq_ignore_ascii_case(requested)
                    || (node.is_ascendancy_start && node.name.eq_ignore_ascii_case(requested))
                {
                    matches.insert(id.clone());
                }
            }
        }
        ensure!(
            matches.len() == 1,
            "Selected ascendancy is unknown or ambiguous in this tree revision"
        );
        Ok(matches.into_iter().next().unwrap())
    }
}

/// Import a single Firefox profile, never cookies, login sessions, engine
/// tokens, or another origin. Opening SQLite on the live browser files can
/// touch its lock/shared-memory files, so even recovery is done on a private
/// bounded snapshot.
pub fn import_firefox(explicit_profile: Option<&Path>) -> Result<BTreeMap<String, String>> {
    import_firefox_for(Game::Poe2, explicit_profile)
}

pub fn import_firefox_for(
    game: Game,
    explicit_profile: Option<&Path>,
) -> Result<BTreeMap<String, String>> {
    let profile = match explicit_profile {
        Some(path) => path.to_path_buf(),
        None => discover_firefox_profile(&firefox_roots())?,
    };
    let source = safe_origin_db(&profile)?;
    let (_temp, snapshot) = snapshot_database(&source)?;
    // SQLite can reconstruct a WAL index or roll back an unfinished
    // transaction here, on the temporary files only.
    let conn = Connection::open_with_flags(
        snapshot,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .context("Cannot read Firefox's temporary Solved Exile snapshot")?;
    conn.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON;")?;
    let page_count: u32 = conn.query_row("PRAGMA page_count", [], |r| r.get(0))?;
    let page_size: u32 = conn.query_row("PRAGMA page_size", [], |r| r.get(0))?;
    ensure!(
        u64::from(page_count).saturating_mul(u64::from(page_size)) <= MAX_SNAPSHOT_BYTES,
        "Firefox snapshot exceeds storage limit"
    );
    let integrity: String = conn.query_row("PRAGMA quick_check(1)", [], |r| r.get(0))?;
    ensure!(
        integrity == "ok",
        "Firefox Solved Exile snapshot is inconsistent"
    );
    let schema: String = conn
        .query_row(
            "SELECT sql FROM sqlite_schema WHERE type='table' AND name='data'",
            [],
            |r| r.get(0),
        )
        .context("Missing Firefox local-storage data table")?;
    ensure!(
        schema.to_ascii_uppercase().starts_with("CREATE TABLE"),
        "Unexpected Firefox local-storage table"
    );

    let mut map = BTreeMap::new();
    let mut decoded_bytes = 0usize;
    let prefix = game.storage_prefix();
    let library_key = format!("{prefix}builds_v1");
    let recovery_key = format!("{prefix}tab_recovery_v1");
    let keys = [
        library_key.clone(),
        format!("{prefix}active_build"),
        format!("{prefix}build_folders_v1"),
        format!("{prefix}active_tab"),
        recovery_key.clone(),
    ];
    for key in keys
        .iter()
        .map(String::as_str)
        .chain(SHARED_KEYS.iter().copied())
    {
        if let Some(value) = read_storage_value(&conn, key)? {
            add_import_size(&mut decoded_bytes, value.len())?;
            if key == recovery_key {
                // Recovery can contain serialized engine model tokens rather
                // than a normal share code. Never forward the opaque models.
                if let Some(recovery) = sanitize_recovery(&value)? {
                    map.insert(key.to_owned(), recovery);
                }
            } else {
                map.insert(key.to_owned(), sanitize_build_storage(value)?);
            }
        }
    }

    // Request each known local build's exact history key. Do not select
    // values by a broad prefix (which can also match unrelated/private keys).
    if let Some(library) = map.get(&library_key) {
        #[derive(Deserialize)]
        struct StoredBuild {
            id: String,
        }
        let builds: Vec<StoredBuild> = serde_json::from_str(library)
            .map_err(|_| anyhow::anyhow!("Invalid Firefox saved-build library"))?;
        ensure!(builds.len() <= MAX_LOCAL_BUILDS, "Too many stored builds");
        let ids: BTreeSet<_> = builds.into_iter().map(|build| build.id).collect();
        for id in ids {
            if !id.starts_with("b_")
                || id.len() > 128
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            {
                continue;
            }
            let key = format!("{prefix}history_v1:local:{id}");
            if let Some(history) = read_storage_value(&conn, &key)? {
                add_import_size(&mut decoded_bytes, history.len())?;
                map.insert(key, sanitize_build_storage(history)?);
            }
        }
    }
    Ok(map)
}

fn scrub_credentials(value: &mut Value) {
    match value {
        Value::Object(object) => {
            object.retain(|key, _| {
                let normalized: String = key
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric())
                    .map(|c| c.to_ascii_lowercase())
                    .collect();
                !matches!(
                    normalized.as_str(),
                    "auth"
                        | "authtoken"
                        | "authorization"
                        | "accesstoken"
                        | "refreshtoken"
                        | "sessiontoken"
                        | "idtoken"
                        | "token"
                        | "password"
                        | "credentials"
                        | "cookie"
                        | "cookies"
                        | "secret"
                        | "apikey"
                        | "clientsecret"
                )
            });
            for child in object.values_mut() {
                scrub_credentials(child);
            }
        }
        Value::Array(array) => {
            for child in array {
                scrub_credentials(child);
            }
        }
        _ => {}
    }
}
fn sanitize_build_storage(value: String) -> Result<String> {
    // Some UI preferences contain plain strings. Keep them as stored;
    // JSON objects and arrays may contain nested extension fields.
    if !matches!(value.trim_start().chars().next(), Some('{' | '[')) {
        return Ok(value);
    }
    let mut parsed: Value = serde_json::from_str(&value).context("Invalid saved build data")?;
    let before = parsed.clone();
    scrub_credentials(&mut parsed);
    if before == parsed {
        Ok(value)
    } else {
        Ok(serde_json::to_string(&parsed)?)
    }
}

fn add_import_size(total: &mut usize, value_bytes: usize) -> Result<()> {
    *total = total.saturating_add(value_bytes);
    ensure!(
        *total <= MAX_IMPORT_BYTES,
        "Firefox build import exceeds decoded size limit"
    );
    Ok(())
}

fn read_storage_value(conn: &Connection, key: &str) -> Result<Option<String>> {
    let mut statement = conn.prepare(
        "SELECT utf16_length, conversion_type, compression_type, value
         FROM data WHERE key = ?1",
    )?;
    let mut rows = statement.query([key])?;
    let Some(row) = rows.next()? else {
        return Ok(None);
    };
    let utf16_length: usize = row
        .get::<_, i64>(0)?
        .try_into()
        .context("Invalid Firefox value length")?;
    let conversion_type: i32 = row.get(1)?;
    let compression_type: i32 = row.get(2)?;
    let bytes = row
        .get_ref(3)?
        .as_blob()
        .context("Expected a Firefox local-storage blob")?;
    let value = decode_storage_value(utf16_length, conversion_type, compression_type, bytes)?;
    ensure!(
        rows.next()?.is_none(),
        "Duplicate Firefox local-storage key"
    );
    Ok(Some(value))
}

fn decode_storage_value(
    utf16_length: usize,
    conversion_type: i32,
    compression_type: i32,
    raw: &[u8],
) -> Result<String> {
    ensure!(
        raw.len() <= MAX_VALUE_BYTES && utf16_length <= MAX_VALUE_BYTES,
        "Firefox value exceeds import size limit"
    );
    let decoded = match compression_type {
        0 => raw.to_vec(),
        1 => {
            // Raw Snappy stores the output length in its header. Check it
            // before allocating the decompression buffer.
            let size = snap::raw::decompress_len(raw).context("Invalid Firefox Snappy header")?;
            ensure!(
                size <= MAX_VALUE_BYTES,
                "Firefox Snappy value exceeds decoded size limit"
            );
            snap::raw::Decoder::new()
                .decompress_vec(raw)
                .context("Invalid Firefox Snappy value")?
        }
        _ => bail!("Unsupported Firefox compression format"),
    };
    let text = match conversion_type {
        1 => String::from_utf8(decoded)
            .map_err(|_| anyhow::anyhow!("Invalid Firefox UTF-8 value"))?,
        0 => {
            // Firefox stores raw native UTF-16 code units when UTF-8
            // conversion was impossible. Import losslessly or reject.
            ensure!(
                decoded.len() % 2 == 0,
                "Invalid Firefox UTF-16 value length"
            );
            let units: Vec<u16> = decoded
                .chunks_exact(2)
                .map(|bytes| u16::from_ne_bytes([bytes[0], bytes[1]]))
                .collect();
            String::from_utf16(&units)
                .map_err(|_| anyhow::anyhow!("Invalid Firefox UTF-16 value"))?
        }
        _ => bail!("Unsupported Firefox string conversion format"),
    };
    ensure!(
        text.len() <= MAX_VALUE_BYTES && text.encode_utf16().count() == utf16_length,
        "Firefox value length does not match its metadata"
    );
    Ok(text)
}

fn sanitize_recovery(input: &str) -> Result<Option<String>> {
    let entries: Vec<Value> = serde_json::from_str(input)
        .map_err(|_| anyhow::anyhow!("Invalid Firefox tab recovery data"))?;
    let mut safe = Vec::new();
    for entry in entries {
        let Some(entry) = entry.as_object() else {
            continue;
        };
        if entry.get("model").and_then(Value::as_bool) != Some(false) {
            continue;
        }
        let Some(code) = entry
            .get("code")
            .and_then(Value::as_str)
            .filter(|code| browser_bundle::saved_code(code))
            .or_else(|| {
                entry
                    .get("savedCode")
                    .and_then(Value::as_str)
                    .filter(|code| browser_bundle::saved_code(code))
            })
        else {
            continue;
        };
        let Some(id) = entry.get("id").and_then(Value::as_str) else {
            continue;
        };
        let mut clean = Map::new();
        clean.insert("model".into(), Value::Bool(false));
        clean.insert("code".into(), Value::String(code.to_owned()));
        clean.insert("id".into(), Value::String(id.to_owned()));
        for key in ["at", "name", "className", "ascendancy", "level", "edits"] {
            if let Some(value) = entry
                .get(key)
                .filter(|v| v.is_string() || v.is_number() || v.is_boolean() || v.is_null())
            {
                clean.insert(key.into(), value.clone());
            }
        }
        if let Some(value) = entry
            .get("savedCode")
            .filter(|v| v.is_null() || v.as_str().is_some_and(browser_bundle::saved_code))
        {
            clean.insert("savedCode".into(), value.clone());
        }
        if let Some(keys) = entry.get("keys").and_then(Value::as_object) {
            let mut clean_keys = Map::new();
            for key in ["solved_exile_draft_build_name", "solved_exile_active_tab"] {
                if let Some(value) = keys.get(key).filter(|v| v.is_null() || v.is_string()) {
                    clean_keys.insert(key.into(), value.clone());
                }
            }
            // A non-null model recovery active selection can itself contain
            // serialized opaque state; never import it.
            if keys
                .get("solved_exile_active_build")
                .is_some_and(Value::is_null)
            {
                clean_keys.insert("solved_exile_active_build".into(), Value::Null);
            }
            clean.insert("keys".into(), Value::Object(clean_keys));
        }
        safe.push(Value::Object(clean));
    }
    if safe.is_empty() {
        Ok(None)
    } else {
        Ok(Some(serde_json::to_string(&safe)?))
    }
}

fn firefox_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if let Some(home) = dirs::home_dir() {
        #[cfg(target_os = "linux")]
        {
            roots.push(home.join(".mozilla/firefox"));
            roots.push(home.join("snap/firefox/common/.mozilla/firefox"));
            roots.push(home.join(".var/app/org.mozilla.firefox/.mozilla/firefox"));
        }
        #[cfg(target_os = "macos")]
        roots.push(home.join("Library/Application Support/Firefox"));
    }
    #[cfg(target_os = "windows")]
    if let Some(config) = dirs::config_dir() {
        roots.push(config.join("Mozilla/Firefox"));
    }
    roots
}

fn safe_origin_db(profile: &Path) -> Result<PathBuf> {
    let profile = profile
        .canonicalize()
        .context("Firefox profile directory not found")?;
    let expected = profile.join(ORIGIN_DB);
    let source = expected
        .canonicalize()
        .context("The Firefox profile has no Solved Exile site storage")?;
    ensure!(
        source == expected && source.is_file(),
        "Solved Exile storage does not resolve to the expected origin file"
    );
    Ok(source)
}

fn profiles_from_ini(root: &Path) -> Vec<(u8, PathBuf)> {
    let Ok(bytes) = read_limited(&root.join("profiles.ini"), MAX_CONFIG_BYTES) else {
        return Vec::new();
    };
    let Ok(text) = String::from_utf8(bytes) else {
        return Vec::new();
    };
    let mut sections = Vec::<(String, BTreeMap<&str, &str>)>::new();
    for line in text.lines().map(str::trim) {
        if let Some(name) = line
            .strip_prefix('[')
            .and_then(|line| line.strip_suffix(']'))
        {
            sections.push((name.to_owned(), BTreeMap::new()));
        } else if let Some((key, value)) = line.split_once('=') {
            if let Some((_, values)) = sections.last_mut() {
                values.insert(key.trim(), value.trim());
            }
        }
    }
    let mut profiles = Vec::new();
    for (section, values) in sections {
        if section.starts_with("Install") {
            if let Some(path) = values.get("Default") {
                if !path.is_empty() {
                    profiles.push((0, root.join(path)));
                }
            }
        } else if section.starts_with("Profile") {
            if let Some(path) = values.get("Path") {
                if path.is_empty() {
                    continue;
                }
                let path = PathBuf::from(path);
                let path = if values.get("IsRelative") == Some(&"0") {
                    path
                } else {
                    root.join(path)
                };
                let priority = if values.get("Default") == Some(&"1") {
                    1
                } else {
                    2
                };
                profiles.push((priority, path));
            }
        }
    }
    profiles
}

fn discover_firefox_profile(roots: &[PathBuf]) -> Result<PathBuf> {
    let mut candidates = Vec::new();
    for root in roots {
        candidates.extend(profiles_from_ini(root));
        // Some installations lack an INI entry for an old profile. Scan
        // only immediate profile directories, never unrelated origins.
        for parent in [root.clone(), root.join("Profiles")] {
            if let Ok(entries) = fs::read_dir(parent) {
                for entry in entries.take(256).flatten() {
                    if entry.path().is_dir() {
                        candidates.push((3, entry.path()));
                    }
                }
            }
        }
    }
    let mut found = Vec::new();
    for (priority, path) in candidates {
        if let Ok(db) = safe_origin_db(&path) {
            let modified = fs::metadata(&db)
                .and_then(|m| m.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            found.push((priority, std::cmp::Reverse(modified), path.canonicalize()?));
        }
    }
    found.sort();
    found.into_iter().next().map(|(_, _, path)| path)
        .context("No Firefox profile with Solved Exile local storage found; specify the Firefox profile directory")
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FileStamp {
    len: u64,
    modified: Option<SystemTime>,
    #[cfg(unix)]
    inode: (u64, u64),
}

fn file_stamp(path: &Path) -> Result<Option<FileStamp>> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    ensure!(
        metadata.file_type().is_file(),
        "Unexpected file type in Firefox storage snapshot"
    );
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;
    Ok(Some(FileStamp {
        len: metadata.len(),
        modified: metadata.modified().ok(),
        #[cfg(unix)]
        inode: (metadata.dev(), metadata.ino()),
    }))
}

fn snapshot_stamps(paths: &[PathBuf; 3]) -> Result<[Option<FileStamp>; 3]> {
    let stamps = [
        file_stamp(&paths[0])?,
        file_stamp(&paths[1])?,
        file_stamp(&paths[2])?,
    ];
    ensure!(
        stamps[0].is_some(),
        "Firefox Solved Exile database disappeared"
    );
    let size = stamps
        .iter()
        .flatten()
        .fold(0u64, |sum, file| sum.saturating_add(file.len));
    ensure!(
        size <= MAX_SNAPSHOT_BYTES,
        "Firefox database and journals exceed snapshot size limit"
    );
    Ok(stamps)
}

fn copy_exact(source: &Path, target: &Path, len: u64) -> Result<bool> {
    let mut input = File::open(source)?.take(len + 1);
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut output = options.open(target)?;
    let copied = io::copy(&mut input, &mut output)?;
    output.flush()?;
    Ok(copied == len)
}

fn same_contents(source: &Path, target: &Path, mut remaining: u64) -> Result<bool> {
    let mut source = File::open(source)?;
    let mut target = File::open(target)?;
    let mut a = [0; 64 * 1024];
    let mut b = [0; 64 * 1024];
    while remaining != 0 {
        let n = remaining.min(a.len() as u64) as usize;
        source.read_exact(&mut a[..n])?;
        target.read_exact(&mut b[..n])?;
        if a[..n] != b[..n] {
            return Ok(false);
        }
        remaining -= n as u64;
    }
    Ok(source.read(&mut a[..1])? == 0 && target.read(&mut b[..1])? == 0)
}

fn snapshot_once(source: &Path) -> Result<Option<(TempDir, PathBuf)>> {
    let filenames = ["data.sqlite", "data.sqlite-wal", "data.sqlite-journal"];
    let sources = filenames.map(|file| source.with_file_name(file));
    let stamps = snapshot_stamps(&sources)?;
    let mut builder = tempfile::Builder::new();
    builder.prefix("overexile-firefox-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Directory defaults can be world traversable under a normal umask.
        // The source DB is private even though only selected rows are read.
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    let directory = builder.tempdir()?;
    let targets = filenames.map(|file| directory.path().join(file));
    for i in 0..sources.len() {
        if let Some(stamp) = &stamps[i] {
            if !copy_exact(&sources[i], &targets[i], stamp.len)? {
                return Ok(None);
            }
        }
    }
    if snapshot_stamps(&sources)? != stamps {
        return Ok(None);
    }
    // Metadata alone is not sufficient: a writer can update pages without
    // changing the file length or a coarse timestamp. Require a second full
    // content match for the DB, WAL and journal, and recheck all file stamps.
    for i in 0..sources.len() {
        if let Some(stamp) = &stamps[i] {
            if !same_contents(&sources[i], &targets[i], stamp.len)? {
                return Ok(None);
            }
        }
    }
    if snapshot_stamps(&sources)? != stamps {
        return Ok(None);
    }
    Ok(Some((directory, targets[0].clone())))
}

fn snapshot_database(source: &Path) -> Result<(TempDir, PathBuf)> {
    let mut last_error = None;
    for _ in 0..3 {
        match snapshot_once(source) {
            Ok(Some(snapshot)) => return Ok(snapshot),
            Ok(None) => (),
            Err(error) => last_error = Some(error),
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let message = "Unable to obtain a stable bounded Firefox Solved Exile snapshot; retry after Firefox finishes writing";
    match last_error {
        Some(error) => Err(error.context(message)),
        None => bail!("{message}"),
    }
}

fn read_limited(path: &Path, max_bytes: usize) -> Result<Vec<u8>> {
    let mut file = File::open(path)?;
    ensure!(
        file.metadata()?.is_file() && file.metadata()?.len() <= max_bytes as u64,
        "File exceeds size limit or is not a regular file"
    );
    let mut bytes = Vec::new();
    Read::by_ref(&mut file)
        .take(max_bytes as u64 + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= max_bytes, "File exceeds size limit");
    Ok(bytes)
}

/// Encode the documented native guide without writing anything. Invalid IDs,
/// stale tree revisions and inconsistent weapon assignments fail closed.
pub fn native_guide(selection: &BuildSelection, graph: &TreeGraph) -> Result<Value> {
    native_guide_excluding(selection, graph, &BTreeSet::new())
}

/// A complete set of spent slots or the subset of states verified by the game camera.
pub trait GuideAllocations {
    fn state(&self, slot: u32) -> Allocation;
}

impl GuideAllocations for BTreeSet<u32> {
    fn state(&self, slot: u32) -> Allocation {
        if self.contains(&slot) {
            Allocation::Allocated
        } else {
            Allocation::Unallocated
        }
    }
}

impl GuideAllocations for BTreeMap<u32, Allocation> {
    fn state(&self, slot: u32) -> Allocation {
        self.get(&slot).copied().unwrap_or(Allocation::Unknown)
    }
}

struct PlannedPassives<'a> {
    entries: Vec<(u32, &'a str, u8)>,
    ascendancy: Option<String>,
}

/// Resolve the complete planner build before filtering the exported passives.
fn planned_passives<'a>(
    selection: &BuildSelection,
    graph: &'a TreeGraph,
) -> Result<PlannedPassives<'a>> {
    ensure!(
        graph.game == Game::Poe2
            && selection.game == graph.game
            && selection.tree_version == graph.tree_version,
        "Selected build tree revision does not match the pinned public export"
    );
    ensure!(
        !selection.id.trim().is_empty()
            && selection.id.len() <= 512
            && !selection.name.trim().is_empty()
            && selection.name.len() <= 4096
            && !selection.name.contains('\0'),
        "Invalid selected build identity"
    );
    ensure!(
        selection.nodes.len() <= graph.nodes.len()
            && selection.weapon_sets.len() <= graph.nodes.len()
            && selection.search_ids.len() <= MAX_TREE_NODES
            && selection.selected_ids.len() <= MAX_TREE_NODES,
        "Selection exceeds passive tree bounds"
    );

    let selected: BTreeSet<u32> = selection.nodes.iter().copied().collect();
    // Manifold Master grants one free mastery per set. Its adjacent
    // notables are the choices, the small passive leading in is shared.
    let manifold = selected
        .iter()
        .filter_map(|id| graph.nodes.get(id))
        .find(|n| {
            graph.tree_version == POE2_1_0_TREE_VERSION
                && n.passive_id.as_deref() == Some("AscendancyDuelist1ThreeWeaponSetsNode_")
        });
    let mut weapons = BTreeMap::new();
    for assignment in &selection.weapon_sets {
        ensure!(
            (assignment.set <= 2 || (assignment.set == 3 && manifold.is_some()))
                && selected.contains(&assignment.id),
            "Invalid selected passive weapon-set assignment"
        );
        if let Some(previous) = weapons.insert(assignment.id, assignment.set) {
            ensure!(
                previous == assignment.set,
                "Conflicting passive weapon-set assignments"
            );
        }
    }

    let context = graph.planned_context(selection)?;
    let replacements = graph.effective_replacements(&context);
    let mut emitted = BTreeSet::new();
    let mut slots = BTreeSet::new();
    let mut entries = Vec::with_capacity(selected.len());
    for id in &selection.nodes {
        if !emitted.insert(*id) {
            continue;
        }
        let node = graph
            .spatial_slot(*id)
            .context("Selected passive is not present in this tree revision")?;
        ensure!(
            slots.insert(node.id),
            "Selection contains two skills for one passive tree position"
        );
        let set = weapons.get(id).copied().unwrap_or(0);
        // Solved Exile includes anchors and item-granted Sinister jewel
        // sockets in the calculated tree. Neither costs a passive point.
        if node.is_class_start
            || node.is_ascendancy_start
            || (node.is_blighted && node.is_jewel_socket)
        {
            ensure!(
                node.passive_id.is_some() && set == 0,
                "Invalid selected start or item-granted socket"
            );
            continue;
        }
        ensure!(
            node.is_playable(),
            "Selection contains a passive that is not a playable tree node"
        );
        ensure!(
            node.ascendancy.is_none()
                || set == 0
                || (node.is_notable && manifold.is_some_and(|m| m.neighbors.contains(&node.id))),
            "Ascendancy passive cannot belong to a weapon set"
        );
        // GGG's .build format supports only shared and weapon sets I/II.
        // Leave set III available in the planner without marking it shared.
        if set == 3 {
            continue;
        }
        // On the 1.0 main tree, the in-game planner follows the placed
        // node (e.g. attack_speed25). A class skill such as monk_class_start19
        // changes its stats but has no position of its own. Alternate
        // ascendancies and legacy guides still use their specific skill IDs.
        let passive_id = graph
            .overrides
            .get(id)
            .or_else(|| replacements.get(&node.id).map(|(_, r)| *r))
            .filter(|r| graph.tree_version != POE2_1_0_TREE_VERSION || r.ascendancy.is_some())
            .map(|r| r.passive_id.as_str())
            .unwrap_or_else(|| node.passive_id.as_ref().unwrap());
        entries.push((node.id, passive_id, set));
    }
    Ok(PlannedPassives {
        entries,
        ascendancy: context.ascendancy,
    })
}

pub fn native_guide_excluding(
    selection: &BuildSelection,
    graph: &TreeGraph,
    allocations: &impl GuideAllocations,
) -> Result<Value> {
    guide_for_layout(selection, graph, None, allocations, &BTreeSet::new())
}

fn guide_for_layout(
    selection: &BuildSelection,
    graph: &TreeGraph,
    game_layout: Option<&TreeGraph>,
    allocations: &impl GuideAllocations,
    lit_links: &BTreeSet<(u32, u32)>,
) -> Result<Value> {
    let mut plan = planned_passives(selection, graph)?;
    let layout = game_layout.unwrap_or(graph);
    if game_layout.is_some() {
        // A converted plan can include retired passives or a reused numeric
        // slot. Draw only the same native passive or its class replacement.
        let replacements: BTreeSet<_> = layout
            .overrides
            .values()
            .map(|r| (r.slot, r.passive_id.as_str()))
            .collect();
        plan.entries.retain(|&(slot, id, _)| {
            layout.nodes.get(&slot).is_some_and(|n| {
                n.is_playable()
                    && (n.passive_id.as_deref() == Some(id) || replacements.contains(&(slot, id)))
            })
        });
    }
    let connectors = allocated_guide_connectors(layout, &plan.entries, allocations, lit_links);
    let passives = plan
        .entries
        .into_iter()
        .filter(|(slot, _, _)| {
            allocations.state(*slot) != Allocation::Allocated || connectors.contains(slot)
        })
        .map(|(_, id, set)| json!({"id":id,"weapon_set":set}))
        .collect();
    let mut guide = guide_document(Some(&selection.name), passives);
    if selection.weapon_sets.iter().any(|w| w.set == 3) {
        guide["description"] = Value::String(format!(
            "{GUIDE_DESCRIPTION}\n{}\nSee Solved Exile for passives exclusive to Weapon Set III.",
            selection.name
        ));
    }
    if let Some(ascendancy) = plan.ascendancy {
        guide["ascendancy"] = Value::String(ascendancy);
    }
    let mut skills = Vec::new();
    let mut emitted_skills = BTreeSet::new();
    for skill in &selection.skills {
        if !native_gem_id(&skill.id) || !emitted_skills.insert(&skill.id) {
            continue;
        }
        let mut entry = json!({"id":skill.id});
        let mut seen = BTreeSet::new();
        let supports: Vec<_> = skill
            .support_skills
            .iter()
            .filter(|id| native_gem_id(id) && seen.insert(*id))
            .take(12)
            .collect();
        if !supports.is_empty() {
            entry["support_skills"] = json!(supports);
        }
        skills.push(entry);
        if skills.len() == 64 {
            break;
        }
    }
    if !skills.is_empty() {
        guide["skills"] = Value::Array(skills);
    }
    Ok(guide)
}

/// The game draws a guide edge only when the file includes both endpoints.
/// Keep an anchor where a remaining branch meets spent nodes. Only two verified
/// unfinished branches justify drawing a route through the spent component.
fn allocated_guide_connectors(
    graph: &TreeGraph,
    passives: &[(u32, &str, u8)],
    allocations: &impl GuideAllocations,
    lit_links: &BTreeSet<(u32, u32)>,
) -> BTreeSet<u32> {
    let mut connectors = BTreeSet::new();
    if !passives
        .iter()
        .any(|&(slot, _, _)| allocations.state(slot) == Allocation::Allocated)
    {
        return connectors;
    }
    let weapon_sets: &[u8] = if passives.iter().any(|&(_, _, set)| set != 0) {
        &[1, 2]
    } else {
        &[0]
    };
    for &weapon in weapon_sets {
        let planned: BTreeSet<_> = passives
            .iter()
            .filter(|&&(_, _, set)| set == 0 || set == weapon)
            .map(|&(slot, _, _)| slot)
            .collect();
        let mut parents = BTreeMap::new();
        let mut traced = BTreeSet::new();
        for end in planned
            .iter()
            .copied()
            .filter(|&slot| allocations.state(slot) == Allocation::Allocated)
        {
            let mut remaining = graph.nodes[&end]
                .neighbors
                .iter()
                .copied()
                .filter(|slot| {
                    planned.contains(slot) && allocations.state(*slot) != Allocation::Allocated
                })
                .peekable();
            if remaining.peek().is_none() {
                continue;
            }
            // An unseen branch still gets its adjacent anchor. Keep it out
            // of the traversal until a frame actually shows an unspent node.
            connectors.insert(end);
            if !remaining.any(|slot| allocations.state(slot) == Allocation::Unallocated) {
                continue;
            }
            // Start at the first unfinished edge of this allocated component.
            // The breadth-first tree gives each other edge a real planned route
            // back to it, without retaining completed side branches or loops.
            if let Entry::Vacant(root) = parents.entry(end) {
                root.insert(end);
                let mut queue = VecDeque::from([end]);
                while let Some(slot) = queue.pop_front() {
                    for &next in &graph.nodes[&slot].neighbors {
                        if planned.contains(&next)
                            && allocations.state(next) == Allocation::Allocated
                        {
                            if let Entry::Vacant(parent) = parents.entry(next) {
                                parent.insert(slot);
                                queue.push_back(next);
                            }
                        }
                    }
                }
            }
            let mut slot = end;
            while traced.insert(slot) {
                let parent = parents[&slot];
                if parent == slot {
                    break;
                }
                // The game already draws a spent link. Only re-export the
                // two endpoints of a span that needs a guide line of its own.
                if !lit_links.contains(&(slot.min(parent), slot.max(parent))) {
                    connectors.extend([slot, parent]);
                }
                slot = parent;
            }
        }
    }
    connectors
}

fn native_gem_id(id: &str) -> bool {
    let Some(name) = id
        .strip_prefix("Metadata/Items/Gems/")
        .or_else(|| id.strip_prefix("Metadata/Items/Gem/"))
    else {
        return false;
    };
    let suffix = name
        .strip_prefix("SkillGem")
        .or_else(|| name.strip_prefix("Support"));
    id.len() <= 160
        && !name.starts_with("SkillGemPlayerDefault")
        && suffix.is_some_and(|s| {
            !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        })
}

fn guide_document(build_name: Option<&str>, passives: Vec<Value>) -> Value {
    let description = match build_name {
        Some(name) => format!("{GUIDE_DESCRIPTION}\n{name}"),
        None => GUIDE_DESCRIPTION.to_owned(),
    };
    json!({"name": GUIDE_NAME, "author": GUIDE_AUTHOR, "description": description, "passives": passives})
}

/// A map of an ascendancy for the comparison card or Config. Its
/// coordinates are relative to its own diagram, never the live game camera.
#[derive(Debug, Serialize)]
pub struct AscendancyGuide {
    name: String,
    nodes: Vec<AscendancyGuideNode>,
    paths: Vec<AscendancyGuidePath>,
}

#[derive(Debug, Serialize)]
struct AscendancyGuideNode {
    #[serde(skip_serializing_if = "Option::is_none")]
    observed: Option<bool>,
    x: f64,
    y: f64,
    name: String,
    selected: bool,
    start: bool,
    notable: bool,
}

#[derive(Debug, Serialize)]
struct AscendancyGuidePath {
    #[serde(skip)]
    slots: (u32, u32),
    points: Vec<[f64; 2]>,
    selected: bool,
}

fn guide_edge_points(edge: &TreeEdge, a: &TreeNode, b: &TreeNode) -> Option<Vec<[f64; 2]>> {
    let start = [a.x, a.y];
    let end = [b.x, b.y];
    let Some(center) = edge.center else {
        return Some(vec![start, end]);
    };
    let arc = CircularArc::new((a.x, a.y), (b.x, b.y), center, edge.shared_orbit)?;
    if !edge.shared_orbit && arc.near_half_turn() {
        return None;
    }
    let mut points: Vec<_> = (0..=16)
        .map(|i| {
            let (x, y) = arc.point(f64::from(i) / 16.);
            [x, y]
        })
        .collect();
    // Export coordinates may be rounded. Keep exact public endpoints so
    // that the reference paths meet their corresponding nodes.
    points[0] = start;
    points[16] = end;
    Some(points)
}

/// Build a guide-only diagram from a validated plan. Alternate branches
/// use the official inherited geometry and their own replacement labels.
/// This makes no claim about which ascendancy or bonuses the game shows.
pub fn ascendancy_guide(
    selection: &BuildSelection,
    graph: &TreeGraph,
) -> Result<Option<AscendancyGuide>> {
    planner_guides(selection, graph).1
}

/// Resolve projection eligibility and the optional reference diagram from the same plan.
pub fn planner_guides(
    selection: &BuildSelection,
    graph: &TreeGraph,
) -> (bool, Result<Option<AscendancyGuide>>) {
    let branch = match graph.game {
        Game::Poe1 => graph
            .planned_context(selection)
            .map(|context| context.ascendancy),
        Game::Poe2 => planned_passives(selection, graph).map(|plan| plan.ascendancy),
    };
    let projectable = match graph.game {
        Game::Poe1 => graph.can_project_selection(selection),
        Game::Poe2 => branch.is_ok(),
    };
    let diagram =
        branch.and_then(|name| ascendancy_diagram(&selection.nodes, graph, name.as_deref()));
    (projectable, diagram)
}

fn ascendancy_diagram(
    selection: &[u32],
    graph: &TreeGraph,
    branch: Option<&str>,
) -> Result<Option<AscendancyGuide>> {
    let Some(branch) = branch else {
        return Ok(None);
    };
    let base_branch = graph
        .ascendancy_bases
        .get(branch)
        .map_or(branch, String::as_str);
    let slots: BTreeMap<_, _> = graph
        .nodes
        .values()
        .filter(|n| {
            n.ascendancy.as_deref() == Some(base_branch)
                && (n.is_playable() || (n.is_ascendancy_start && n.passive_id.is_some()))
        })
        .map(|n| (n.id, n))
        .collect();
    if slots.is_empty() {
        return Ok(None);
    }
    ensure!(
        slots.len() <= 64,
        "Ascendancy reference exceeds node bounds"
    );
    let name = graph
        .ascendancy_names
        .get(branch)
        .map(String::as_str)
        .or_else(|| {
            slots
                .values()
                .find(|n| n.is_ascendancy_start)
                .map(|n| n.name.as_str())
        })
        .unwrap_or(branch);
    let selected: BTreeSet<_> = selection
        .iter()
        .filter_map(|&id| graph.spatial_slot(id))
        .filter(|n| slots.contains_key(&n.id) && n.is_playable())
        .map(|n| n.id)
        .collect();
    let replacements: BTreeMap<_, _> = graph
        .overrides
        .values()
        .filter(|r| r.ascendancy.as_deref() == Some(branch))
        .map(|r| (r.slot, r))
        .collect();
    let bounded_name = |name: &str| name.chars().take(160).collect::<String>();
    let mut nodes: Vec<_> = slots
        .values()
        .map(|node| {
            let replacement = replacements.get(&node.id).copied();
            AscendancyGuideNode {
                observed: None,
                x: node.x,
                y: node.y,
                name: bounded_name(if node.is_ascendancy_start {
                    name
                } else {
                    replacement.map_or(node.name.as_str(), |r| r.name.as_str())
                }),
                selected: selected.contains(&node.id),
                start: node.is_ascendancy_start,
                notable: replacement
                    .and_then(|r| r.is_notable)
                    .unwrap_or(node.is_notable || node.is_keystone),
            }
        })
        .collect();
    let chosen = |n: &TreeNode| n.is_ascendancy_start || selected.contains(&n.id);
    let mut paths: Vec<_> = graph
        .edges
        .iter()
        .filter_map(|edge| {
            let a = slots.get(&edge.from)?;
            let b = slots.get(&edge.to)?;
            Some(AscendancyGuidePath {
                slots: (a.id.min(b.id), a.id.max(b.id)),
                points: guide_edge_points(edge, a, b)?,
                selected: chosen(a) && chosen(b),
            })
        })
        .collect();
    ensure!(
        paths.len() <= 128,
        "Ascendancy reference exceeds path bounds"
    );

    // Preserve both orientation and aspect ratio. Include sampled curve
    // extents as well as node centers, leaving room for outlines/labels.
    let (mut left, mut right, mut top, mut bottom) = (
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
    );
    for [x, y] in nodes
        .iter()
        .map(|n| [n.x, n.y])
        .chain(paths.iter().flat_map(|p| p.points.iter().copied()))
    {
        left = left.min(x);
        right = right.max(x);
        top = top.min(y);
        bottom = bottom.max(y);
    }
    let scale = 0.88 / (right - left).max(bottom - top).max(1.);
    let center = [(left + right) / 2., (top + bottom) / 2.];
    let normalize = |[x, y]: [f64; 2]| {
        [
            (0.5 + (x - center[0]) * scale).clamp(0., 1.),
            (0.5 + (y - center[1]) * scale).clamp(0., 1.),
        ]
    };
    for node in &mut nodes {
        [node.x, node.y] = normalize([node.x, node.y]);
    }
    for path in &mut paths {
        for point in &mut path.points {
            *point = normalize(*point);
        }
    }
    Ok(Some(AscendancyGuide {
        name: bounded_name(name),
        nodes,
        paths,
    }))
}

// Compare the parsed guide to the requested contents, but retain the exact
// bytes for the final concurrent-modification check before replacing a file.
fn existing_guide(path: &Path) -> Result<Option<(Vec<u8>, Value)>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            ensure!(
                metadata.file_type().is_file(),
                "Refusing to replace a non-regular native guide"
            );
            let bytes = read_limited(path, MAX_TREE_BYTES)?;
            let value: Value = serde_json::from_slice(&bytes).map_err(|_| {
                anyhow::anyhow!("Refusing to overwrite an unrecognized OverExile.build file")
            })?;
            let description = value["description"].as_str().unwrap_or_default();
            let managed = description == GUIDE_DESCRIPTION
                || (value["name"].as_str() == Some(GUIDE_NAME)
                    && description.lines().next() == Some(GUIDE_DESCRIPTION));
            ensure!(
                value["author"].as_str() == Some(GUIDE_AUTHOR) && managed,
                "Refusing to overwrite an existing guide not owned by OverExile"
            );
            Ok(Some((bytes, value)))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// Atomically create or update only OverExile.build. A colliding filename
/// without the ownership marker is an error, not permission to overwrite it.
pub fn write_native_guide(
    directory: &Path,
    selection: &BuildSelection,
    graph: &TreeGraph,
) -> Result<PathBuf> {
    write_native_guide_excluding(directory, selection, graph, &BTreeSet::new())
}

pub fn write_native_guide_excluding(
    directory: &Path,
    selection: &BuildSelection,
    graph: &TreeGraph,
    allocations: &impl GuideAllocations,
) -> Result<PathBuf> {
    NativeGuide::from_plan(selection, graph, allocations)?.write_to(directory)
}

/// A validated guide can be compared and then written without rebuilding it.
#[derive(Clone, PartialEq)]
pub struct NativeGuide {
    document: Value,
    plan_key: [u8; 32],
}

impl NativeGuide {
    fn new(selection: &BuildSelection, document: Value) -> Result<Self> {
        use sha2::{Digest, Sha256};
        // Search and highlighting can change without changing the route.
        let route = (
            &selection.id,
            selection.tree_version,
            &selection.nodes,
            &selection.weapon_sets,
        );
        let plan_key = Sha256::digest(serde_json::to_vec(&route)?).into();
        Ok(Self { document, plan_key })
    }

    pub fn from_plan(
        selection: &BuildSelection,
        graph: &TreeGraph,
        allocations: &impl GuideAllocations,
    ) -> Result<Self> {
        Self::new(
            selection,
            native_guide_excluding(selection, graph, allocations)?,
        )
    }

    pub fn on_game_layout(
        selection: &BuildSelection,
        planner: &TreeGraph,
        game_layout: Option<&TreeGraph>,
        allocations: &impl GuideAllocations,
        lit_links: &BTreeSet<(u32, u32)>,
    ) -> Result<Self> {
        Self::new(
            selection,
            guide_for_layout(selection, planner, game_layout, allocations, lit_links)?,
        )
    }

    fn filter_stamp(&self) -> Result<[u8; 32]> {
        use sha2::{Digest, Sha256};
        Ok(Sha256::new()
            .chain_update(self.plan_key)
            .chain_update(serde_json::to_vec(&self.document)?)
            .finalize()
            .into())
    }

    /// Keep filter provenance outside the game's .build format. A missing
    /// record is safe: the full route is shown until the next measured tree.
    pub fn record_filter(&self, file: &Path) -> Result<()> {
        let mut tmp =
            NamedTempFile::new_in(file.parent().context("Missing filter cache directory")?)?;
        tmp.write_all(&self.filter_stamp()?)?;
        tmp.persist(file)?;
        Ok(())
    }

    /// A shorter stage can also be an ordered subset. Require a record
    /// linking this exact managed file to the current unfiltered route.
    pub fn filtered_copy_at(&self, directory: &Path, file: &Path) -> Result<Option<Self>> {
        let Ok(stamp) = read_limited(file, 32) else {
            return Ok(None);
        };
        let Some((_, saved)) = existing_guide(&directory.join(GUIDE_FILENAME))? else {
            return Ok(None);
        };
        let (Some(stored), Some(full)) = (saved.as_object(), self.document.as_object()) else {
            return Ok(None);
        };
        let same_build = stored.len() == full.len()
            && full
                .iter()
                .all(|(k, v)| k == "passives" || stored.get(k) == Some(v));
        let (Some(points), Some(plan)) = (
            saved["passives"].as_array(),
            self.document["passives"].as_array(),
        ) else {
            return Ok(None);
        };
        let mut planned = plan.iter();
        let subset = same_build
            && points.len() < plan.len()
            && points.iter().all(|p| planned.any(|expected| expected == p));
        let candidate = Self {
            document: saved,
            plan_key: self.plan_key,
        };
        Ok((subset && candidate.filter_stamp()? == stamp.as_slice()).then_some(candidate))
    }

    pub fn write_to(&self, directory: &Path) -> Result<PathBuf> {
        self.write_if_changed(directory)?;
        Ok(directory.join(GUIDE_FILENAME))
    }

    /// Return true only when the game will see a new file.
    pub fn write_if_changed(&self, directory: &Path) -> Result<bool> {
        persist_guide(directory, Some(&self.document))
    }
}

/// Clear stale recommendations in place so PoE2 can keep this guide selected.
pub fn clear_native_passives(directory: &Path) -> Result<()> {
    persist_guide(directory, None).map(|_| ())
}

fn persist_guide(directory: &Path, guide: Option<&Value>) -> Result<bool> {
    let path = directory.join(GUIDE_FILENAME);
    let previous = existing_guide(&path)?;
    let empty;
    let wanted = match guide {
        Some(guide) => guide,
        None if previous.is_none() => return Ok(false),
        None => {
            empty = guide_document(None, Vec::new());
            &empty
        }
    };
    if previous.as_ref().is_some_and(|(_, saved)| saved == wanted) {
        return Ok(false);
    }

    if previous.is_none() {
        fs::create_dir_all(directory).context("Cannot create the BuildPlanner directory")?;
    }
    let mut bytes = serde_json::to_vec_pretty(wanted)?;
    bytes.push(b'\n');
    let mut temp = NamedTempFile::new_in(directory)?;
    temp.write_all(&bytes)?;
    temp.flush()?;
    temp.as_file().sync_all()?;
    if let Some(previous) = previous {
        ensure!(
            existing_guide(&path)?.as_ref() == Some(&previous),
            "OverExile.build changed during the update"
        );
        temp.persist(&path).map_err(|error| error.error)?;
    } else {
        // In particular, don't overwrite a user's file created between the
        // existence check and our first write.
        temp.persist_noclobber(&path).map_err(|error| error.error)?;
    }
    Ok(true)
}

/// Invalidate a stale generated guide without touching any other build.
/// A differently owned file at this path is never removed.
pub fn clear_native_guide(directory: &Path) -> Result<()> {
    let path = directory.join(GUIDE_FILENAME);
    if let Some(previous) = existing_guide(&path)? {
        ensure!(
            existing_guide(&path)?.as_ref() == Some(&previous),
            "OverExile.build changed before removal"
        );
        fs::remove_file(&path).context("Cannot remove the stale OverExile guide")?;
    }
    Ok(())
}

fn usable_planner(path: &Path) -> bool {
    path.is_dir() || (!path.exists() && path.parent().is_some_and(Path::is_dir))
}

#[cfg(target_os = "linux")]
fn steam_libraries() -> BTreeSet<PathBuf> {
    let mut bases = Vec::new();
    if let Some(data) = dirs::data_dir() {
        bases.push(data.join("Steam"));
    }
    if let Some(home) = dirs::home_dir() {
        bases.extend([
            home.join(".local/share/Steam"),
            home.join(".steam/steam"),
            home.join(".steam/root"),
            home.join(".steam/debian-installation"),
            home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"),
        ]);
    }
    let mut libraries = BTreeSet::new();
    for base in bases {
        if let Ok(canonical) = base.canonicalize() {
            libraries.insert(canonical);
        }
        let Ok(vdf) = read_limited(&base.join("steamapps/libraryfolders.vdf"), MAX_CONFIG_BYTES)
        else {
            continue;
        };
        let Ok(vdf) = String::from_utf8(vdf) else {
            continue;
        };
        for line in vdf.lines() {
            let Some(path) = line.trim().strip_prefix("\"path\"").map(str::trim) else {
                continue;
            };
            if let Some(path) = path.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
                let path = PathBuf::from(path.replace("\\\\", "\\"));
                if path.is_absolute() && path.is_dir() {
                    libraries.insert(path.canonicalize().unwrap_or(path));
                }
            }
        }
    }
    libraries
}

/// Candidate game settings directories, including redirected Documents and Steam/Proton installs.
pub fn game_settings_directories(game: Game) -> Vec<PathBuf> {
    let name = match game {
        Game::Poe1 => "Path of Exile",
        Game::Poe2 => "Path of Exile 2",
    };
    let in_documents = |dir: PathBuf| dir.join("My Games").join(name);
    let mut paths = Vec::new();
    if let Some(documents) = dirs::document_dir() {
        paths.push(in_documents(documents));
    }
    if let Some(home) = dirs::home_dir() {
        paths.push(in_documents(home.join("Documents")));
        #[cfg(target_os = "macos")]
        {
            let support = home.join("Library/Application Support").join(name);
            paths.push(support.clone());
            paths.push(support.join("Preferences"));
        }
    }
    #[cfg(target_os = "linux")]
    {
        let ids: &[&str] = match game {
            Game::Poe1 => &["238960"],
            Game::Poe2 => &["2694490", "2315204395"],
        };
        let mut prefixes = Vec::new();
        if let Some(prefix) = std::env::var_os("WINEPREFIX") {
            prefixes.push(PathBuf::from(prefix));
        }
        for library in steam_libraries() {
            for id in ids {
                prefixes.push(library.join("steamapps/compatdata").join(id).join("pfx"));
            }
        }
        paths.extend(
            prefixes
                .into_iter()
                .map(|p| in_documents(p.join("drive_c/users/steamuser/Documents"))),
        );
    }
    paths
}

/// Resolve the documented local native guide directory. Discovery is read
/// only; the folder is created only if write_native_guide is explicitly used.
pub fn find_build_planner(explicit: Option<&Path>) -> Result<PathBuf> {
    if let Some(directory) = explicit {
        ensure!(
            !directory.exists() || directory.is_dir(),
            "Configured BuildPlanner path is not a directory"
        );
        return Ok(directory.to_path_buf());
    }
    let candidates: Vec<_> = game_settings_directories(Game::Poe2)
        .into_iter()
        .map(|d| d.join("BuildPlanner"))
        .collect();
    // Prefer an existing watched directory, otherwise a real game settings
    // directory that has not yet created BuildPlanner.
    if let Some(path) = candidates.iter().find(|path| path.is_dir()) {
        return Ok(path.clone());
    }
    candidates
        .into_iter()
        .find(|path| usable_planner(path))
        .context("Path of Exile 2 BuildPlanner directory not found; specify its path")
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::{params, Connection};
    use serde_json::json;
    use std::fs;
    use tempfile::tempdir;

    const LIBRARY: &str = "solved_exile_poe2_builds_v1";
    const ACTIVE: &str = "solved_exile_poe2_active_build";
    const RECOVERY: &str = "solved_exile_poe2_tab_recovery_v1";
    const BUILD_ID: &str = "b_12345678-1234-1234-1234-123456789abc";
    const OTHER_ID: &str = "b_87654321-1234-1234-1234-123456789abc";

    fn fixture_database(profile: &Path) -> (PathBuf, Connection) {
        let path = profile.join("storage/default/https+++app.solvedexile.com/ls/data.sqlite");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE data (
                key TEXT PRIMARY KEY,
                utf16_length INTEGER NOT NULL,
                conversion_type INTEGER NOT NULL,
                compression_type INTEGER NOT NULL,
                value BLOB NOT NULL
            )",
        )
        .unwrap();
        (path, conn)
    }

    fn insert(conn: &Connection, key: &str, value: &str, compressed: bool) {
        let bytes = if compressed {
            snap::raw::Encoder::new()
                .compress_vec(value.as_bytes())
                .unwrap()
        } else {
            value.as_bytes().to_vec()
        };
        conn.execute(
            "INSERT OR REPLACE INTO data VALUES (?1, ?2, 1, ?3, ?4)",
            params![
                key,
                value.encode_utf16().count() as i64,
                i32::from(compressed),
                bytes
            ],
        )
        .unwrap();
    }

    fn library() -> String {
        json!([{"id": BUILD_ID, "name": "Fixture", "code": "SEB1:fixture"}]).to_string()
    }

    #[test]
    fn nested_credential_fields_in_allowlisted_json_are_not_imported() {
        let input = json!([{"id":"b_fixture","name":"Build","code":"SEB1:fixture",
            "authToken":"redacted","summary":{"level":74,"access_token":"redacted"},
            "notes":"Keep this note"}])
        .to_string();
        let out: Value = serde_json::from_str(&sanitize_build_storage(input).unwrap()).unwrap();
        assert_eq!(out[0]["summary"]["level"], 74);
        assert_eq!(out[0]["notes"], "Keep this note");
        assert!(out[0].get("authToken").is_none());
        assert!(out[0]["summary"].get("access_token").is_none());
    }

    #[test]
    fn firefox_classic_import_keeps_the_two_libraries_separate() {
        let profile = tempdir().unwrap();
        let (_, conn) = fixture_database(profile.path());
        let classic = library();
        let key = format!("solved_exile_history_v1:local:{BUILD_ID}");
        for (key, value) in [
            ("solved_exile_builds_v1", classic.as_str()),
            (key.as_str(), "{}"),
            (LIBRARY, "[]"),
            ("solved_exile_model_v1", "private"),
        ] {
            insert(&conn, key, value, false);
        }
        drop(conn);
        let imported = import_firefox_for(Game::Poe1, Some(profile.path())).unwrap();
        assert_eq!(imported.len(), 2);
        assert_eq!(imported["solved_exile_builds_v1"], classic);
        assert_eq!(imported[&key], "{}");
    }

    #[test]
    fn copies_only_poe2_saved_build_keys_and_their_local_histories() {
        let profile = tempdir().unwrap();
        let (_, conn) = fixture_database(profile.path());
        let builds = library();
        let history = format!("solved_exile_poe2_history_v1:local:{BUILD_ID}");
        let unrelated_history = format!("solved_exile_poe2_history_v1:local:{OTHER_ID}");
        let active = json!({"id":BUILD_ID,"scope":"local"}).to_string();
        for (key, value) in [
            (LIBRARY, builds.as_str()),
            (ACTIVE, active.as_str()),
            ("solved_exile_poe2_build_folders_v1", "{}"),
            ("solved_exile_poe2_active_tab", "tree"),
            (history.as_str(), "{\"versions\":[]}"),
            ("se:ws:layouts", "{}"),
        ] {
            insert(&conn, key, value, false);
        }
        for key in [
            unrelated_history.as_str(),
            "solved_exile_poe2_history_v1:local:token",
            "solved_exile_poe2_history_v1:cloud:b_123",
            "solved_exile_poe1_builds_v1",
            "solved_exile_builds_v1",
            "solved_exile_poe2_model_v1",
            "solved_exile_poe2_display_v1",
            "solved_exile_poe2_auth",
            "access_token",
            "cookies",
        ] {
            // This deliberately uses an invalid compression type on private
            // keys; decoding them, rather than excluding them, must fail.
            conn.execute("INSERT INTO data VALUES (?1, 5, 1, 99, X'000000')", [key])
                .unwrap();
        }
        drop(conn);
        let imported = import_firefox(Some(profile.path())).unwrap();
        assert_eq!(imported.len(), 6);
        assert_eq!(imported[LIBRARY], builds);
        assert_eq!(imported[ACTIVE], active);
        assert_eq!(imported[&history], "{\"versions\":[]}");
        assert!(!imported.contains_key(&unrelated_history));
        assert!(!imported.contains_key("solved_exile_poe2_model_v1"));
    }

    #[test]
    fn copies_sqlite_snapshot_including_committed_wal_without_changing_source() {
        let profile = tempdir().unwrap();
        let (path, conn) = fixture_database(profile.path());
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;")
            .unwrap();
        let builds = library();
        let history = format!("solved_exile_poe2_history_v1:local:{BUILD_ID}");
        insert(&conn, LIBRARY, &builds, false);
        let value = json!({"notes":"日本語 🔥", "versions":[1,2]}).to_string();
        insert(&conn, &history, &value, true);
        // The latest committed rows are only in the WAL, as the writer is
        // still open with automatic checkpoints disabled.
        let wal = path.with_file_name("data.sqlite-wal");
        let shm = path.with_file_name("data.sqlite-shm");
        conn.execute_batch("BEGIN IMMEDIATE").unwrap();
        insert(&conn, LIBRARY, "[]", false);
        let read_db_and_wal = || [fs::read(&path).unwrap(), fs::read(&wal).unwrap()];
        let before = read_db_and_wal();
        let shm_stamp = file_stamp(&shm).unwrap().unwrap();
        // Windows enforces SQLite's exclusive WAL-index byte-range lock,
        // so reading the entire SHM file during this transaction fails.
        #[cfg(not(windows))]
        let before_shm = fs::read(&shm).unwrap();
        let (snapshot_dir, snapshot) = snapshot_database(&path).unwrap();
        assert!(!snapshot.with_file_name("data.sqlite-shm").exists());
        drop(snapshot_dir);
        let imported = import_firefox(Some(profile.path())).unwrap();
        assert_eq!(imported[&history], value);
        assert_eq!(imported[LIBRARY], builds);
        assert_eq!(before, read_db_and_wal());
        assert_eq!(shm_stamp, file_stamp(&shm).unwrap().unwrap());
        #[cfg(not(windows))]
        assert_eq!(before_shm, fs::read(&shm).unwrap());
        conn.execute_batch("ROLLBACK").unwrap();

        // With the writer still open but its exclusive lock released,
        // check all three files byte-for-byte on every platform as well.
        let before = read_db_and_wal();
        let before_shm = fs::read(&shm).unwrap();
        assert_eq!(imported, import_firefox(Some(profile.path())).unwrap());
        assert_eq!(before, read_db_and_wal());
        assert_eq!(before_shm, fs::read(&shm).unwrap());
    }

    #[test]
    fn recovery_preserves_known_code_backed_tabs_without_engine_tokens() {
        let profile = tempdir().unwrap();
        let (_, conn) = fixture_database(profile.path());
        insert(&conn, LIBRARY, &library(), false);
        let recovery = json!([
            {
                "id": "t_safe",
                "at": 123,
                "model": false,
                "code": "SEB1:fixture",
                "name": "Fixture",
                "keys": {"solved_exile_active_tab": "tree", "access_token":"private"},
                "token":"private"
            },
            {
                "id": "t_opaque",
                "model": true,
                "code": "{\"token\":\"private\"}"
            }
        ]);
        insert(&conn, RECOVERY, &recovery.to_string(), true);
        drop(conn);
        let imported = import_firefox(Some(profile.path())).unwrap();
        let safe: serde_json::Value = serde_json::from_str(&imported[RECOVERY]).unwrap();
        assert_eq!(safe.as_array().unwrap().len(), 1);
        assert_eq!(safe[0]["code"], "SEB1:fixture");
        assert_eq!(safe[0]["keys"]["solved_exile_active_tab"], "tree");
        assert!(safe[0].get("token").is_none());
        assert!(safe[0]["keys"].get("access_token").is_none());
    }

    #[test]
    fn rejects_malformed_or_oversized_allowed_values() {
        let profile = tempdir().unwrap();
        let (_, conn) = fixture_database(profile.path());
        // 2^28 declared uncompressed bytes in a Snappy header; an importer
        // must reject it before attempting allocation.
        conn.execute(
            "INSERT INTO data VALUES (?1, 10, 1, 1, X'8080808001')",
            [LIBRARY],
        )
        .unwrap();
        drop(conn);
        assert!(import_firefox(Some(profile.path())).is_err());
    }

    #[test]
    fn does_not_fall_back_to_another_origin_or_database() {
        let profile = tempdir().unwrap();
        let unrelated = profile
            .path()
            .join("storage/default/https+++other.example/ls");
        fs::create_dir_all(&unrelated).unwrap();
        let conn = Connection::open(unrelated.join("data.sqlite")).unwrap();
        conn.execute_batch("CREATE TABLE data(key, value);")
            .unwrap();
        drop(conn);
        assert!(import_firefox(Some(profile.path())).is_err());
    }

    #[test]
    fn finds_snap_or_custom_profiles_through_profiles_ini() {
        let home = tempdir().unwrap();
        let root = home.path().join("snap/firefox/common/.mozilla/firefox");
        fs::create_dir_all(&root).unwrap();
        let profile = home.path().join("external-profile");
        let (_, conn) = fixture_database(&profile);
        drop(conn);
        fs::write(
            root.join("profiles.ini"),
            format!(
                "[Profile0]\nName=default\nIsRelative=0\nPath={}\nDefault=1\n",
                profile.display()
            ),
        )
        .unwrap();
        assert_eq!(
            discover_firefox_profile(&[root]).unwrap(),
            profile.canonicalize().unwrap()
        );
    }

    // Fixture reflects the official 0.5.5 export's numeric object keys,
    // nullable placeholder ids, explicit geometry, string links, and
    // nonnumeric root.
    #[test]
    fn classic_tree_uses_its_own_revision_and_actual_group_orbits() {
        let export = json!({
            "tree":"Default", "classes":[], "constants":{"skillsPerOrbit":[1,16],"orbitRadii":[0,100]},
            "groups":{"1":{"x":200,"y":300}},
            "nodes":{
                "1":{"skill":1,"name":"Start","classStartIndex":0,"group":1,"orbit":0,"orbitIndex":0,"out":["2"]},
                "2":{"skill":2,"name":"Life","group":1,"orbit":1,"orbitIndex":2,"out":["3"]},
                "3":{"skill":3,"name":"Mastery","isMastery":true,"group":1,"orbit":1,"orbitIndex":4},
                "4":{"skill":4,"name":"Cluster-only passive"}
            }
        });
        let graph = TreeGraph::from_poe1_json(&export.to_string()).unwrap();
        assert_eq!(graph.tree_version, 330);
        let life = &graph.nodes[&2];
        assert!((life.x - 270.710678).abs() < 0.001);
        assert!((life.y - 229.289322).abs() < 0.001);
        assert!(graph.nodes[&1].is_class_start && graph.nodes[&3].is_playable());
        assert_eq!(graph.nodes[&3].neighbors, [2]);
        assert!(!graph.nodes.contains_key(&4));
        let selection =
            serde_json::from_value(json!({"game":"poe1","tree_version":330,"nodes":[1,2,3],
            "id":"classic","name":"Classic"}))
            .unwrap();
        assert!(graph.planned_context(&selection).is_ok());
        assert!(native_guide(&selection, &graph).is_err());
    }

    fn graph_json() -> String {
        json!({
            "tree":"Default",
            "nodes":{
                "root":{"out":["20"],"in":[]},
                "10":{"id":"strength89","skill":10,"name":"Strength","x":10.25,"y":-9.0,"in":["20"],"out":["30"]},
                "11":{"id":"melee17","skill":11,"name":"Melee Damage","x":20,"y":-9.0,"in":["30"],"out":[]},
                "20":{"id":"marauder594","skill":20,"name":"MARAUDER","classStartIndex":[0,6],"x":1,"y":1,"out":["10"],"in":[]},
                "30":{"id":"AscendancyWarrior1Notable4","skill":30,"name":"Hulking Form","ascendancyId":"Warrior1","isNotable":true,"x":40,"y":50,"in":["10"],"out":["11"]},
                "40":{"id":"AscendancyWarrior1Start","skill":40,"name":"Titan","ascendancyId":"Warrior1","isAscendancyStart":true,"x":39,"y":49,"in":[],"out":["30"]},
                "50":{"id":null,"skill":50,"name":"","ascendancyId":"Marauder1","x":0,"y":0,"in":[],"out":[]},
                "60":{"id":"mastery_fire122","skill":60,"name":"Fire Mastery","isMastery":true,"x":50,"y":10,"in":[],"out":[]},
                "70":{"id":"jewel_slot1","skill":70,"name":"Jewel Socket","isJewelSocket":true,"x":55,"y":11,"in":[],"out":[]}
            }
        }).to_string()
    }

    fn selection() -> BuildSelection {
        serde_json::from_value(json!({
            "id":BUILD_ID,"name":"Fixture Build","tree_version":5,
            "nodes":[20,10,40,30,11],
            "weapon_sets":[{"id":10,"set":1},{"id":11,"set":2}],
            "ascendancy":"Titan"
        }))
        .unwrap()
    }

    #[test]
    fn pinned_parser_rejects_unversioned_or_substituted_graph_bytes() {
        // Merely having a valid Default graph does not prove its patch.
        assert!(TreeGraph::from_json(&graph_json()).is_ok());
        assert!(TreeGraph::from_pinned_json(&graph_json()).is_err());
    }

    #[test]
    fn reads_committed_state_from_an_exclusively_locked_rollback_snapshot() {
        let profile = tempdir().unwrap();
        let (path, conn) = fixture_database(profile.path());
        let saved = library();
        insert(&conn, LIBRARY, &saved, false);
        // Force dirty SQLite pages to spill to the DB *before* commit,
        // while the rollback journal and exclusive lock are active.
        conn.execute_batch("PRAGMA journal_mode=DELETE; PRAGMA cache_size=1; PRAGMA cache_spill=ON; BEGIN EXCLUSIVE;").unwrap();
        insert(&conn, LIBRARY, "[]", false);
        insert(&conn, "se:ws:layouts", &"x".repeat(256 * 1024), false);
        let journal = path.with_file_name("data.sqlite-journal");
        let before_db = fs::read(&path).unwrap();
        let before_journal = fs::read(&journal).unwrap();
        let imported = import_firefox(Some(profile.path())).unwrap();
        assert_eq!(imported[LIBRARY], saved);
        assert!(!imported.contains_key("se:ws:layouts"));
        assert_eq!(fs::read(&path).unwrap(), before_db);
        assert_eq!(fs::read(&journal).unwrap(), before_journal);
        conn.execute_batch("ROLLBACK").unwrap();
    }

    #[test]
    fn graph_keeps_exact_arc_centers_and_straight_links() {
        let mut export: serde_json::Value = serde_json::from_str(&graph_json()).unwrap();
        export["edges"] = json!([
            {"from":"root","to":20},
            {"from":10,"to":30,"orbitX":12.5,"orbitY":-37.0},
            {"from":30,"to":11}
        ]);
        let graph = TreeGraph::from_json(&export.to_string()).unwrap();
        assert!(graph
            .edges
            .iter()
            .any(|edge| edge.from == 10 && edge.to == 30 && edge.center == Some((12.5, -37.0))));
        assert!(graph
            .edges
            .iter()
            .any(|edge| edge.from == 30 && edge.to == 11 && edge.center.is_none()));
        assert!(graph
            .edges
            .iter()
            .any(|edge| (edge.from == 10 && edge.to == 20) || (edge.from == 20 && edge.to == 10)));
        assert_eq!(graph.edges.len(), 4);
    }

    #[test]
    fn node_connections_and_graph_edges_preserve_the_same_arc_and_straight_override() {
        let mut data = json!({"tree":"Default","groups":{"7":{"x":0,"y":0}},"nodes":{
            "1":{"id":"a","name":"A","x":100,"y":0,"group":7,"orbit":2,"out":["2","3"]},
            "2":{"id":"b","name":"B","x":0,"y":100,"group":7,"orbit":2},
            "3":{"id":"c","name":"C","x":-100,"y":0,"group":7,"orbit":2}
        }});
        let connections =
            json!([{"to":"2","orbit":4,"orbitX":-120,"orbitY":35},{"to":"3","orbit":0}]);
        data["nodes"]["1"]["connections"] = connections.clone();
        let modern = TreeGraph::from_poe2_json(&data.to_string(), POE2_1_0_TREE_VERSION).unwrap();
        data["nodes"]["1"]
            .as_object_mut()
            .unwrap()
            .remove("connections");
        data["edges"] = connections;
        for edge in data["edges"].as_array_mut().unwrap() {
            edge["from"] = json!(1);
        }
        let legacy = TreeGraph::from_json(&data.to_string()).unwrap();
        for graph in [legacy, modern] {
            assert_eq!(graph.edges.len(), 2);
            assert_eq!(graph.edges[0].center, Some((-120., 35.)));
            assert_eq!(graph.edges[1].center, None);
            assert!(graph.edges.iter().all(|e| !e.shared_orbit));
        }
    }

    #[test]
    fn graph_resolves_implicit_group_orbits_without_overriding_explicit_links() {
        let graph = TreeGraph::from_json(
            r#"{
          "tree":"Default",
          "groups":{"7":{"x":0,"y":0},"8":{"x":200,"y":0}},
          "nodes":{
            "1":{"id":"a","name":"A","x":100,"y":0,"group":7,"orbit":2,"out":[4]},
            "2":{"id":"b","name":"B","x":0,"y":100,"group":7,"orbit":2},
            "3":{"id":"c","name":"C","x":-100,"y":0,"group":7,"orbit":2},
            "4":{"id":"d","name":"D","x":0,"y":-100,"group":7,"orbit":2},
            "5":{"id":"e","name":"E","x":200,"y":100,"group":8,"orbit":2},
            "6":{"id":"f","name":"F","x":0,"y":150,"group":7,"orbit":3},
            "7":{"id":"g","name":"G","x":0,"y":160,"group":7,"orbit":2}
          },
          "edges":[
            {"from":1,"to":2},
            {"from":2,"to":3,"orbit":0},
            {"from":3,"to":4,"orbit":0,"orbitX":-100,"orbitY":-100},
            {"from":1,"to":5},
            {"from":1,"to":6},
            {"from":1,"to":7}
          ]
        }"#,
        )
        .unwrap();
        let center = |a, b| {
            graph
                .edges
                .iter()
                .find(|e| e.from.min(e.to) == a && e.from.max(e.to) == b)
                .unwrap()
                .center
        };
        assert_eq!(
            center(1, 2),
            Some((0., 0.)),
            "implicit shared orbit is an arc"
        );
        assert_eq!(
            center(1, 4),
            Some((0., 0.)),
            "adjacency-only links retain the shared orbit"
        );
        assert_eq!(
            center(2, 3),
            None,
            "explicit orbit zero is a straight override"
        );
        assert_eq!(
            center(3, 4),
            Some((-100., -100.)),
            "explicit center takes precedence, even at orbit zero"
        );
        assert_eq!(
            center(1, 5),
            None,
            "different groups are not an implicit arc"
        );
        assert_eq!(center(1, 6), None, "different orbits remain straight");
        assert_eq!(
            center(1, 7),
            None,
            "inconsistent radii cannot establish a curve"
        );
    }

    #[cfg(unix)]
    #[test]
    fn snapshot_directory_is_private_and_cleaned_up() {
        use std::os::unix::fs::PermissionsExt;
        let profile = tempdir().unwrap();
        let (path, conn) = fixture_database(profile.path());
        drop(conn);
        let (directory, snapshot) = snapshot_database(&path).unwrap();
        assert_eq!(
            directory.path().metadata().unwrap().permissions().mode() & 0o077,
            0
        );
        assert_eq!(snapshot.metadata().unwrap().permissions().mode() & 0o077, 0);
        let temp_path = directory.path().to_owned();
        drop(directory);
        assert!(!temp_path.exists());
        assert!(path.exists());
    }

    #[test]
    fn clear_only_removes_the_overexile_owned_guide() {
        let dir = tempdir().unwrap();
        let graph = TreeGraph::from_json(&graph_json()).unwrap();
        let owned = dir.path().join("OverExile.build");
        let other = dir.path().join("My Build.build");
        fs::write(&other, b"unrelated").unwrap();
        fs::write(&owned, b"do not touch").unwrap();
        assert!(clear_native_guide(dir.path()).is_err());
        assert_eq!(fs::read(&owned).unwrap(), b"do not touch");
        fs::remove_file(&owned).unwrap();
        write_native_guide(dir.path(), &selection(), &graph).unwrap();
        clear_native_guide(dir.path()).unwrap();
        assert!(!owned.exists());
        assert_eq!(fs::read(&other).unwrap(), b"unrelated");
        clear_native_guide(dir.path()).unwrap(); // absent guide is a no-op
    }

    #[test]
    fn maps_export_numeric_ids_and_ordinary_geometry() {
        let graph = TreeGraph::from_json(&graph_json()).unwrap();
        assert_eq!(graph.nodes.len(), 8);
        let node = &graph.nodes[&10];
        assert_eq!(node.passive_id.as_deref(), Some("strength89"));
        assert_eq!((node.x, node.y), (10.25, -9.0));
        assert_eq!(node.neighbors, vec![20, 30]);
        assert_eq!(graph.nodes[&30].ascendancy.as_deref(), Some("Warrior1"));
        assert!(node.is_ordinary());
        assert!(!graph.nodes[&20].is_playable());
        assert!(!graph.nodes[&40].is_playable());
        assert!(!graph.nodes[&50].is_playable());
        assert!(!graph.nodes[&60].is_playable());
        assert!(graph.nodes[&70].is_playable());
        assert!(!graph.nodes[&70].is_ordinary());
    }

    #[test]
    fn search_matches_public_stats_and_names_without_private_site_model() {
        let mut data: Value = serde_json::from_str(&graph_json()).unwrap();
        data["nodes"]["10"]["stats"] = json!(["15% increased Mana"]);
        let graph = TreeGraph::from_json(&data.to_string()).unwrap();
        assert_eq!(graph.search_nodes("increased mana"), vec![10]);
        assert_eq!(graph.search_nodes("melee damage"), vec![11]);
        assert!(graph.search_nodes("x").is_empty());
    }

    #[test]
    fn game_tree_search_follows_planner_expressions_and_exact_node_ids() {
        let mut data: Value = serde_json::from_str(&graph_json()).unwrap();
        data["nodes"]["10"]["stats"] = json!(["+15% increased Mana", "Gain Fire Damage"]);
        let graph = TreeGraph::from_json(&data.to_string()).unwrap();
        for (query, expected) in [
            ("strength|melee", vec![10, 11]),
            ("strength | melee !mana", vec![11]),
            ("\"Melee Damage\"", vec![11]),
            ("\"increased damage\"", vec![]),
            (r"^\d+.*mana$", vec![10]),
            ("damage !fire", vec![11]),
            ("gain/mana", vec![10]),
            ("(?=melee)melee", vec![11]),
            ("#11", vec![11]),
            ("11", vec![11]),
            ("#110", vec![]),
            ("+15%", vec![10]),
            ("[fire", vec![]),
            (".*", vec![]),
            ("(ma+)+", vec![]),
            ("melee|", vec![11]),
        ] {
            assert_eq!(graph.search_nodes(query), expected, "{query}");
        }
    }

    #[test]
    fn guide_uses_public_class_display_name_when_tree_start_name_differs() {
        let mut raw: Value = serde_json::from_str(&graph_json()).unwrap();
        raw["nodes"]["40"]["name"] = json!("Internal legacy name");
        raw["classes"] =
            json!([{"name":"Warrior","ascendancies":[{"id":"Warrior1","name":"Titan"}]}]);
        let graph = TreeGraph::from_json(&raw.to_string()).unwrap();
        let guide = native_guide(&selection(), &graph).unwrap();
        assert_eq!(guide["ascendancy"], "Warrior1");
    }

    #[test]
    fn guide_uses_documented_passive_ids_and_weapon_sets_not_graph_ids() {
        let graph = TreeGraph::from_json(&graph_json()).unwrap();
        let guide = native_guide(&selection(), &graph).unwrap();
        assert_eq!(guide["name"], "OverExile");
        assert!(guide["description"]
            .as_str()
            .unwrap()
            .contains("Fixture Build"));
        assert_eq!(guide["ascendancy"], "Warrior1");
        assert_eq!(
            guide["passives"],
            json!([
                {"id":"strength89", "weapon_set":1},
                {"id":"AscendancyWarrior1Notable4", "weapon_set":0},
                {"id":"melee17", "weapon_set":2}
            ])
        );
    }

    #[test]
    fn guide_skips_only_item_granted_jewel_sockets() {
        let mut data: Value = serde_json::from_str(&graph_json()).unwrap();
        data["nodes"]["80"] = json!({"id":"voices_jewel_slot1","skill":80,"name":"Sinister Jewel Socket",
            "x":0,"y":0,"isBlighted":true,"isJewelSocket":true});
        let graph = TreeGraph::from_json(&data.to_string()).unwrap();
        let mut build = selection();
        build.nodes.push(70);
        let expected = native_guide(&build, &graph).unwrap();
        build.nodes.push(80);
        assert_eq!(native_guide(&build, &graph).unwrap(), expected);
        build.weapon_sets.push(WeaponSet { id: 80, set: 1 });
        assert!(native_guide(&build, &graph).is_err());
        build.weapon_sets.pop();
        data["nodes"]["80"]["isJewelSocket"] = json!(false);
        let graph = TreeGraph::from_json(&data.to_string()).unwrap();
        assert!(native_guide(&build, &graph).is_err());
    }

    #[test]
    fn guide_keeps_manifold_master_choices_in_their_supported_weapon_sets() {
        let graph = TreeGraph::from_poe2_json(&json!({"tree":"Default","nodes":{
            "1":{"id":"AscendancyDuelist1ThreeWeaponSetsNode_","skill":1,"name":"Manifold Master",
                "ascendancyId":"Duelist1","isNotable":true,"x":1,"y":1,"out":["2","3","4"],"in":["5"]},
            "2":{"id":"ruin","skill":2,"name":"Ruin","ascendancyId":"Duelist1","isNotable":true,"x":2,"y":2},
            "3":{"id":"determination","skill":3,"name":"Determination","ascendancyId":"Duelist1","isNotable":true,"x":3,"y":3},
            "4":{"id":"pinpoint","skill":4,"name":"Pinpoint","ascendancyId":"Duelist1","isNotable":true,"x":4,"y":4},
            "5":{"id":"points","skill":5,"name":"Passive Points","ascendancyId":"Duelist1","x":5,"y":5},
            "6":{"id":"strike","skill":6,"name":"Strike","x":6,"y":6}
        }}).to_string(), POE2_1_0_TREE_VERSION).unwrap();
        let mut build: BuildSelection = serde_json::from_value(json!({
            "id":"master","name":"Master at Arms","tree_version":100,"nodes":[1,2,3,4,5,6],
            "weapon_sets":[{"id":2,"set":1},{"id":3,"set":2},{"id":4,"set":3},{"id":6,"set":3}]
        }))
        .unwrap();
        let guide = native_guide(&build, &graph).unwrap();
        assert!(guide["description"]
            .as_str()
            .unwrap()
            .contains("Weapon Set III"));
        assert_eq!(
            guide["passives"],
            json!([
                {"id":"AscendancyDuelist1ThreeWeaponSetsNode_","weapon_set":0},
                {"id":"ruin","weapon_set":1},{"id":"determination","weapon_set":2},
                {"id":"points","weapon_set":0}
            ])
        );
        build.weapon_sets.push(WeaponSet { id: 5, set: 2 });
        assert!(native_guide(&build, &graph).is_err());
        build.weapon_sets.pop();
        build.nodes.remove(0);
        assert!(native_guide(&build, &graph).is_err());
    }

    #[test]
    fn converted_guides_use_the_game_connections_and_drop_only_retired_or_reused_slots() {
        let make = |ids: &[&str], edges: &[(u32, u32)]| {
            TreeGraph::from_json(&json!({"tree":"Default",
            "nodes": ids.iter().enumerate().map(|(i,id)|((i+1).to_string(),json!({"id":id,"skill":i+1,"name":id,"x":i+1,"y":0}))).collect::<serde_json::Map<_,_>>(),
            "edges":edges.iter().map(|(a,b)|json!({"from":a,"to":b})).collect::<Vec<_>>()}).to_string()).unwrap()
        };
        let planner = make(
            &["p1", "p2", "p3", "p4", "p5", "retired"],
            &[(1, 2), (2, 3), (3, 4), (4, 5)],
        );
        let live = make(
            &["p1", "p2", "p3", "p4", "replacement"],
            &[(1, 2), (2, 4), (3, 4)],
        );
        let plan: BuildSelection = serde_json::from_value(
            json!({"id":"old","name":"Old tree","tree_version":5,"nodes":[1,2,3,4,5,6]}),
        )
        .unwrap();
        let spent = BTreeSet::from([2, 3]);
        let ids = |v: &Value| {
            v["passives"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| p["id"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            ids(&native_guide_excluding(&plan, &planner, &spent).unwrap()),
            ["p1", "p2", "p3", "p4", "p5", "retired"]
        );
        // Node 3 still directly anchors node 4 in this graph. Disconnect it
        // in the game layout and verify only the actual connector survives.
        let cut = make(&["p1", "p2", "p3", "p4", "replacement"], &[(1, 2), (2, 4)]);
        assert_eq!(
            ids(&guide_for_layout(&plan, &planner, Some(&live), &spent, &BTreeSet::new()).unwrap()),
            ["p1", "p2", "p3", "p4"]
        );
        assert_eq!(
            ids(&guide_for_layout(&plan, &planner, Some(&cut), &spent, &BTreeSet::new()).unwrap()),
            ["p1", "p2", "p4"]
        );
        assert_eq!(plan.nodes, [1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn native_guide_keeps_allocated_connectors_on_the_remaining_weapon_paths() {
        // 1--2--3--4--5 joins two unfinished nodes. 6--7 is a finished
        // branch off 3. 8 touches an unfinished node, 9 and 10 only touch
        // an incompatible weapon set or a node outside the plan.
        let mut nodes = Map::new();
        for id in 1..=13 {
            nodes.insert(id.to_string(), json!({
                "id":format!("passive{id}"),"skill":id,"name":format!("Passive {id}"),"x":id,"y":0
            }));
        }
        let links = [
            (1, 2),
            (2, 3),
            (3, 4),
            (4, 5),
            (3, 6),
            (6, 7),
            (5, 8),
            (5, 9),
            (9, 10),
            (10, 11),
            (11, 1),
            (3, 12),
        ];
        let edges: Vec<_> = links
            .iter()
            .map(|(from, to)| json!({"from":from,"to":to}))
            .collect();
        let graph = TreeGraph::from_json(
            &json!({"tree":"Default","nodes":nodes,"edges":edges}).to_string(),
        )
        .unwrap();
        let plan: BuildSelection = serde_json::from_value(json!({
            "id":"fixture","name":"Connections","tree_version":5,
            "nodes":[5,4,3,2,1,6,7,8,9,10,12,13],
            "weapon_sets":[{"id":1,"set":1},{"id":4,"set":1},{"id":5,"set":1},
                {"id":9,"set":2},{"id":10,"set":2},{"id":12,"set":2}]
        }))
        .unwrap();
        let mut allocated = BTreeSet::from([2, 3, 4, 6, 7, 8, 9, 10, 11]);
        let passives = |allocated: &BTreeSet<u32>| {
            native_guide_excluding(&plan, &graph, allocated).unwrap()["passives"].clone()
        };
        assert_eq!(
            passives(&allocated),
            json!([
                {"id":"passive5","weapon_set":1},{"id":"passive4","weapon_set":1},
                {"id":"passive3","weapon_set":0},{"id":"passive2","weapon_set":0},
                {"id":"passive1","weapon_set":1},{"id":"passive8","weapon_set":0},
                {"id":"passive12","weapon_set":2},{"id":"passive13","weapon_set":0}
            ])
        );
        allocated.extend(plan.nodes.iter().copied());
        assert_eq!(passives(&allocated), json!([]));
        allocated.remove(&5);
        assert_eq!(
            passives(&allocated),
            json!([
                {"id":"passive5","weapon_set":1},{"id":"passive4","weapon_set":1},
                {"id":"passive8","weapon_set":0}
            ])
        );
        assert_eq!(
            passives(&BTreeSet::new()),
            native_guide(&plan, &graph).unwrap()["passives"]
        );
    }

    // The public export lists skill replacements separately from the node
    // geometry. Empty overridePairs arrays and obsolete pairs whose original
    // slot is absent both occur in the pinned data.
    fn override_graph_json() -> String {
        let mut raw: Value = serde_json::from_str(&graph_json()).unwrap();
        raw["nodes"]["31"] = json!({"id":"titan31","skill":31,"name":"Small Titan passive","ascendancyId":"Warrior1","x":42,"y":52,"in":[30],"out":[32]});
        raw["nodes"]["32"] = json!({"id":"titan32","skill":32,"name":"Unchanged Titan passive","ascendancyId":"Warrior1","x":44,"y":54,"in":[31]});
        raw["nodes"]["43"] = json!({"id":"other_ascendancy43","skill":43,"name":"Other branch passive","ascendancyId":"Warrior2","x":-44,"y":-54});
        raw["classes"] = json!([
            {"name":"Warrior","overridePairs":{"10":110,"999":199},"ascendancies":[
                {"id":"Warrior1","name":"Titan","overridePairs":[]},
                {"id":"Warrior1b","name":"Alternate Titan","overridePairs":{"30":130,"31":131}},
                {"id":"Warrior2","name":"Warbringer","overridePairs":[]}
            ]},
            {"name":"Other","overridePairs":[],"ascendancies":[]}
        ]);
        raw["skillOverrides"] = json!({
            "110":{"id":"class_replacement110","skill":110,"name":"Unusual class damage","stats":["Special variant effect"]},
            "130":{"id":"alternate_titan130","skill":130,"name":"Alternate notable","ascendancyId":"Warrior1b","isNotable":true},
            "131":{"id":"alternate_titan131","skill":131,"name":"Alternate small passive"},
            "190":{"id":"generic_attribute190","skill":190,"name":"Generic attribute choice"},
            "199":{"id":"obsolete199","skill":199,"name":"Obsolete replacement"}
        });
        raw.to_string()
    }

    #[test]
    fn native_guide_uses_1_0_tree_positions_for_class_starts_only() {
        let graph =
            TreeGraph::from_poe2_json(&override_graph_json(), POE2_1_0_TREE_VERSION).unwrap();
        let mut plan = selection();
        plan.tree_version = POE2_1_0_TREE_VERSION;
        plan.ascendancy = Some("Alternate Titan".into());
        // The planner may supply the ordinary node or its class skill.
        for id in [10, 110] {
            plan.nodes[1] = id;
            plan.weapon_sets[0].id = id;
            let guide = native_guide(&plan, &graph).unwrap();
            assert_eq!(guide["ascendancy"], "Warrior1b");
            assert_eq!(
                guide["passives"],
                json!([
                    {"id":"strength89","weapon_set":1},
                    {"id":"alternate_titan130","weapon_set":0},
                    {"id":"melee17","weapon_set":2}
                ])
            );
        }
    }

    #[test]
    fn guide_preserves_class_replacement_ids_and_does_not_duplicate_spatial_slots() {
        let graph = TreeGraph::from_json(&override_graph_json()).unwrap();
        let mut plan = selection();
        plan.nodes = vec![20, 110, 40, 30, 11];
        plan.weapon_sets[0].id = 110;
        let guide = native_guide(&plan, &graph).expect("known class override is a valid passive");
        assert_eq!(
            guide["passives"][0],
            json!({"id":"class_replacement110","weapon_set":1})
        );
        assert_eq!(guide["passives"][2], json!({"id":"melee17","weapon_set":2}));
        assert_eq!((graph.nodes[&10].x, graph.nodes[&10].y), (10.25, -9.0));
        assert!(
            !graph.nodes.contains_key(&110),
            "replacement is not a second spatial node"
        );
        plan.nodes.push(10);
        assert!(
            native_guide(&plan, &graph).is_err(),
            "two identities cannot allocate one slot twice"
        );
        plan.nodes.pop();
        plan.nodes.push(190);
        assert!(
            native_guide(&plan, &graph).is_err(),
            "generic unpaired overrides have no verified slot"
        );
        plan.nodes.pop();
        plan.nodes.push(199);
        assert!(
            native_guide(&plan, &graph).is_err(),
            "obsolete pair has no verified slot"
        );
    }

    #[test]
    fn search_uses_effective_replacement_names_and_stats_when_context_known() {
        let graph = TreeGraph::from_json(&override_graph_json()).unwrap();
        // A public name search with no authoritative class should use the
        // base graph, not every class's alternate names at the same slots.
        assert!(graph.search_nodes("special variant effect").is_empty());
        assert!(graph.search_nodes("unusual class damage").is_empty());
        assert!(graph.search_nodes("generic attribute choice").is_empty());
        assert!(graph.search_nodes("obsolete replacement").is_empty());
        let context = graph.planned_context(&selection()).unwrap();
        assert_eq!(
            graph.search_nodes_for_plan("special variant effect", Some(&context)),
            vec![110]
        );
        assert_eq!(
            graph.search_nodes_for_plan("unusual class damage", Some(&context)),
            vec![110]
        );
        assert!(graph
            .search_nodes_for_plan("Strength", Some(&context))
            .is_empty());
    }

    #[test]
    fn alternate_ascendancy_guide_reuses_its_public_base_branch_only() {
        let graph = TreeGraph::from_json(&override_graph_json()).unwrap();
        let mut plan = selection();
        plan.nodes = vec![20, 10, 40, 130, 131, 32, 11];
        plan.ascendancy = Some("Alternate Titan".into());
        let guide = native_guide(&plan, &graph)
            .expect("alternate branch reuses base start and unchanged passives");
        assert_eq!(guide["ascendancy"], "Warrior1b");
        assert_eq!(
            guide["passives"],
            json!([
                {"id":"class_replacement110","weapon_set":1},
                {"id":"alternate_titan130","weapon_set":0},
                {"id":"alternate_titan131","weapon_set":0},
                {"id":"titan32","weapon_set":0},
                {"id":"melee17","weapon_set":2}
            ])
        );
        plan.ascendancy = None;
        assert_eq!(
            native_guide(&plan, &graph).unwrap()["ascendancy"],
            "Warrior1b"
        );
        plan.ascendancy = Some("Titan".into());
        assert!(
            native_guide(&plan, &graph).is_err(),
            "other branches cannot use alternate skills"
        );
        plan.ascendancy = Some("Alternate Titan".into());
        plan.nodes.push(43);
        assert!(
            native_guide(&plan, &graph).is_err(),
            "an unrelated branch remains invalid"
        );
        plan.nodes.pop();
        plan.weapon_sets.push(WeaponSet { id: 131, set: 1 });
        assert!(
            native_guide(&plan, &graph).is_err(),
            "alternate ascendancy passives are not weapon-set passives"
        );
    }

    #[test]
    fn native_guide_resolves_base_slots_for_the_authoritative_planned_branch() {
        let graph = TreeGraph::from_json(&override_graph_json()).unwrap();
        let mut plan = selection();
        plan.nodes = vec![20, 10, 40, 30, 31, 32, 11];
        plan.ascendancy = Some("Alternate Titan".into());
        let alternate = native_guide(&plan, &graph).unwrap();
        assert_eq!(
            alternate["passives"],
            json!([
                {"id":"class_replacement110","weapon_set":1},
                {"id":"alternate_titan130","weapon_set":0},
                {"id":"alternate_titan131","weapon_set":0},
                {"id":"titan32","weapon_set":0},
                {"id":"melee17","weapon_set":2}
            ])
        );
        let filtered = native_guide_excluding(&plan, &graph, &BTreeSet::from([10, 30])).unwrap();
        assert_eq!(filtered["ascendancy"], alternate["ascendancy"]);
        assert_eq!(
            filtered["passives"],
            json!([
                {"id":"alternate_titan130","weapon_set":0},
                {"id":"alternate_titan131","weapon_set":0}, {"id":"titan32","weapon_set":0},
                {"id":"melee17","weapon_set":2}
            ])
        );
        let reference = ascendancy_guide(&plan, &graph).unwrap().unwrap();
        assert!(reference
            .nodes
            .iter()
            .any(|n| n.selected && n.name == "Alternate notable"));
        plan.ascendancy = None;
        // Without a declaration or alternate skill, the base branch's
        // own selected nodes identify Titan, not its alternate form.
        let base = native_guide(&plan, &graph).unwrap();
        assert_eq!(base["ascendancy"], "Warrior1");
        assert_eq!(base["passives"][0]["id"], "class_replacement110");
        assert_eq!(base["passives"][1]["id"], "AscendancyWarrior1Notable4");
    }

    #[test]
    fn native_guide_uses_explicit_class_evidence_but_never_guesses_shared_start_class() {
        let mut raw: Value = serde_json::from_str(&override_graph_json()).unwrap();
        raw["classes"][0]["overridePairs"]["11"] = json!(111);
        raw["skillOverrides"]["111"] =
            json!({"id":"other_class_replacement111","skill":111,"name":"Other class variant"});
        let graph = TreeGraph::from_json(&raw.to_string()).unwrap();
        let mut plan = selection();
        plan.ascendancy = None;
        plan.nodes = vec![20, 10, 11];
        let ambiguous = native_guide(&plan, &graph).unwrap();
        assert_eq!(ambiguous["passives"][0]["id"], "strength89");
        assert_eq!(ambiguous["passives"][1]["id"], "melee17");
        plan.nodes = vec![20, 110, 11];
        plan.weapon_sets[0].id = 110;
        let known = native_guide(&plan, &graph).unwrap();
        assert_eq!(known["passives"][0]["id"], "class_replacement110");
        assert_eq!(known["passives"][1]["id"], "other_class_replacement111");
    }

    #[test]
    fn guide_rejects_class_evidence_conflicting_with_a_selected_start_anchor() {
        let mut raw: Value = serde_json::from_str(&override_graph_json()).unwrap();
        raw["nodes"]["21"] = json!({"id":"other_start","skill":21,"name":"Other class start","classStartIndex":[1,2],"x":0,"y":0});
        let graph = TreeGraph::from_json(&raw.to_string()).unwrap();
        let mut plan = selection();
        plan.nodes = vec![21, 110];
        plan.weapon_sets.clear();
        plan.ascendancy = None;
        assert!(
            native_guide(&plan, &graph).is_err(),
            "replacement's class falls outside selected start candidates"
        );
        plan.nodes = vec![21, 10];
        plan.ascendancy = Some("Titan".into());
        assert!(
            native_guide(&plan, &graph).is_err(),
            "ascendancy's class falls outside selected start candidates"
        );
        plan.ascendancy = None;
        assert!(
            native_guide(&plan, &graph).is_ok(),
            "unknown class does not create an unsupported mismatch"
        );
        plan.nodes = vec![20, 110];
        assert!(
            native_guide(&plan, &graph).is_ok(),
            "a shared anchor may include the replacement's class"
        );
    }

    #[test]
    #[ignore = "requires OVEREXILE_POE2_100_GRAPH pointing at the official 1.0 export"]
    fn acolyte_native_guide_keeps_the_path_from_monk_to_the_first_attribute() {
        let data = fs::read_to_string(std::env::var("OVEREXILE_POE2_100_GRAPH").unwrap()).unwrap();
        let graph = TreeGraph::from_pinned_json(&data).unwrap();
        let plan: BuildSelection = serde_json::from_value(json!({
            "id":"acolyte","name":"1-14","tree_version":100,"ascendancy":"Acolyte of Chayula",
            "nodes":[74,44683,10364,42857,7576,33866,49220,14725,34233,32545,61196]
        }))
        .unwrap();
        let guide = native_guide(&plan, &graph).unwrap();
        assert_eq!(guide["ascendancy"], "Monk3");
        let guidance = passive_route::PassivePlan::new(&plan, &graph).unwrap();
        let route = guidance.route(34233, []).unwrap();
        assert_eq!(route.steps, [10364, 42857, 7576, 33866, 49220]);
        assert_eq!(route.remaining, 7);
        let after_water = guidance
            .route(34233, [(49220, Allocation::Allocated)])
            .unwrap();
        assert_eq!(after_water.steps, [14725, 34233]);
        let path = &plan.nodes[1..];
        let passives = guide["passives"].as_array().unwrap();
        assert_eq!(passives.len(), path.len() - 1);
        for (step, passive) in path.windows(2).zip(passives) {
            assert!(graph.nodes[&step[0]].neighbors.contains(&step[1]));
            assert_eq!(
                passive["id"],
                graph.nodes[&step[1]].passive_id.as_deref().unwrap()
            );
        }
    }

    #[test]
    #[ignore = "requires OVEREXILE_POE2_100_GRAPH pointing at the official 1.0 export"]
    fn converted_draft_projects_against_the_1_0_export() {
        let data = fs::read_to_string(std::env::var("OVEREXILE_POE2_100_GRAPH").unwrap()).unwrap();
        let graph = TreeGraph::from_pinned_json(&data).unwrap();
        let mut draft: BuildSelection = serde_json::from_value(json!({
            "id":"overexile-current-draft","name":"Converted draft","tree_version":100,
            "nodes":[10048, 16395]
        }))
        .unwrap();
        assert_eq!(graph.tree_version, 100);
        assert_eq!(
            native_guide(&draft, &graph).unwrap()["passives"],
            // Harmony of Elements joined the tree in 1.0.1, still revision 100.
            json!([{"id":"duelist52","weapon_set":0},{"id":"elemental38","weapon_set":0}])
        );
        draft.tree_version = 5;
        assert!(!graph.can_project_selection(&draft));
    }

    #[test]
    #[ignore = "requires OVEREXILE_VISION_GRAPH pointing at the pinned public 0.5.5 export"]
    fn pinned_graph_explicit_replacements_preserve_real_skill_ids() {
        let graph = TreeGraph::from_pinned_json(
            &fs::read_to_string(std::env::var("OVEREXILE_VISION_GRAPH").unwrap()).unwrap(),
        )
        .unwrap();
        let plan: BuildSelection = serde_json::from_value(json!({
            "id":"public-fixture","name":"Public fixture","tree_version":5,
            "nodes":[54447,17306,44871,23710,390,28740,58932],"ascendancy":"Abyssal Lich"
        }))
        .unwrap();
        let guide = native_guide(&plan, &graph).expect("real Witch and Abyssal Lich overrides");
        assert_eq!(guide["ascendancy"], "Witch3b");
        assert_eq!(
            guide["passives"],
            json!([
                {"id":"spell_and_minion_damage1","weapon_set":0},
                {"id":"energy_shield15","weapon_set":0},
                {"id":"AscendancyAltWitch1Notable1","weapon_set":0},
                {"id":"AscendancyAltWitch3Small1","weapon_set":0},
                {"id":"AscendancyWitch3Notable8","weapon_set":0}
            ])
        );
        assert!(!graph.nodes.contains_key(&17306));
        assert!(!graph.nodes.contains_key(&390));
        // These are actual public class replacements at ordinary slots;
        // alternate ascendancy and generic attribute choices must never
        // masquerade as main-tree geometry.
        assert_eq!(graph.main_tree_slot(17306), Some(4739));
        assert_eq!(graph.main_tree_slot(39263), Some(56651));
        assert_eq!(graph.main_tree_slot(53526), Some(17584));
        assert_eq!(graph.main_tree_slot(390), None);
        assert_eq!(graph.main_tree_slot(26297), None);
        assert_eq!(graph.main_tree_slot(57601), None);
        assert_eq!(graph.main_tree_slot(40837), None);
        let reference = ascendancy_guide(&plan, &graph).unwrap().unwrap();
        assert_eq!(reference.name, "Abyssal Lich");
        assert_eq!(reference.nodes.len(), 19);
        assert_eq!(reference.paths.len(), 18);
        let mut names: Vec<_> = reference
            .nodes
            .iter()
            .filter(|n| n.selected)
            .map(|n| n.name.as_str())
            .collect();
        names.sort_unstable();
        assert_eq!(
            names,
            vec!["Curse Area", "Eldritch Empowerment", "Rupture the Flesh"]
        );
        // Real planner views may keep canonical slot numbers rather than
        // the effective skill identities. Export must match the planned
        // class/branch on those slots, including the original variant names.
        let mut base_slots = plan.clone();
        base_slots.nodes = vec![54447, 4739, 44871, 23710, 23352, 8611, 58932];
        assert_eq!(native_guide(&base_slots, &graph).unwrap(), guide);
        let mut incompatible = plan.clone();
        incompatible.nodes = vec![47175, 17306];
        incompatible.ascendancy = None;
        assert!(
            native_guide(&incompatible, &graph).is_err(),
            "the Warrior/Marauder start is not a Witch start"
        );
        incompatible.nodes = vec![54447, 4739];
        let ambiguous = native_guide(&incompatible, &graph).unwrap();
        assert_eq!(
            ambiguous["passives"][0]["id"], "spells18",
            "shared start alone does not identify Witch versus Sorceress"
        );
    }

    #[test]
    fn rejects_version_mismatch_and_unknown_or_inconsistent_selection() {
        let graph = TreeGraph::from_json(&graph_json()).unwrap();
        let mut build = selection();
        build.tree_version = 4;
        assert!(native_guide(&build, &graph).is_err());
        build.tree_version = 5;
        build.nodes.push(999_999);
        assert!(native_guide(&build, &graph).is_err());
        build.nodes.pop();
        build.weapon_sets[0].set = 3;
        assert!(native_guide(&build, &graph).is_err());
        build.weapon_sets[0].set = 1;
        build.weapon_sets.push(WeaponSet { id: 10, set: 2 });
        assert!(native_guide(&build, &graph).is_err());
        build.weapon_sets.pop();
        build.weapon_sets.push(WeaponSet { id: 999, set: 1 });
        assert!(native_guide(&build, &graph).is_err());
    }

    #[test]
    fn native_write_leaves_an_equivalent_guide_untouched_across_restarts() {
        let dir = tempdir().unwrap();
        let graph = TreeGraph::from_json(&graph_json()).unwrap();
        let path = dir.path().join(GUIDE_FILENAME);
        let document = native_guide(&selection(), &graph).unwrap();
        let compact = serde_json::to_vec(&document).unwrap();
        fs::write(&path, &compact).unwrap();
        write_native_guide(dir.path(), &selection(), &graph).unwrap();
        assert_eq!(fs::read(&path).unwrap(), compact);

        clear_native_passives(dir.path()).unwrap();
        let cleared = serde_json::to_vec(&guide_document(None, Vec::new())).unwrap();
        fs::write(&path, &cleared).unwrap();
        clear_native_passives(dir.path()).unwrap();
        assert_eq!(fs::read(&path).unwrap(), cleared);
    }

    #[test]
    fn native_write_refuses_unowned_existing_build_and_leaves_other_files() {
        let temp = tempdir().unwrap();
        let graph = TreeGraph::from_json(&graph_json()).unwrap();
        let dir = temp.path().join("BuildPlanner");
        fs::create_dir(&dir).unwrap();
        let other = dir.join("My Build.build");
        let owned = dir.join("OverExile.build");
        let unrelated = b"{\"name\":\"my build\"}";
        fs::write(&other, unrelated).unwrap();
        fs::write(&owned, unrelated).unwrap();
        assert!(write_native_guide(&dir, &selection(), &graph).is_err());
        assert_eq!(fs::read(&owned).unwrap(), unrelated);
        // Existing installations used the selected build as the game's display name.
        let legacy = json!({"name":"Old stage","author":GUIDE_AUTHOR,
            "description":GUIDE_DESCRIPTION,"passives":["old_node"]});
        fs::write(&owned, legacy.to_string()).unwrap();
        let path = write_native_guide(&dir, &selection(), &graph).unwrap();
        assert_eq!(path, owned);
        let first = fs::read(&path).unwrap();
        let mut changed = selection();
        changed.id = "another-build".into();
        changed.name = "Second build".into();
        changed.nodes = vec![11];
        changed.weapon_sets.clear();
        write_native_guide(&dir, &changed, &graph).unwrap();
        let second = fs::read(&path).unwrap();
        assert_ne!(first, second);
        let second: Value = serde_json::from_slice(&second).unwrap();
        assert_eq!(second["name"], "OverExile");
        assert!(second["description"]
            .as_str()
            .unwrap()
            .contains("Second build"));
        assert_eq!(second["passives"], json!([{"id":"melee17","weapon_set":0}]));
        assert_eq!(fs::read(other).unwrap(), unrelated);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        assert_eq!(find_build_planner(Some(&dir)).unwrap(), dir);
    }
}
