use super::*;
use build::{TreeExport, TREE_EXPORTS};

#[derive(Clone, Default)]
pub(super) struct TreeGeometry {
    pub(super) graph: Option<Arc<TreeGraph>>,
    pub(super) world: Arc<Vec<WorldNode>>,
}

impl TreeGeometry {
    fn new(graph: TreeGraph) -> Self {
        let world = graph
            .nodes
            .values()
            .filter(|n| n.ascendancy.is_none() && n.is_playable())
            .map(|n| WorldNode {
                id: n.id,
                x: n.x,
                y: n.y,
                neighbors: n.neighbors.clone(),
            })
            .collect();
        Self {
            graph: Some(Arc::new(graph)),
            world: Arc::new(world),
        }
    }
}

fn read_tree(path: &Path, game: Game) -> Result<TreeGraph> {
    anyhow::ensure!(
        fs::metadata(path)?.len() <= 12_000_000,
        "Public tree file too large"
    );
    TreeGraph::from_pinned_json_for(game, &fs::read_to_string(path)?)
}

fn read_export(path: &Path, export: &TreeExport) -> Result<TreeGraph> {
    let graph = read_tree(path, export.game)?;
    anyhow::ensure!(
        graph.tree_version == export.revision,
        "Tree revision mismatch"
    );
    Ok(graph)
}

fn cached_tree(cache: &Path, export: &TreeExport) -> Result<TreeGraph> {
    fs::create_dir_all(cache)?;
    let filename = export.filename;
    let path = cache.join(filename);
    if let Ok(graph) = read_export(&path, export) {
        return Ok(graph);
    }
    // A failed download must leave the previous entry untouched.
    let temp = tempfile::NamedTempFile::new_in(cache)?;
    eprintln!("Downloading public {filename} tree metadata …");
    let mut curl = Command::new(if cfg!(windows) { "curl.exe" } else { "curl" });
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
        curl.creation_flags(CREATE_NO_WINDOW);
    }
    let status = curl
        .args([
            "--fail",
            "--silent",
            "--show-error",
            "--location",
            "--max-time",
            "40",
            "--max-filesize",
            "12000000",
            "--output",
        ])
        .arg(temp.path())
        .arg(export.url)
        .status()
        .context("curl is required for first-run public tree download")?;
    if !status.success() {
        bail!("failed to download official tree metadata");
    }
    let graph = read_export(temp.path(), export)?;
    temp.persist(&path)?;
    Ok(graph)
}

pub(super) struct PlannerTrees {
    game: Game,
    default_revision: u32,
    cache: PathBuf,
    loaded: BTreeMap<u32, TreeGeometry>,
    pending: Option<(u32, mpsc::Receiver<Result<TreeGraph>>)>,
    retry: BTreeMap<u32, Instant>,
    fetch: bool,
    pub(super) active: TreeGeometry,
}

impl PlannerTrees {
    pub(super) fn open(options: &Options, dir: &Path, game: Game, ptr: bool) -> Self {
        let cache = dir.join("tree");
        let (path, revision) = match game {
            Game::Poe1 => (&options.poe1_tree_data, build::POE1_TREE_VERSION),
            Game::Poe2 if ptr => (&options.tree_data, build::POE2_1_0_TREE_VERSION),
            Game::Poe2 => (&options.tree_data, build::TREE_VERSION),
        };
        let export = TREE_EXPORTS
            .iter()
            .find(|e| e.game == game && e.revision == revision)
            .expect("each planner has a pinned default tree");
        // A first-run metadata download must not hold up the browser.
        let initial = match path {
            Some(path) => Some(read_tree(path, game)),
            None if options.inspect => Some(cached_tree(&cache, export)),
            // Both missing and invalid managed entries recover on the worker.
            None => read_export(&cache.join(export.filename), export)
                .ok()
                .map(Ok),
        };
        // An invalid explicit override should continue to disable native highlighting.
        let fetch = path.is_none() || initial.as_ref().is_some_and(Result::is_ok);
        let mut trees = Self {
            game,
            default_revision: revision,
            cache,
            loaded: BTreeMap::new(),
            pending: None,
            retry: BTreeMap::new(),
            fetch,
            active: TreeGeometry::default(),
        };
        match initial {
            None => trees.request(revision),
            Some(Ok(graph)) => {
                eprintln!(
                    "Loaded public tree: {} nodes, version {}.",
                    graph.nodes.len(),
                    graph.tree_version
                );
                let version = graph.tree_version;
                trees.active = TreeGeometry::new(graph);
                trees.loaded.insert(version, trees.active.clone());
            }
            Some(Err(error)) => {
                eprintln!("Tree highlighting unavailable: {error:#}");
                trees
                    .retry
                    .insert(revision, Instant::now() + Duration::from_secs(60));
            }
        }
        trees
    }

    /// Follow the current calculation, including an unsaved draft. A fetch for
    /// a build the user has since left can warm the cache but cannot activate it.
    pub(super) fn follow(
        &mut self,
        selection: Option<&BuildSelection>,
        frames: &FrameMailbox,
        frame: &mut FrameUpdate,
        planning: &mut PlanningState,
    ) -> bool {
        if let Some((version, pending)) = &self.pending {
            let version = *version;
            match pending.try_recv() {
                Ok(Ok(graph)) => {
                    self.loaded.insert(version, TreeGeometry::new(graph));
                    self.pending = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
                result => {
                    if let Ok(Err(error)) = result {
                        eprintln!("Tree revision {version} unavailable: {error:#}");
                    }
                    self.retry
                        .insert(version, Instant::now() + Duration::from_secs(60));
                    self.pending = None;
                }
            }
        }
        let build = selection.filter(|s| s.game == self.game);
        let version = match build {
            Some(build) => build.tree_version,
            None if self.active.graph.is_none() => self.default_revision,
            None => return false,
        };
        if self
            .active
            .graph
            .as_ref()
            .is_some_and(|g| g.tree_version == version)
        {
            return false;
        }
        if let Some(tree) = self.loaded.get(&version) {
            self.active = tree.clone();
            frames.set_tree(tree.clone());
            planning.change_world(tree.world.clone());
            frame.clear_tree_geometry();
            eprintln!(
                "Using planner tree revision {version} ({} planned nodes).",
                build.map_or(0, |s| s.nodes.len())
            );
            return true;
        }
        self.request(version);
        false
    }

    pub(super) fn native_guide_reference(&mut self, enabled: bool, frames: &FrameMailbox) {
        let reference = self
            .active
            .graph
            .as_ref()
            .filter(|_| enabled && self.game == Game::Poe2)
            .and_then(|g| {
                TREE_EXPORTS
                    .iter()
                    .find(|e| e.game == self.game && e.revision != g.tree_version)
            })
            .map(|export| export.revision);
        if let Some(version) = reference.filter(|v| !self.loaded.contains_key(v)) {
            self.request(version);
        }
        frames.set_guide_reference(
            reference.and_then(|v| self.loaded.get(&v)),
            enabled && self.game == Game::Poe2,
        );
    }

    fn request(&mut self, version: u32) {
        if self.fetch
            && self.pending.is_none()
            && self
                .retry
                .get(&version)
                .is_none_or(|at| Instant::now() >= *at)
        {
            if let Some(export) = TREE_EXPORTS
                .iter()
                .find(|e| e.game == self.game && e.revision == version)
            {
                let (send, receive) = mpsc::channel();
                let cache = self.cache.clone();
                thread::spawn(move || {
                    let _ = send.send(cached_tree(&cache, export));
                });
                self.pending = Some((version, receive));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn graph(version: u32, id: u32) -> TreeGraph {
        let data = json!({"tree":"Default","nodes":{id.to_string():{"id":"test","skill":id,"name":"Test","x":0,"y":0}}});
        let mut graph = TreeGraph::from_json(&data.to_string()).unwrap();
        graph.tree_version = version;
        graph
    }

    #[test]
    #[ignore = "downloads a pinned official PoE2 export with curl"]
    fn corrupt_managed_tree_is_replaced_with_a_verified_download() {
        let dir = tempfile::tempdir().unwrap();
        let export = TREE_EXPORTS
            .iter()
            .find(|e| e.game == Game::Poe2 && e.revision == 5)
            .unwrap();
        let path = dir.path().join(export.filename);
        let first = cached_tree(dir.path(), export).unwrap();
        let expected = fs::read(&path).unwrap();
        fs::write(&path, "{}").unwrap();
        let restored = cached_tree(dir.path(), export).unwrap();
        assert_eq!(restored.tree_version, first.tree_version);
        assert!(fs::read(&path).unwrap() == expected);
        assert!(cached_tree(dir.path(), export).is_ok());
    }

    #[test]
    fn first_download_can_finish_before_a_build_is_selected() {
        let (send, receive) = mpsc::channel();
        let mut trees = PlannerTrees {
            game: Game::Poe2,
            default_revision: 5,
            cache: PathBuf::new(),
            loaded: BTreeMap::new(),
            active: TreeGeometry::default(),
            fetch: false,
            pending: Some((5, receive)),
            retry: BTreeMap::new(),
        };
        let frames = new_frames(trees.active.clone());
        let mut frame = FrameUpdate::absent(false);
        let mut planning = PlanningState::new(trees.active.world.clone());
        assert!(!trees.follow(None, &frames, &mut frame, &mut planning));
        send.send(Ok(graph(5, 10))).unwrap();
        assert!(trees.follow(None, &frames, &mut frame, &mut planning));
        assert_eq!(frames.tree().1.world[0].id, 10);
        assert!(!trees.follow(None, &frames, &mut frame, &mut planning));
    }

    #[test]
    fn converted_draft_switches_capture_and_discards_late_frames() {
        let legacy = TreeGeometry::new(graph(5, 10));
        let (send, receive) = mpsc::channel();
        let mut trees = PlannerTrees {
            game: Game::Poe2,
            default_revision: 5,
            cache: PathBuf::new(),
            loaded: BTreeMap::from([(5, legacy.clone())]),
            active: legacy.clone(),
            fetch: false,
            pending: Some((100, receive)),
            retry: BTreeMap::new(),
        };
        let frames = new_frames(legacy.clone());
        let mut frame = FrameUpdate::absent(false);
        frame.tree = true;
        frame.release_generation = Some(2);
        frame.active_links.insert((10, 20));
        let mut planning = PlanningState::new(legacy.world);
        let mut build: BuildSelection = serde_json::from_value(json!({
            "id":"overexile-current-draft","name":"Converted","nodes":[20],"tree_version":5
        }))
        .unwrap();
        let old = frames.tree().0;
        assert!(publish_frame(&frames, old, frame.clone()));
        send.send(Ok(graph(100, 20))).unwrap();
        // The fetch completing on a different build cannot change the active graph.
        assert!(!trees.follow(Some(&build), &frames, &mut frame, &mut planning));
        build.tree_version = 100;
        assert!(trees.follow(Some(&build), &frames, &mut frame, &mut planning));
        assert!(trees
            .active
            .graph
            .as_ref()
            .unwrap()
            .can_project_selection(&build));
        let (new, geometry, _) = frames.tree();
        assert!(geometry.world.iter().any(|n| n.id == 20));
        assert!(frame.tree);
        assert_eq!(frame.release_generation, Some(2));
        assert!(frame.active_links.is_empty());
        assert!(take_frame(&frames).is_none());
        assert!(!publish_frame(&frames, old, frame.clone()));
        assert!(publish_frame(&frames, new, frame.clone()));
        assert!(!trees.follow(None, &frames, &mut frame, &mut planning));
        build.tree_version = 5;
        assert!(trees.follow(Some(&build), &frames, &mut frame, &mut planning));
        assert!(!publish_frame(&frames, old, frame.clone()));
        assert!(!publish_frame(&frames, new, frame.clone()));
        assert!(take_frame(&frames).is_none());
    }
}
