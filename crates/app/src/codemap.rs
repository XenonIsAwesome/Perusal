//! Interactive code map (Mermaid / Draw.io style): full repo tree with changed parts colored
//! green (added), yellow (modified/renamed), red (removed), unchanged parts grey, layered compound
//! layout, symbol-level expansion, camera math and Mermaid export. UI-free.
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::Path;

use perusal_diff::symbols::{classify_test_file, diff_symbols, extract_imports, extract_symbols, DiffSymbol, PartStatus, SymbolKind, TestKind};
use perusal_diff::text::language_for_ext;
use perusal_diff::{FileStat, Status};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NodeStatus {
    Unchanged,
    Added,
    Modified,
    Removed,
}

impl NodeStatus {
    pub fn from_file_status(s: Status) -> Self {
        match s {
            Status::Added => NodeStatus::Added,
            Status::Modified | Status::Renamed => NodeStatus::Modified,
            Status::Deleted => NodeStatus::Removed,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            NodeStatus::Unchanged => "Unchanged",
            NodeStatus::Added => "Added",
            NodeStatus::Modified => "Modified",
            NodeStatus::Removed => "Removed",
        }
    }

    pub fn is_changed(self) -> bool {
        self != NodeStatus::Unchanged
    }
}

impl From<PartStatus> for NodeStatus {
    fn from(s: PartStatus) -> Self {
        match s {
            PartStatus::Unchanged => NodeStatus::Unchanged,
            PartStatus::Added => NodeStatus::Added,
            PartStatus::Modified => NodeStatus::Modified,
            PartStatus::Removed => NodeStatus::Removed,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NodeKind {
    Module,
    File,
    Symbol(SymbolKind),
    Bucket,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EdgeKind {
    Hierarchy,
    Dependency,
    Call,
    Tests,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoverageSource {
    Report,
    Static,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CoverageInfo {
    /// 0.0..=1.0 coverage ratio (from local report if present, else static symbol/test estimate).
    pub ratio: f32,
    pub source: CoverageSource,
    pub test_count: usize,
    pub tests_changed: usize,
    pub covered_symbols: usize,
    pub total_symbols: usize,
}

impl CoverageInfo {
    pub fn pct(self) -> u32 {
        (self.ratio.clamp(0.0, 1.0) * 100.0).round() as u32
    }
}

/// Smooth coverage outline gradient in normalized HSL `(h 0..1, s, l)`:
/// 0.0 = red (0°), 0.5 = amber/yellow (45°), 1.0 = emerald green (135°).
pub fn coverage_gradient_hsl(ratio: f32, dark: bool) -> (f32, f32, f32) {
    let r = ratio.clamp(0.0, 1.0);
    let hue_deg = if r <= 0.5 {
        r * 2.0 * 45.0
    } else {
        45.0 + (r - 0.5) * 2.0 * 90.0
    };
    let s = 0.78;
    let l = if dark { 0.52 } else { 0.40 };
    (hue_deg / 360.0, s, l)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Direction {
    #[default]
    LR,
    TD,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MapScope {
    #[default]
    FullCodebase,
    ChangedAndNeighbors,
    ChangedOnly,
}

#[derive(Debug, Clone)]
pub struct ChangedFile {
    pub fi: usize,
    pub path: String,
    pub old_path: Option<String>,
    pub status: NodeStatus,
    pub additions: u32,
    pub deletions: u32,
    pub viewed: bool,
    pub filtered_out: bool,
}

#[derive(Debug, Clone, Default)]
pub struct MapData {
    pub repo_title: String,
    pub all_paths: Vec<String>,
    pub changed: HashMap<String, ChangedFile>,
    pub file_edges: Vec<(String, String)>,
    pub file_symbols: HashMap<String, Vec<DiffSymbol>>,
    pub test_files: HashMap<String, TestKind>,
    pub test_links: Vec<(String, String)>,
    pub file_coverage: HashMap<String, CoverageInfo>,
    pub symbol_coverage: HashMap<(String, String), f32>,
}

impl MapData {
    /// Updates viewed / filtered_out flags on cached changed files without re-reading git.
    pub fn sync_flags(&mut self, files: &[FileStat], visible: &HashSet<usize>) {
        for cf in self.changed.values_mut() {
            if let Some(f) = files.get(cf.fi) {
                cf.viewed = f.viewed;
            }
            cf.filtered_out = !visible.contains(&cf.fi);
        }
    }
}

#[derive(Debug, Clone)]
pub struct MapOptions {
    pub direction: Direction,
    pub scope: MapScope,
    pub show_symbols: bool,
    pub show_tests: bool,
    pub show_coverage: bool,
    /// Legend status filter: when non-empty, only files whose status is in the set are shown.
    pub status_filter: HashSet<NodeStatus>,
    pub expanded_files: HashSet<String>,
    pub expanded_dirs: HashSet<String>,
    pub collapsed_dirs: HashSet<String>,
    pub expanded_buckets: HashSet<String>,
}

impl Default for MapOptions {
    fn default() -> Self {
        MapOptions {
            direction: Direction::default(),
            scope: MapScope::default(),
            show_symbols: false,
            show_tests: true,
            show_coverage: true,
            status_filter: HashSet::new(),
            expanded_files: HashSet::new(),
            expanded_dirs: HashSet::new(),
            collapsed_dirs: HashSet::new(),
            expanded_buckets: HashSet::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct GroupBox {
    pub id: String,
    pub label: String,
    pub path: String,
    pub status: NodeStatus,
    pub parent_group: Option<usize>,
    pub file_count: usize,
    pub changed_count: usize,
    pub is_file_group: bool,
    pub fi: Option<usize>,
    pub additions: u32,
    pub deletions: u32,
    pub test_kind: Option<TestKind>,
    pub coverage: Option<CoverageInfo>,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Debug, Clone)]
pub struct MapNode {
    pub id: String,
    pub label: String,
    pub sublabel: String,
    pub kind: NodeKind,
    pub status: NodeStatus,
    pub path: String,
    pub fi: Option<usize>,
    /// `(line_no, is_old_side)` for symbol-level click-to-diff scrolling.
    pub line_target: Option<(u32, bool)>,
    pub additions: u32,
    pub deletions: u32,
    pub viewed: bool,
    pub filtered_out: bool,
    pub has_symbols: bool,
    pub symbols_expanded: bool,
    pub test_kind: Option<TestKind>,
    pub coverage: Option<CoverageInfo>,
    pub group: Option<usize>,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Debug, Clone)]
pub struct MapEdge {
    pub from: usize,
    pub to: usize,
    pub kind: EdgeKind,
    pub status: NodeStatus,
    pub p0: (f32, f32),
    pub c1: (f32, f32),
    pub c2: (f32, f32),
    pub p1: (f32, f32),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StatusCounts {
    pub unchanged: usize,
    pub added: usize,
    pub modified: usize,
    pub removed: usize,
}

#[derive(Debug, Clone, Default)]
pub struct MapLayout {
    pub groups: Vec<GroupBox>,
    pub nodes: Vec<MapNode>,
    pub edges: Vec<MapEdge>,
    pub counts: StatusCounts,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct Camera {
    pub pan_x: f32,
    pub pan_y: f32,
    pub zoom: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Camera {
            pan_x: 24.0,
            pan_y: 24.0,
            zoom: 1.0,
        }
    }
}

impl Camera {
    pub const MIN_ZOOM: f32 = 0.15;
    pub const MAX_ZOOM: f32 = 2.5;

    pub fn fit(&mut self, world_w: f32, world_h: f32, view_w: f32, view_h: f32, pad: f32) {
        let vw = (view_w - pad * 2.0).max(40.0);
        let vh = (view_h - pad * 2.0).max(40.0);
        let ww = world_w.max(1.0);
        let wh = world_h.max(1.0);
        let z = (vw / ww).min(vh / wh).clamp(Self::MIN_ZOOM, 1.25);
        self.zoom = z;
        self.pan_x = (view_w - ww * z) * 0.5;
        self.pan_y = (view_h - wh * z) * 0.5;
    }

    pub fn zoom_at(&mut self, factor: f32, cursor_x: f32, cursor_y: f32) {
        let (wx, wy) = self.screen_to_world(cursor_x, cursor_y);
        self.zoom = (self.zoom * factor).clamp(Self::MIN_ZOOM, Self::MAX_ZOOM);
        self.pan_x = cursor_x - wx * self.zoom;
        self.pan_y = cursor_y - wy * self.zoom;
    }

    pub fn center_on(&mut self, wx: f32, wy: f32, view_w: f32, view_h: f32) {
        self.pan_x = view_w * 0.5 - wx * self.zoom;
        self.pan_y = view_h * 0.5 - wy * self.zoom;
    }

    pub fn world_to_screen(&self, x: f32, y: f32) -> (f32, f32) {
        (x * self.zoom + self.pan_x, y * self.zoom + self.pan_y)
    }

    pub fn screen_to_world(&self, x: f32, y: f32) -> (f32, f32) {
        ((x - self.pan_x) / self.zoom, (y - self.pan_y) / self.zoom)
    }
}

fn file_ext(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.rsplit_once('.').map(|x| x.1).unwrap_or("")
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn parent_dir(path: &str) -> &str {
    path.rsplit_once('/').map(|x| x.0).unwrap_or("")
}

fn normalize_rel(base_dir: &str, rel: &str) -> String {
    let mut parts: Vec<&str> = if base_dir.is_empty() {
        Vec::new()
    } else {
        base_dir.split('/').filter(|s| !s.is_empty()).collect()
    };
    for seg in rel.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

fn is_source_file(path: &str) -> bool {
    !perusal_diff::is_noisy_path(path)
        && matches!(
            file_ext(path).to_lowercase().as_str(),
            "rs" | "py" | "js" | "mjs" | "cjs" | "jsx" | "ts" | "mts" | "cts" | "tsx" | "go" | "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "java"
        )
}

fn parse_cargo_package_name(src: &str) -> Option<String> {
    let mut in_pkg = false;
    for raw in src.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if let Some(rest) = line.strip_prefix('[') {
            let sec = rest.split(']').next().unwrap_or("").trim();
            in_pkg = sec == "package";
            continue;
        }
        if in_pkg {
            if let Some((k, v)) = line.split_once('=') {
                if k.trim() == "name" {
                    let name = v.trim().trim_matches('"').trim_matches('\'');
                    if !name.is_empty() {
                        return Some(name.to_string());
                    }
                }
            }
        }
    }
    None
}

/// Resolves raw import/dependency strings to repo-relative target file paths.
pub fn resolve_imports(
    all_paths: &[String],
    raw_imports: &HashMap<String, Vec<String>>,
    crate_entries: &HashMap<String, String>,
) -> Vec<(String, String)> {
    let path_set: HashSet<&str> = all_paths.iter().map(String::as_str).collect();
    let mut crate_norm: HashMap<String, String> = HashMap::new();
    for (k, v) in crate_entries {
        crate_norm.insert(k.replace('-', "_"), v.clone());
        crate_norm.insert(k.clone(), v.clone());
    }

    let mut edges: BTreeSet<(String, String)> = BTreeSet::new();

    for (from, imports) in raw_imports {
        let dir = parent_dir(from);
        let lang = language_for_ext(file_ext(from));
        let is_cargo = file_name(from) == "Cargo.toml";
        let is_pkg_json = file_name(from) == "package.json";

        for imp in imports {
            let target: Option<String> = if is_cargo || is_pkg_json {
                crate_norm.get(imp).or_else(|| crate_norm.get(&imp.replace('-', "_"))).cloned()
            } else if lang == "rust" {
                if let Some(mod_name) = imp.strip_prefix("mod::") {
                    let c1 = normalize_rel(dir, &format!("{mod_name}.rs"));
                    let c2 = normalize_rel(dir, &format!("{mod_name}/mod.rs"));
                    if path_set.contains(c1.as_str()) {
                        Some(c1)
                    } else if path_set.contains(c2.as_str()) {
                        Some(c2)
                    } else {
                        None
                    }
                } else if let Some(rest) = imp.strip_prefix("crate::") {
                    let seg = rest.split("::").next().unwrap_or("");
                    // Find owning crate's src dir
                    let src_root = from
                        .find("/src/")
                        .map(|i| &from[..i + 4])
                        .unwrap_or(if from.starts_with("src/") { "src" } else { dir });
                    let c1 = format!("{src_root}/{seg}.rs");
                    let c2 = format!("{src_root}/{seg}/mod.rs");
                    if path_set.contains(c1.as_str()) {
                        Some(c1)
                    } else if path_set.contains(c2.as_str()) {
                        Some(c2)
                    } else {
                        None
                    }
                } else if let Some(rest) = imp.strip_prefix("super::") {
                    let seg = rest.split("::").next().unwrap_or("");
                    let pdir = parent_dir(dir);
                    let c1 = normalize_rel(pdir, &format!("{seg}.rs"));
                    let c2 = normalize_rel(pdir, &format!("{seg}/mod.rs"));
                    if path_set.contains(c1.as_str()) {
                        Some(c1)
                    } else if path_set.contains(c2.as_str()) {
                        Some(c2)
                    } else {
                        None
                    }
                } else {
                    let root = imp.split("::").next().unwrap_or("");
                    crate_norm.get(root).cloned()
                }
            } else if matches!(lang, "javascript" | "typescript" | "tsx") {
                if imp.starts_with('.') {
                    let base = normalize_rel(dir, imp);
                    let cands = [
                        base.clone(),
                        format!("{base}.ts"),
                        format!("{base}.tsx"),
                        format!("{base}.js"),
                        format!("{base}.jsx"),
                        format!("{base}/index.ts"),
                        format!("{base}/index.tsx"),
                        format!("{base}/index.js"),
                    ];
                    cands.into_iter().find(|c| path_set.contains(c.as_str()))
                } else {
                    None
                }
            } else if lang == "python" {
                let dots = imp.chars().take_while(|&c| c == '.').count();
                let mut base_d = dir;
                for _ in 1..dots {
                    base_d = parent_dir(base_d);
                }
                let mod_path = imp[dots..].replace('.', "/");
                let c1 = if dots > 0 {
                    normalize_rel(base_d, &format!("{mod_path}.py"))
                } else {
                    format!("{mod_path}.py")
                };
                let c2 = if dots > 0 {
                    normalize_rel(base_d, &format!("{mod_path}/__init__.py"))
                } else {
                    format!("{mod_path}/__init__.py")
                };
                if path_set.contains(c1.as_str()) {
                    Some(c1)
                } else if path_set.contains(c2.as_str()) {
                    Some(c2)
                } else {
                    None
                }
            } else if matches!(lang, "c" | "cpp") {
                let c1 = normalize_rel(dir, imp);
                if path_set.contains(c1.as_str()) {
                    Some(c1)
                } else {
                    all_paths.iter().find(|p| p.ends_with(&format!("/{imp}")) || p.as_str() == imp.as_str()).cloned()
                }
            } else {
                None
            };

            if let Some(t) = target {
                if t != *from {
                    edges.insert((from.clone(), t));
                }
            }
        }
    }

    edges.into_iter().collect()
}

/// Loads full-repo paths, changed-file metadata, symbol diffs and resolved dependency edges from git.
/// Blocking; callers should invoke on a background thread.
pub fn load_map_data(
    repo: &Path,
    base_rev: &str,
    head_rev: &str,
    title: &str,
    files: &[FileStat],
    visible: &HashSet<usize>,
    commit_scope: Option<&HashSet<String>>,
) -> MapData {
    let mut path_set: BTreeSet<String> = BTreeSet::new();
    if let Ok(head_files) = perusal_gitops::ls_tree(repo, head_rev) {
        path_set.extend(head_files);
    }
    if let Ok(base_files) = perusal_gitops::ls_tree(repo, base_rev) {
        path_set.extend(base_files);
    }

    let mut changed: HashMap<String, ChangedFile> = HashMap::new();
    let mut old_renamed: HashSet<String> = HashSet::new();
    for (fi, f) in files.iter().enumerate() {
        if let Some(scope) = commit_scope {
            if !scope.contains(&f.path) {
                continue;
            }
        }
        path_set.insert(f.path.clone());
        if let Some(old_p) = &f.old_path {
            if old_p != &f.path {
                old_renamed.insert(old_p.clone());
            }
        }
        changed.insert(
            f.path.clone(),
            ChangedFile {
                fi,
                path: f.path.clone(),
                old_path: f.old_path.clone(),
                status: NodeStatus::from_file_status(f.status),
                additions: f.additions,
                deletions: f.deletions,
                viewed: f.viewed,
                filtered_out: !visible.contains(&fi),
            },
        );
    }
    for old_p in old_renamed {
        if !changed.contains_key(&old_p) {
            path_set.remove(&old_p);
        }
    }
    let all_paths: Vec<String> = path_set.into_iter().collect();

    let mut raw_imports: HashMap<String, Vec<String>> = HashMap::new();
    let mut file_symbols: HashMap<String, Vec<DiffSymbol>> = HashMap::new();
    let mut crate_entries: HashMap<String, String> = HashMap::new();

    // Manifest discovery (Cargo.toml / package.json) — capped at 100 manifests
    let mut manifests = 0usize;
    for p in &all_paths {
        if manifests >= 100 {
            break;
        }
        let name = file_name(p);
        if name == "Cargo.toml" {
            manifests += 1;
            if let Some(src) = perusal_gitops::show_local(repo, head_rev, p) {
                if let Some(pkg) = parse_cargo_package_name(&src) {
                    let dir = parent_dir(p);
                    let entry = ["src/lib.rs", "src/main.rs"]
                        .iter()
                        .map(|e| if dir.is_empty() { (*e).to_string() } else { format!("{dir}/{e}") })
                        .find(|e| all_paths.contains(e))
                        .unwrap_or_else(|| p.clone());
                    crate_entries.insert(pkg, entry);
                }
                let imps = extract_imports(p, "", &src);
                if !imps.is_empty() {
                    raw_imports.insert(p.clone(), imps);
                }
            }
        } else if name == "package.json" {
            manifests += 1;
            if let Some(src) = perusal_gitops::show_local(repo, head_rev, p) {
                let imps = extract_imports(p, "", &src);
                if !imps.is_empty() {
                    raw_imports.insert(p.clone(), imps);
                }
            }
        }
    }

    // Changed files: symbols + imports (cap 200 files, skip > 200 KB)
    let mut scanned_changed = 0usize;
    for cf in changed.values() {
        if scanned_changed >= 200 {
            break;
        }
        let f = &files[cf.fi];
        if f.binary || f.symlink || f.generated {
            continue;
        }
        let old_p = cf.old_path.as_deref().unwrap_or(&cf.path);
        let old_sz = perusal_gitops::blob_size_local(repo, base_rev, old_p).unwrap_or(0);
        let new_sz = perusal_gitops::blob_size_local(repo, head_rev, &cf.path).unwrap_or(0);
        if old_sz > 200_000 || new_sz > 200_000 {
            continue;
        }
        scanned_changed += 1;
        let lang = language_for_ext(file_ext(&cf.path));
        let old_src = if cf.status == NodeStatus::Added {
            String::new()
        } else {
            perusal_gitops::show_local(repo, base_rev, old_p).unwrap_or_default()
        };
        let new_src = if cf.status == NodeStatus::Removed {
            String::new()
        } else {
            perusal_gitops::show_local(repo, head_rev, &cf.path).unwrap_or_default()
        };
        if !lang.is_empty() {
            let syms = diff_symbols(lang, &old_src, &new_src);
            if !syms.is_empty() {
                file_symbols.insert(cf.path.clone(), syms);
            }
        }
        let src_for_imp = if new_src.is_empty() { &old_src } else { &new_src };
        let imps = extract_imports(&cf.path, lang, src_for_imp);
        if !imps.is_empty() {
            raw_imports.insert(cf.path.clone(), imps);
        }
    }

    // Unchanged source files: imports only when not a partial clone and repo is modest in size
    let source_files: Vec<&String> = all_paths
        .iter()
        .filter(|p| !changed.contains_key(*p) && is_source_file(p))
        .collect();
    if !perusal_gitops::is_partial_clone(repo) && source_files.len() <= 400 {
        for p in source_files {
            if perusal_gitops::blob_size_local(repo, head_rev, p).unwrap_or(0) > 150_000 {
                continue;
            }
            if let Some(src) = perusal_gitops::show_local(repo, head_rev, p) {
                let lang = language_for_ext(file_ext(p));
                let imps = extract_imports(p, lang, &src);
                if !imps.is_empty() {
                    raw_imports.insert(p.clone(), imps);
                }
            }
        }
    }

    let file_edges = resolve_imports(&all_paths, &raw_imports, &crate_entries);

    // ---- Test/QA classification, links & offline coverage
    let mut test_files: HashMap<String, TestKind> = HashMap::new();
    for p in &all_paths {
        if let Some(tk) = classify_test_file(p) {
            test_files.insert(p.clone(), tk);
        }
    }

    let mut test_link_set: BTreeSet<(String, String)> = BTreeSet::new();
    for (from, to) in &file_edges {
        if test_files.contains_key(from) && !test_files.contains_key(to) {
            test_link_set.insert((from.clone(), to.clone()));
        }
    }
    // Name-stem pairing via built-in grouping rules (e.g. foo.test.ts -> foo.ts, test_foo.py -> foo.py, foo_test.rs -> foo.rs)
    let rule_stats: Vec<FileStat> = all_paths
        .iter()
        .map(|p| FileStat::new(p, Status::Modified, 0, 0))
        .collect();
    for group in perusal_diff::group_files(&rule_stats, &perusal_diff::rules::builtin_rules()) {
        if group.len() < 2 {
            continue;
        }
        let tests_in_g: Vec<&String> = group
            .iter()
            .map(|&i| &all_paths[i])
            .filter(|p| test_files.contains_key(*p))
            .collect();
        let prods_in_g: Vec<&String> = group
            .iter()
            .map(|&i| &all_paths[i])
            .filter(|p| !test_files.contains_key(*p))
            .collect();
        for t in tests_in_g {
            for pr in &prods_in_g {
                test_link_set.insert((t.clone(), (*pr).clone()));
            }
        }
    }
    let test_links: Vec<(String, String)> = test_link_set.into_iter().collect();

    // Scan symbols for linked external test files (if not already parsed), capped at 100 files, strictly offline.
    let mut linked_tests_to_scan: BTreeSet<String> = BTreeSet::new();
    let mut prods_to_scan: BTreeSet<String> = BTreeSet::new();
    for (t, pr) in &test_links {
        if !file_symbols.contains_key(t) {
            linked_tests_to_scan.insert(t.clone());
        }
        if !file_symbols.contains_key(pr) && (changed.contains_key(t) || changed.contains_key(pr)) {
            prods_to_scan.insert(pr.clone());
        }
    }
    for t in linked_tests_to_scan.into_iter().take(100) {
        if perusal_gitops::blob_size_local(repo, head_rev, &t).unwrap_or(0) > 200_000 {
            continue;
        }
        if let Some(src) = perusal_gitops::show_local(repo, head_rev, &t) {
            let lang = language_for_ext(file_ext(&t));
            if !lang.is_empty() {
                let syms: Vec<DiffSymbol> = extract_symbols(lang, &src)
                    .into_iter()
                    .map(|s| DiffSymbol {
                        name: s.name,
                        kind: s.kind,
                        status: PartStatus::Unchanged,
                        old_lines: Some((s.start_line, s.end_line)),
                        new_lines: Some((s.start_line, s.end_line)),
                        calls: s.calls,
                        is_test: s.is_test,
                    })
                    .collect();
                if !syms.is_empty() {
                    file_symbols.insert(t, syms);
                }
            }
        }
    }
    for pr in prods_to_scan.into_iter().take(100) {
        if perusal_gitops::blob_size_local(repo, head_rev, &pr).unwrap_or(0) > 200_000 {
            continue;
        }
        if let Some(src) = perusal_gitops::show_local(repo, head_rev, &pr) {
            let lang = language_for_ext(file_ext(&pr));
            if !lang.is_empty() {
                let syms: Vec<DiffSymbol> = extract_symbols(lang, &src)
                    .into_iter()
                    .map(|s| DiffSymbol {
                        name: s.name,
                        kind: s.kind,
                        status: PartStatus::Unchanged,
                        old_lines: Some((s.start_line, s.end_line)),
                        new_lines: Some((s.start_line, s.end_line)),
                        calls: s.calls,
                        is_test: s.is_test,
                    })
                    .collect();
                if !syms.is_empty() {
                    file_symbols.insert(pr, syms);
                }
            }
        }
    }

    let report_cov = load_local_coverage(repo);
    let (file_coverage, symbol_coverage) = compute_coverage(
        &all_paths,
        &changed,
        &test_files,
        &test_links,
        &file_symbols,
        &report_cov,
    );

    MapData {
        repo_title: title.to_string(),
        all_paths,
        changed,
        file_edges,
        file_symbols,
        test_files,
        test_links,
        file_coverage,
        symbol_coverage,
    }
}

fn normalize_cov_path(raw: &str, repo: &Path) -> String {
    let p = raw.replace('\\', "/");
    let repo_s = repo.to_string_lossy().replace('\\', "/");
    let repo_prefix = repo_s.trim_end_matches('/');
    let rel = if !repo_prefix.is_empty() {
        p.strip_prefix(repo_prefix)
            .map(|r| r.trim_start_matches('/'))
            .unwrap_or(&p)
    } else {
        &p
    };
    rel.trim_start_matches("./").to_string()
}

/// Parses an LCOV report string into repo-relative path -> `0.0..=1.0` line coverage ratio.
pub fn parse_lcov(src: &str, repo: &Path) -> HashMap<String, f32> {
    let mut out = HashMap::new();
    let mut cur_path: Option<String> = None;
    let mut lf: Option<u64> = None;
    let mut lh: Option<u64> = None;
    let mut da_total: u64 = 0;
    let mut da_hit: u64 = 0;

    let flush = |out: &mut HashMap<String, f32>,
                 cur_path: &mut Option<String>,
                 lf: &mut Option<u64>,
                 lh: &mut Option<u64>,
                 da_total: &mut u64,
                 da_hit: &mut u64| {
        if let Some(p) = cur_path.take() {
            let (total, hit) = match (*lf, *lh) {
                (Some(t), Some(h)) if t > 0 => (t, h),
                _ => (*da_total, *da_hit),
            };
            if total > 0 {
                out.insert(p, (hit as f32 / total as f32).clamp(0.0, 1.0));
            }
        }
        *lf = None;
        *lh = None;
        *da_total = 0;
        *da_hit = 0;
    };

    for line in src.lines() {
        let t = line.trim();
        if let Some(sf) = t.strip_prefix("SF:") {
            flush(&mut out, &mut cur_path, &mut lf, &mut lh, &mut da_total, &mut da_hit);
            cur_path = Some(normalize_cov_path(sf.trim(), repo));
        } else if let Some(v) = t.strip_prefix("LF:") {
            lf = v.trim().parse().ok();
        } else if let Some(v) = t.strip_prefix("LH:") {
            lh = v.trim().parse().ok();
        } else if let Some(da) = t.strip_prefix("DA:") {
            let mut parts = da.split(',');
            let _line_no = parts.next();
            if let Some(cnt) = parts.next().and_then(|s| s.trim().parse::<u64>().ok()) {
                da_total += 1;
                if cnt > 0 {
                    da_hit += 1;
                }
            }
        } else if t == "end_of_record" {
            flush(&mut out, &mut cur_path, &mut lf, &mut lh, &mut da_total, &mut da_hit);
        }
    }
    flush(&mut out, &mut cur_path, &mut lf, &mut lh, &mut da_total, &mut da_hit);
    out
}

fn xml_attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let key = format!("{name}=\"");
    let start = tag.find(&key)? + key.len();
    let rest = &tag[start..];
    let end = rest.find('"')?;
    Some(&rest[..end])
}

fn parse_cobertura(src: &str, repo: &Path) -> HashMap<String, f32> {
    let mut out = HashMap::new();
    let mut rest = src;
    while let Some(pos) = rest.find("<class") {
        let after = &rest[pos + 6..];
        let next_ch = after.chars().next();
        if !matches!(next_ch, Some(' ' | '\t' | '\n' | '\r')) {
            rest = after;
            continue;
        }
        let Some(end) = after.find('>') else { break };
        let tag = &after[..end];
        if let (Some(fname), Some(rate)) = (xml_attr(tag, "filename"), xml_attr(tag, "line-rate")) {
            if let Ok(r) = rate.parse::<f32>() {
                out.insert(normalize_cov_path(fname, repo), r.clamp(0.0, 1.0));
            }
        }
        rest = &after[end + 1..];
    }
    out
}

fn parse_istanbul_summary(src: &str, repo: &Path) -> HashMap<String, f32> {
    let mut out = HashMap::new();
    // Each top-level entry is `"path/to/file": { "lines": { ..., "pct": 85.5 }, ... }`.
    let mut lines_it = src.lines();
    let mut cur_key: Option<String> = None;
    let mut in_lines = false;
    for line in &mut lines_it {
        let t = line.trim();
        if t.starts_with('"') && t.contains(": {") && !t.starts_with("\"lines\"") && !t.starts_with("\"statements\"") && !t.starts_with("\"functions\"") && !t.starts_with("\"branches\"") {
            if let Some(after_q) = t.strip_prefix('"') {
                if let Some(end_q) = after_q.find('"') {
                    let k = &after_q[..end_q];
                    cur_key = (k != "total").then(|| k.to_string());
                    in_lines = false;
                }
            }
        }
        if let Some(key) = cur_key.clone() {
            if let Some(pos) = t.find("\"lines\"") {
                in_lines = true;
                if let Some(pct_pos) = t[pos..].find("\"pct\"") {
                    let num_s: String = t[pos + pct_pos + 5..]
                        .chars()
                        .skip_while(|c| matches!(c, ' ' | '\t' | ':'))
                        .take_while(|c| c.is_ascii_digit() || *c == '.')
                        .collect();
                    if let Ok(pct) = num_s.parse::<f32>() {
                        out.insert(normalize_cov_path(&key, repo), (pct / 100.0).clamp(0.0, 1.0));
                        in_lines = false;
                    }
                }
            } else if in_lines {
                if let Some(pct_pos) = t.find("\"pct\"") {
                    let num_s: String = t[pct_pos + 5..]
                        .chars()
                        .skip_while(|c| matches!(c, ' ' | '\t' | ':'))
                        .take_while(|c| c.is_ascii_digit() || *c == '.')
                        .collect();
                    if let Ok(pct) = num_s.parse::<f32>() {
                        out.insert(normalize_cov_path(&key, repo), (pct / 100.0).clamp(0.0, 1.0));
                    }
                    in_lines = false;
                } else if t.contains('}') {
                    in_lines = false;
                }
            }
        }
    }
    out
}

/// Reads any existing local offline coverage report (`lcov.info`, `cobertura.xml`, `coverage-summary.json`).
pub fn load_local_coverage(repo: &Path) -> HashMap<String, f32> {
    for rel in [
        "lcov.info",
        "coverage/lcov.info",
        "target/llvm-cov/lcov.info",
        "target/coverage/lcov.info",
    ] {
        let p = repo.join(rel);
        if let Ok(src) = std::fs::read_to_string(&p) {
            let m = parse_lcov(&src, repo);
            if !m.is_empty() {
                return m;
            }
        }
    }
    for rel in ["coverage.xml", "cobertura.xml", "coverage/cobertura.xml"] {
        let p = repo.join(rel);
        if let Ok(src) = std::fs::read_to_string(&p) {
            let m = parse_cobertura(&src, repo);
            if !m.is_empty() {
                return m;
            }
        }
    }
    let summary = repo.join("coverage/coverage-summary.json");
    if let Ok(src) = std::fs::read_to_string(&summary) {
        let m = parse_istanbul_summary(&src, repo);
        if !m.is_empty() {
            return m;
        }
    }
    HashMap::new()
}

fn compute_coverage(
    all_paths: &[String],
    changed: &HashMap<String, ChangedFile>,
    test_files: &HashMap<String, TestKind>,
    test_links: &[(String, String)],
    file_symbols: &HashMap<String, Vec<DiffSymbol>>,
    report_cov: &HashMap<String, f32>,
) -> (HashMap<String, CoverageInfo>, HashMap<(String, String), f32>) {
    let mut prod_to_tests: HashMap<&str, Vec<&str>> = HashMap::new();
    for (t, pr) in test_links {
        prod_to_tests.entry(pr.as_str()).or_default().push(t.as_str());
    }

    let mut file_cov: HashMap<String, CoverageInfo> = HashMap::new();
    let mut sym_cov: HashMap<(String, String), f32> = HashMap::new();

    for p in all_paths {
        if !is_source_file(p) || test_files.contains_key(p) {
            continue;
        }
        let is_removed = changed.get(p).map(|c| c.status == NodeStatus::Removed).unwrap_or(false);
        if is_removed {
            continue;
        }

        let mut test_count = 0usize;
        let mut tests_changed = 0usize;
        let mut callees: HashSet<String> = HashSet::new();

        // Inline tests inside this production file
        let syms = file_symbols.get(p);
        if let Some(list) = syms {
            for s in list {
                if s.kind == SymbolKind::Test {
                    test_count += 1;
                    if s.status != PartStatus::Unchanged {
                        tests_changed += 1;
                    }
                    callees.extend(s.calls.iter().cloned());
                } else if s.is_test {
                    // Helpers inside #[cfg(test)] mod tests also exercise prod code
                    callees.extend(s.calls.iter().cloned());
                }
            }
        }

        // External linked test files
        if let Some(ext_tests) = prod_to_tests.get(p.as_str()) {
            for tf in ext_tests {
                let tf_changed = changed.contains_key(*tf);
                if let Some(tsyms) = file_symbols.get(*tf) {
                    let mut n_in_file = 0usize;
                    let mut c_in_file = 0usize;
                    for s in tsyms {
                        if s.kind == SymbolKind::Test {
                            n_in_file += 1;
                            if tf_changed || s.status != PartStatus::Unchanged {
                                c_in_file += 1;
                            }
                            callees.extend(s.calls.iter().cloned());
                        } else if s.is_test {
                            callees.extend(s.calls.iter().cloned());
                        }
                    }
                    if n_in_file == 0 {
                        test_count += 1;
                        if tf_changed {
                            tests_changed += 1;
                        }
                    } else {
                        test_count += n_in_file;
                        tests_changed += c_in_file;
                    }
                } else {
                    test_count += 1;
                    if tf_changed {
                        tests_changed += 1;
                    }
                }
            }
        }

        let prod_syms: Vec<&DiffSymbol> = syms
            .map(|list| {
                list.iter()
                    .filter(|s| !s.is_test && s.status != PartStatus::Removed)
                    .collect()
            })
            .unwrap_or_default();
        let total_symbols = prod_syms.len();
        let mut direct_set: HashSet<String> = HashSet::new();
        let mut indirect_set: HashSet<String> = HashSet::new();

        for s in &prod_syms {
            let short = s.name.rsplit("::").next().unwrap_or(&s.name);
            let hit = callees.contains(&s.name) || callees.contains(short);
            if hit {
                direct_set.insert(s.name.clone());
            }
        }
        // 1-hop indirect coverage via intra-file calls from directly covered symbols
        for s in &prod_syms {
            if direct_set.contains(&s.name) {
                for c in &s.calls {
                    for target in &prod_syms {
                        let tshort = target.name.rsplit("::").next().unwrap_or(&target.name);
                        if !direct_set.contains(&target.name) && (c == &target.name || c == tshort) {
                            indirect_set.insert(target.name.clone());
                        }
                    }
                }
            }
        }

        for s in &prod_syms {
            let score = if direct_set.contains(&s.name) {
                1.0
            } else if indirect_set.contains(&s.name) {
                0.5
            } else {
                0.0
            };
            sym_cov.insert((p.clone(), s.name.clone()), score);
        }

        let covered_symbols = direct_set.len() + indirect_set.len();
        let (ratio, source) = if let Some(&rep) = report_cov.get(p) {
            (rep.clamp(0.0, 1.0), CoverageSource::Report)
        } else if total_symbols > 0 {
            let computed =
                ((direct_set.len() as f32 + 0.5 * indirect_set.len() as f32) / total_symbols as f32)
                    .clamp(0.0, 1.0);
            let final_r = if test_count > 0 && computed == 0.0 {
                0.35
            } else {
                computed
            };
            (final_r, CoverageSource::Static)
        } else {
            let r = if test_count > 0 { 0.5 } else { 0.0 };
            (r, CoverageSource::Static)
        };

        file_cov.insert(
            p.clone(),
            CoverageInfo {
                ratio,
                source,
                test_count,
                tests_changed,
                covered_symbols,
                total_symbols,
            },
        );
    }

    (file_cov, sym_cov)
}

// ============================================================
// Directory Trie & Layout Engine
// ============================================================

const NODE_W: f32 = 176.0;
const NODE_H: f32 = 46.0;
const SYM_W: f32 = 166.0;
const SYM_H: f32 = 34.0;
const GROUP_HDR_H: f32 = 30.0;
const GROUP_PAD: f32 = 12.0;
const LAYER_GAP_LR: f32 = 84.0;
const ITEM_GAP_LR: f32 = 20.0;
const LAYER_GAP_TD: f32 = 72.0;
const ITEM_GAP_TD: f32 = 22.0;
const BUCKET_THRESHOLD: usize = 20;
const BUCKET_KEEP: usize = 12;

#[derive(Default)]
struct DirNode {
    dirs: BTreeMap<String, DirNode>,
    files: Vec<String>,
}

impl DirNode {
    fn insert(&mut self, parts: &[&str], full_path: &str) {
        if parts.len() == 1 {
            self.files.push(full_path.to_string());
            return;
        }
        self.dirs
            .entry(parts[0].to_string())
            .or_default()
            .insert(&parts[1..], full_path);
    }
}

#[derive(Clone)]
struct CompDir {
    label: String,
    path: String,
    dirs: Vec<CompDir>,
    files: Vec<String>,
    status: NodeStatus,
    file_count: usize,
    changed_count: usize,
    additions: u32,
    deletions: u32,
}

fn aggregate_status(statuses: &[NodeStatus]) -> NodeStatus {
    let changed: Vec<NodeStatus> = statuses.iter().copied().filter(|s| s.is_changed()).collect();
    if changed.is_empty() {
        return NodeStatus::Unchanged;
    }
    if changed.len() == statuses.len() {
        if changed.iter().all(|&s| s == NodeStatus::Added) {
            return NodeStatus::Added;
        }
        if changed.iter().all(|&s| s == NodeStatus::Removed) {
            return NodeStatus::Removed;
        }
    }
    NodeStatus::Modified
}

fn compress_dir(raw: &DirNode, name: &str, prefix: &str, data: &MapData) -> CompDir {
    let mut cur = raw;
    let mut label = name.to_string();
    while !name.is_empty() && cur.files.is_empty() && cur.dirs.len() == 1 {
        let (nn, child) = cur.dirs.iter().next().unwrap();
        label = format!("{label}/{nn}");
        cur = child;
    }
    let path = if name.is_empty() {
        String::new()
    } else if prefix.is_empty() {
        label.clone()
    } else {
        format!("{prefix}/{label}")
    };

    let mut dirs = Vec::new();
    let mut child_statuses = Vec::new();
    let mut file_count = 0usize;
    let mut changed_count = 0usize;
    let mut additions = 0u32;
    let mut deletions = 0u32;

    for (dname, dchild) in &cur.dirs {
        let cd = compress_dir(dchild, dname, &path, data);
        file_count += cd.file_count;
        changed_count += cd.changed_count;
        additions += cd.additions;
        deletions += cd.deletions;
        child_statuses.push(cd.status);
        dirs.push(cd);
    }

    let mut files = cur.files.clone();
    files.sort();
    for f in &files {
        file_count += 1;
        if let Some(cf) = data.changed.get(f) {
            changed_count += 1;
            additions += cf.additions;
            deletions += cf.deletions;
            child_statuses.push(cf.status);
        } else {
            child_statuses.push(NodeStatus::Unchanged);
        }
    }

    CompDir {
        label,
        path,
        dirs,
        files,
        status: aggregate_status(&child_statuses),
        file_count,
        changed_count,
        additions,
        deletions,
    }
}

/// Intermediate unit inside a container (or at root) before coordinate assignment.
#[derive(Clone, Copy)]
enum Unit {
    Node(usize),
    Group(usize),
}

impl Unit {
    fn key(&self) -> (u8, usize) {
        match self {
            Unit::Group(g) => (0, *g),
            Unit::Node(n) => (1, *n),
        }
    }
}

struct Builder<'a> {
    data: &'a MapData,
    opts: &'a MapOptions,
    neighbor_paths: HashSet<String>,
    groups: Vec<GroupBox>,
    nodes: Vec<MapNode>,
    /// Map from repo file path to the node index (or first symbol node inside a file group) representing it.
    file_rep: HashMap<String, usize>,
    /// Map from collapsed directory path to its module node index.
    dir_rep: HashMap<String, usize>,
    /// Pending call edges (from_node, to_node, status).
    call_edges: Vec<(usize, usize, NodeStatus)>,
    /// Pending inline test edges (test_node, prod_node, status).
    test_edges: Vec<(usize, usize, NodeStatus)>,
    /// Root hierarchy edges when no top-level dependency edges exist.
    hierarchy_edges: Vec<(usize, usize)>,
    /// Unit size cache (in local coordinates).
    group_dims: HashMap<usize, (f32, f32)>,
    group_children: HashMap<usize, Vec<Unit>>,
    /// Path strings owned by each unit for tie-breaking / edge aggregation.
    unit_paths: HashMap<(u8, usize), HashSet<String>>,
}

impl<'a> Builder<'a> {
    fn status_visible(&self, s: NodeStatus) -> bool {
        self.opts.status_filter.is_empty() || self.opts.status_filter.contains(&s)
    }

    fn path_status(&self, path: &str) -> NodeStatus {
        self.data.changed.get(path).map(|c| c.status).unwrap_or(NodeStatus::Unchanged)
    }

    fn unit_size(&self, u: &Unit) -> (f32, f32) {
        match u {
            Unit::Node(i) => (self.nodes[*i].w, self.nodes[*i].h),
            Unit::Group(g) => self.group_dims.get(g).copied().unwrap_or((NODE_W, NODE_H)),
        }
    }

    fn unit_changed(&self, u: &Unit) -> bool {
        match u {
            Unit::Node(i) => self.nodes[*i].status.is_changed(),
            Unit::Group(g) => self.groups[*g].status.is_changed(),
        }
    }

    fn unit_label(&self, u: &Unit) -> String {
        match u {
            Unit::Node(i) => self.nodes[*i].label.clone(),
            Unit::Group(g) => self.groups[*g].label.clone(),
        }
    }

    fn shift_unit(&mut self, u: &Unit, dx: f32, dy: f32) {
        match u {
            Unit::Node(i) => {
                self.nodes[*i].x += dx;
                self.nodes[*i].y += dy;
            }
            Unit::Group(g) => {
                self.groups[*g].x += dx;
                self.groups[*g].y += dy;
                if let Some(kids) = self.group_children.get(g).cloned() {
                    for k in kids {
                        self.shift_unit(&k, dx, dy);
                    }
                }
            }
        }
    }

    fn emit_file(&mut self, path: &str, parent_group: Option<usize>) -> Option<Unit> {
        let cf = self.data.changed.get(path);
        let status = cf.map(|c| c.status).unwrap_or(NodeStatus::Unchanged);
        let test_kind = self.data.test_files.get(path).copied();
        if !self.opts.show_tests && test_kind.is_some() {
            return None;
        }
        if (self.opts.scope == MapScope::ChangedAndNeighbors
            && !status.is_changed()
            && !self.neighbor_paths.contains(path))
            || (self.opts.scope == MapScope::ChangedOnly && !status.is_changed())
            || !self.status_visible(status)
        {
            return None;
        }

        let file_cov = self.data.file_coverage.get(path).copied();
        let visible_syms: Vec<&DiffSymbol> = self
            .data
            .file_symbols
            .get(path)
            .map(|v| {
                v.iter()
                    .filter(|s| self.opts.show_tests || !s.is_test)
                    .collect()
            })
            .unwrap_or_default();
        let has_symbols = !visible_syms.is_empty();
        let expand_syms = has_symbols
            && ((self.opts.show_symbols && status.is_changed())
                || self.opts.expanded_files.contains(path));

        if expand_syms {
            let g_idx = self.groups.len();
            self.groups.push(GroupBox {
                id: format!("fg:{path}"),
                label: file_name(path).to_string(),
                path: path.to_string(),
                status,
                parent_group,
                file_count: 1,
                changed_count: usize::from(status.is_changed()),
                is_file_group: true,
                fi: cf.map(|c| c.fi),
                additions: cf.map(|c| c.additions).unwrap_or(0),
                deletions: cf.map(|c| c.deletions).unwrap_or(0),
                test_kind,
                coverage: file_cov,
                x: 0.0,
                y: 0.0,
                w: 0.0,
                h: 0.0,
            });

            let mut kids = Vec::new();
            let mut name_to_node: HashMap<String, usize> = HashMap::new();
            let mut sym_nodes: Vec<(usize, &DiffSymbol)> = Vec::new();

            for (si, sym) in visible_syms.iter().enumerate() {
                let s_status = NodeStatus::from(sym.status);
                let line_target = match s_status {
                    NodeStatus::Removed => sym.old_lines.map(|(a, _)| (a, true)),
                    _ => sym.new_lines.map(|(a, _)| (a, false)).or_else(|| sym.old_lines.map(|(a, _)| (a, true))),
                };
                let sym_cov = if !sym.is_test && s_status != NodeStatus::Removed {
                    self.data
                        .symbol_coverage
                        .get(&(path.to_string(), sym.name.clone()))
                        .map(|&r| CoverageInfo {
                            ratio: r,
                            source: file_cov.map(|c| c.source).unwrap_or(CoverageSource::Static),
                            test_count: usize::from(r > 0.0),
                            tests_changed: 0,
                            covered_symbols: usize::from(r > 0.0),
                            total_symbols: 1,
                        })
                } else {
                    None
                };
                let sym_test_kind = if sym.kind == SymbolKind::Test {
                    Some(test_kind.unwrap_or(TestKind::Unit))
                } else {
                    None
                };
                let n_idx = self.nodes.len();
                self.nodes.push(MapNode {
                    id: format!("sym:{path}:{si}:{}", sym.name),
                    label: sym.name.clone(),
                    sublabel: sym.kind.badge().to_string(),
                    kind: NodeKind::Symbol(sym.kind),
                    status: s_status,
                    path: path.to_string(),
                    fi: cf.map(|c| c.fi),
                    line_target,
                    additions: 0,
                    deletions: 0,
                    viewed: cf.map(|c| c.viewed).unwrap_or(false),
                    filtered_out: cf.map(|c| c.filtered_out).unwrap_or(false),
                    has_symbols: false,
                    symbols_expanded: false,
                    test_kind: sym_test_kind,
                    coverage: sym_cov,
                    group: Some(g_idx),
                    x: 0.0,
                    y: 0.0,
                    w: SYM_W,
                    h: SYM_H,
                });
                let short = sym.name.rsplit("::").next().unwrap_or(&sym.name).to_string();
                name_to_node.entry(short).or_insert(n_idx);
                name_to_node.entry(sym.name.clone()).or_insert(n_idx);
                kids.push(Unit::Node(n_idx));
                sym_nodes.push((n_idx, *sym));
            }

            // Record intra-file call / test edges
            let mut seen_calls = HashSet::new();
            for (from_idx, sym) in sym_nodes {
                let from_is_test = sym.kind == SymbolKind::Test;
                for callee in &sym.calls {
                    if let Some(&to_idx) = name_to_node.get(callee) {
                        if to_idx != from_idx && seen_calls.insert((from_idx, to_idx)) {
                            let edge_status = if self.nodes[from_idx].status.is_changed()
                                || self.nodes[to_idx].status.is_changed()
                            {
                                NodeStatus::Modified
                            } else {
                                NodeStatus::Unchanged
                            };
                            if from_is_test {
                                self.test_edges.push((from_idx, to_idx, edge_status));
                            } else {
                                self.call_edges.push((from_idx, to_idx, edge_status));
                            }
                        }
                    }
                }
            }

            if let Some(Unit::Node(first_sym)) = kids.first() {
                self.file_rep.insert(path.to_string(), *first_sym);
            }
            let mut pset = HashSet::new();
            pset.insert(path.to_string());
            self.unit_paths.insert((0, g_idx), pset);

            let (w, h) = self.layout_units(&kids, false);
            for k in &kids {
                self.shift_unit(k, GROUP_PAD, GROUP_HDR_H + GROUP_PAD);
            }
            let gw = w + GROUP_PAD * 2.0;
            let gh = h + GROUP_HDR_H + GROUP_PAD * 2.0;
            self.groups[g_idx].w = gw;
            self.groups[g_idx].h = gh;
            self.group_dims.insert(g_idx, (gw, gh));
            self.group_children.insert(g_idx, kids);
            return Some(Unit::Group(g_idx));
        }

        let n_idx = self.nodes.len();
        let sublabel = if let Some(c) = cf {
            format!("+{} −{}", c.additions, c.deletions)
        } else {
            file_ext(path).to_string()
        };
        self.nodes.push(MapNode {
            id: format!("f:{path}"),
            label: file_name(path).to_string(),
            sublabel,
            kind: NodeKind::File,
            status,
            path: path.to_string(),
            fi: cf.map(|c| c.fi),
            line_target: None,
            additions: cf.map(|c| c.additions).unwrap_or(0),
            deletions: cf.map(|c| c.deletions).unwrap_or(0),
            viewed: cf.map(|c| c.viewed).unwrap_or(false),
            filtered_out: cf.map(|c| c.filtered_out).unwrap_or(false),
            has_symbols,
            symbols_expanded: false,
            test_kind,
            coverage: file_cov,
            group: parent_group,
            x: 0.0,
            y: 0.0,
            w: NODE_W,
            h: NODE_H,
        });
        self.file_rep.insert(path.to_string(), n_idx);
        let mut pset = HashSet::new();
        pset.insert(path.to_string());
        self.unit_paths.insert((1, n_idx), pset);
        Some(Unit::Node(n_idx))
    }

    fn collect_dir_paths(d: &CompDir, out: &mut HashSet<String>) {
        for f in &d.files {
            out.insert(f.clone());
        }
        for c in &d.dirs {
            Self::collect_dir_paths(c, out);
        }
    }

    fn emit_dir(&mut self, d: &CompDir, parent_group: Option<usize>) -> Option<Unit> {
        let mut all_p = HashSet::new();
        Self::collect_dir_paths(d, &mut all_p);

        if !self.opts.show_tests && all_p.iter().all(|p| self.data.test_files.contains_key(p)) {
            return None;
        }
        if (self.opts.scope == MapScope::ChangedAndNeighbors
            && !d.status.is_changed()
            && !all_p.iter().any(|p| self.neighbor_paths.contains(p)))
            || (self.opts.scope == MapScope::ChangedOnly && !d.status.is_changed())
            || !all_p.iter().any(|p| self.status_visible(self.path_status(p)))
        {
            return None;
        }

        let dir_cov = {
            let mut sum = 0.0f32;
            let mut cnt = 0usize;
            let mut tc = 0usize;
            let mut tchg = 0usize;
            for p in &all_p {
                if let Some(c) = self.data.file_coverage.get(p) {
                    sum += c.ratio;
                    cnt += 1;
                    tc += c.test_count;
                    tchg += c.tests_changed;
                }
            }
            (cnt > 0).then_some(CoverageInfo {
                ratio: sum / cnt as f32,
                source: CoverageSource::Static,
                test_count: tc,
                tests_changed: tchg,
                covered_symbols: 0,
                total_symbols: 0,
            })
        };
        let dir_test_kind = all_p
            .iter()
            .all(|p| self.data.test_files.contains_key(p))
            .then(|| all_p.iter().find_map(|p| self.data.test_files.get(p).copied()))
            .flatten();

        let collapsed = if d.status.is_changed() {
            self.opts.collapsed_dirs.contains(&d.path)
        } else {
            !self.opts.expanded_dirs.contains(&d.path)
        };

        if collapsed {
            let n_idx = self.nodes.len();
            let sublabel = if d.changed_count > 0 {
                format!("{} files · {} changed", d.file_count, d.changed_count)
            } else {
                format!("{} file{}", d.file_count, if d.file_count == 1 { "" } else { "s" })
            };
            self.nodes.push(MapNode {
                id: format!("d:{}", d.path),
                label: d.label.clone(),
                sublabel,
                kind: NodeKind::Module,
                status: d.status,
                path: d.path.clone(),
                fi: None,
                line_target: None,
                additions: d.additions,
                deletions: d.deletions,
                viewed: false,
                filtered_out: false,
                has_symbols: false,
                symbols_expanded: false,
                test_kind: dir_test_kind,
                coverage: dir_cov,
                group: parent_group,
                x: 0.0,
                y: 0.0,
                w: NODE_W,
                h: NODE_H,
            });
            self.dir_rep.insert(d.path.clone(), n_idx);
            self.unit_paths.insert((1, n_idx), all_p);
            return Some(Unit::Node(n_idx));
        }

        let g_idx = self.groups.len();
        self.groups.push(GroupBox {
            id: format!("g:{}", d.path),
            label: d.label.clone(),
            path: d.path.clone(),
            status: d.status,
            parent_group,
            file_count: d.file_count,
            changed_count: d.changed_count,
            is_file_group: false,
            fi: None,
            additions: d.additions,
            deletions: d.deletions,
            test_kind: dir_test_kind,
            coverage: dir_cov,
            x: 0.0,
            y: 0.0,
            w: 0.0,
            h: 0.0,
        });

        let mut kids = Vec::new();
        for sub in &d.dirs {
            if let Some(u) = self.emit_dir(sub, Some(g_idx)) {
                kids.push(u);
            }
        }

        // Partition files into changed vs unchanged for bucket folding
        let (mut ch_files, mut un_files): (Vec<&String>, Vec<&String>) = d
            .files
            .iter()
            .partition(|p| self.data.changed.contains_key(*p));
        ch_files.sort();
        // Prioritize unchanged files connected by dependency edges to changed files
        un_files.sort_by_key(|p| (!self.neighbor_paths.contains(*p), (*p).clone()));

        for f in ch_files {
            if let Some(u) = self.emit_file(f, Some(g_idx)) {
                kids.push(u);
            }
        }

        let visible_un: Vec<&String> = match self.opts.scope {
            MapScope::ChangedOnly => Vec::new(),
            MapScope::ChangedAndNeighbors => un_files
                .into_iter()
                .filter(|p| self.neighbor_paths.contains(*p))
                .collect(),
            MapScope::FullCodebase => un_files,
        };

        let fold_bucket =
            visible_un.len() > BUCKET_THRESHOLD && !self.opts.expanded_buckets.contains(&d.path);
        let (keep, rest) = if fold_bucket {
            visible_un.split_at(BUCKET_KEEP)
        } else {
            (visible_un.as_slice(), &[][..])
        };
        for f in keep {
            if let Some(u) = self.emit_file(f, Some(g_idx)) {
                kids.push(u);
            }
        }
        if !rest.is_empty() {
            let n_idx = self.nodes.len();
            let mut bset = HashSet::new();
            for f in rest {
                bset.insert((*f).clone());
                self.file_rep.insert((*f).clone(), n_idx);
            }
            self.nodes.push(MapNode {
                id: format!("bucket:{}", d.path),
                label: format!("+{} more unchanged", rest.len()),
                sublabel: "click to expand".to_string(),
                kind: NodeKind::Bucket,
                status: NodeStatus::Unchanged,
                path: d.path.clone(),
                fi: None,
                line_target: None,
                additions: 0,
                deletions: 0,
                viewed: false,
                filtered_out: false,
                has_symbols: false,
                symbols_expanded: false,
                test_kind: None,
                coverage: None,
                group: Some(g_idx),
                x: 0.0,
                y: 0.0,
                w: NODE_W,
                h: NODE_H,
            });
            self.unit_paths.insert((1, n_idx), bset);
            kids.push(Unit::Node(n_idx));
        }

        if kids.is_empty() {
            self.groups.pop();
            return None;
        }

        self.unit_paths.insert((0, g_idx), all_p);
        let (w, h) = self.layout_units(&kids, false);
        for k in &kids {
            self.shift_unit(k, GROUP_PAD, GROUP_HDR_H + GROUP_PAD);
        }
        let gw = w + GROUP_PAD * 2.0;
        let gh = h + GROUP_HDR_H + GROUP_PAD * 2.0;
        self.groups[g_idx].w = gw;
        self.groups[g_idx].h = gh;
        self.group_dims.insert(g_idx, (gw, gh));
        self.group_children.insert(g_idx, kids);
        Some(Unit::Group(g_idx))
    }

    fn aggregate_unit_edges(&self, units: &[Unit]) -> Vec<(usize, usize)> {
        let mut path_to_u: HashMap<&str, usize> = HashMap::new();
        for (ui, u) in units.iter().enumerate() {
            if let Some(ps) = self.unit_paths.get(&u.key()) {
                for p in ps {
                    path_to_u.insert(p.as_str(), ui);
                }
            }
        }
        let mut seen: BTreeSet<(usize, usize)> = BTreeSet::new();
        for (a, b) in &self.data.file_edges {
            if let (Some(&ua), Some(&ub)) = (path_to_u.get(a.as_str()), path_to_u.get(b.as_str())) {
                if ua != ub {
                    seen.insert((ua, ub));
                }
            }
        }
        seen.into_iter().collect()
    }

    /// Arranges sibling units in local coordinates starting at `(0, 0)` and returns `(width, height)`.
    fn layout_units(&mut self, units: &[Unit], is_root: bool) -> (f32, f32) {
        if units.is_empty() {
            return (0.0, 0.0);
        }
        let n = units.len();
        let dep_edges = self.aggregate_unit_edges(units);
        let lr = self.opts.direction == Direction::LR;

        // If no internal dependency edges, arrange as a compact balanced grid (or single column for small groups).
        if dep_edges.is_empty() {
            let cols = if is_root {
                (n as f32).sqrt().ceil().clamp(1.0, 4.0) as usize
            } else if n <= 4 {
                1
            } else {
                (n as f32).sqrt().ceil().clamp(1.0, 3.0) as usize
            };
            let gap_x = if lr { 24.0 } else { 20.0 };
            let gap_y = if lr { 16.0 } else { 18.0 };

            let mut order: Vec<usize> = (0..n).collect();
            order.sort_by_key(|&i| (!self.unit_changed(&units[i]), self.unit_label(&units[i])));

            let rows = order.len().div_ceil(cols);
            let mut col_w = vec![0.0f32; cols];
            let mut row_h = vec![0.0f32; rows];
            for (pos, &ui) in order.iter().enumerate() {
                let (r, c) = (pos / cols, pos % cols);
                let (w, h) = self.unit_size(&units[ui]);
                col_w[c] = col_w[c].max(w);
                row_h[r] = row_h[r].max(h);
            }
            let mut col_x = vec![0.0f32; cols];
            for c in 1..cols {
                col_x[c] = col_x[c - 1] + col_w[c - 1] + gap_x;
            }
            let mut row_y = vec![0.0f32; rows];
            for r in 1..rows {
                row_y[r] = row_y[r - 1] + row_h[r - 1] + gap_y;
            }
            for (pos, &ui) in order.iter().enumerate() {
                let (r, c) = (pos / cols, pos % cols);
                self.shift_unit(&units[ui], col_x[c], row_y[r]);
            }
            let total_w = col_x.last().copied().unwrap_or(0.0) + col_w.last().copied().unwrap_or(0.0);
            let total_h = row_y.last().copied().unwrap_or(0.0) + row_h.last().copied().unwrap_or(0.0);
            return (total_w, total_h);
        }

        // Break cycles via DFS to build a DAG for topological layering.
        let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n];
        for &(a, b) in &dep_edges {
            adj[a].push(b);
        }
        let mut state = vec![0u8; n]; // 0 = unvisited, 1 = on stack, 2 = done
        let mut dag_edges: Vec<(usize, usize)> = Vec::new();
        fn dfs(u: usize, adj: &[Vec<usize>], state: &mut [u8], dag: &mut Vec<(usize, usize)>) {
            state[u] = 1;
            for &v in &adj[u] {
                if state[v] == 1 {
                    continue; // back-edge breaks cycle
                }
                dag.push((u, v));
                if state[v] == 0 {
                    dfs(v, adj, state, dag);
                }
            }
            state[u] = 2;
        }
        for i in 0..n {
            if state[i] == 0 {
                dfs(i, &adj, &mut state, &mut dag_edges);
            }
        }

        let mut indeg = vec![0usize; n];
        let mut dag_adj: Vec<Vec<usize>> = vec![Vec::new(); n];
        let mut rev_adj: Vec<Vec<usize>> = vec![Vec::new(); n];
        for &(a, b) in &dag_edges {
            dag_adj[a].push(b);
            rev_adj[b].push(a);
            indeg[b] += 1;
        }
        let mut rank = vec![0usize; n];
        let mut q: VecDeque<usize> = indeg
            .iter()
            .enumerate()
            .filter_map(|(i, &d)| (d == 0).then_some(i))
            .collect();
        while let Some(u) = q.pop_front() {
            for &v in &dag_adj[u] {
                rank[v] = rank[v].max(rank[u] + 1);
                indeg[v] -= 1;
                if indeg[v] == 0 {
                    q.push_back(v);
                }
            }
        }

        let max_rank = rank.iter().copied().max().unwrap_or(0);
        let mut layers: Vec<Vec<usize>> = vec![Vec::new(); max_rank + 1];
        for (i, &r) in rank.iter().enumerate() {
            layers[r].push(i);
        }
        for layer in &mut layers {
            layer.sort_by_key(|&i| (!self.unit_changed(&units[i]), self.unit_label(&units[i])));
        }

        // 2-pass barycenter crossing reduction
        let mut pos_in_layer = vec![0usize; n];
        let update_pos = |layers: &[Vec<usize>], pos: &mut [usize]| {
            for l in layers {
                for (p, &u) in l.iter().enumerate() {
                    pos[u] = p;
                }
            }
        };
        update_pos(&layers, &mut pos_in_layer);
        for _ in 0..2 {
            for r in 1..layers.len() {
                let bary: Vec<(f32, bool, String, usize)> = layers[r]
                    .iter()
                    .map(|&u| {
                        let preds = &rev_adj[u];
                        let avg = if preds.is_empty() {
                            pos_in_layer[u] as f32
                        } else {
                            preds.iter().map(|&p| pos_in_layer[p] as f32).sum::<f32>() / preds.len() as f32
                        };
                        (avg, !self.unit_changed(&units[u]), self.unit_label(&units[u]), u)
                    })
                    .collect();
                let mut sorted = bary;
                sorted.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
                layers[r] = sorted.into_iter().map(|x| x.3).collect();
                update_pos(&layers, &mut pos_in_layer);
            }
            for r in (0..layers.len().saturating_sub(1)).rev() {
                let bary: Vec<(f32, bool, String, usize)> = layers[r]
                    .iter()
                    .map(|&u| {
                        let succs = &dag_adj[u];
                        let avg = if succs.is_empty() {
                            pos_in_layer[u] as f32
                        } else {
                            succs.iter().map(|&s| pos_in_layer[s] as f32).sum::<f32>() / succs.len() as f32
                        };
                        (avg, !self.unit_changed(&units[u]), self.unit_label(&units[u]), u)
                    })
                    .collect();
                let mut sorted = bary;
                sorted.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
                layers[r] = sorted.into_iter().map(|x| x.3).collect();
                update_pos(&layers, &mut pos_in_layer);
            }
        }

        let (layer_gap, item_gap) = if lr {
            (LAYER_GAP_LR, ITEM_GAP_LR)
        } else {
            (LAYER_GAP_TD, ITEM_GAP_TD)
        };

        let mut layer_primary: Vec<f32> = Vec::with_capacity(layers.len());
        let mut layer_cross: Vec<f32> = Vec::with_capacity(layers.len());
        for l in &layers {
            let mut max_p = 0.0f32;
            let mut sum_c = 0.0f32;
            for (k, &u) in l.iter().enumerate() {
                let (w, h) = self.unit_size(&units[u]);
                let (p, c) = if lr { (w, h) } else { (h, w) };
                max_p = max_p.max(p);
                sum_c += c;
                if k > 0 {
                    sum_c += item_gap;
                }
            }
            layer_primary.push(max_p);
            layer_cross.push(sum_c);
        }

        let max_cross = layer_cross.iter().copied().fold(0.0f32, f32::max);
        let mut cursor_p = 0.0f32;
        for (li, l) in layers.iter().enumerate() {
            let mut cursor_c = (max_cross - layer_cross[li]) * 0.5;
            for &u in l {
                let (w, h) = self.unit_size(&units[u]);
                let (dx, dy) = if lr {
                    (cursor_p + (layer_primary[li] - w) * 0.5, cursor_c)
                } else {
                    (cursor_c, cursor_p + (layer_primary[li] - h) * 0.5)
                };
                self.shift_unit(&units[u], dx, dy);
                cursor_c += (if lr { h } else { w }) + item_gap;
            }
            cursor_p += layer_primary[li] + layer_gap;
        }
        let total_p = (cursor_p - layer_gap).max(0.0);
        if lr {
            (total_p, max_cross)
        } else {
            (max_cross, total_p)
        }
    }

    fn resolve_node_for_path(&self, path: &str) -> Option<usize> {
        if let Some(&n) = self.file_rep.get(path) {
            return Some(n);
        }
        // Check collapsed ancestor directories from longest to shortest
        let mut cur = parent_dir(path);
        while !cur.is_empty() {
            if let Some(&n) = self.dir_rep.get(cur) {
                return Some(n);
            }
            cur = parent_dir(cur);
        }
        None
    }
}

type Bezier = ((f32, f32), (f32, f32), (f32, f32), (f32, f32));

fn route_bezier(
    from: &MapNode,
    to: &MapNode,
    dir: Direction,
    out_slot: (usize, usize),
    in_slot: (usize, usize),
) -> Bezier {
    let slot_offset = |(idx, total): (usize, usize), span: f32| -> f32 {
        if total <= 1 {
            return 0.0;
        }
        let usable = (span * 0.6).min(total as f32 * 10.0);
        let t = idx as f32 / (total - 1) as f32 - 0.5;
        t * usable
    };

    match dir {
        Direction::LR => {
            let y0 = from.y + from.h * 0.5 + slot_offset(out_slot, from.h);
            let y1 = to.y + to.h * 0.5 + slot_offset(in_slot, to.h);
            if to.x + to.w * 0.5 < from.x + from.w * 0.5 {
                // Back-edge: arch cleanly above/below the nodes
                let p0 = (from.x + from.w, y0);
                let p1 = (to.x, y1);
                let dx = (from.x - to.x).abs().max(80.0);
                let lift = (dx * 0.25).clamp(48.0, 120.0);
                let sign = if y0 <= y1 { -1.0 } else { 1.0 };
                let c1 = (p0.0 + 48.0, p0.1 + sign * lift);
                let c2 = (p1.0 - 48.0, p1.1 + sign * lift);
                (p0, c1, c2, p1)
            } else {
                let p0 = (from.x + from.w, y0);
                let p1 = (to.x, y1);
                let dx = ((p1.0 - p0.0).abs() * 0.5).max(32.0);
                (p0, (p0.0 + dx, p0.1), (p1.0 - dx, p1.1), p1)
            }
        }
        Direction::TD => {
            let x0 = from.x + from.w * 0.5 + slot_offset(out_slot, from.w);
            let x1 = to.x + to.w * 0.5 + slot_offset(in_slot, to.w);
            if to.y + to.h * 0.5 < from.y + from.h * 0.5 {
                let p0 = (x0, from.y + from.h);
                let p1 = (x1, to.y);
                let dy = (from.y - to.y).abs().max(60.0);
                let side = (dy * 0.25).clamp(48.0, 120.0);
                let sign = if x0 <= x1 { -1.0 } else { 1.0 };
                let c1 = (p0.0 + sign * side, p0.1 + 42.0);
                let c2 = (p1.0 + sign * side, p1.1 - 42.0);
                (p0, c1, c2, p1)
            } else {
                let p0 = (x0, from.y + from.h);
                let p1 = (x1, to.y);
                let dy = ((p1.1 - p0.1).abs() * 0.5).max(28.0);
                (p0, (p0.0, p0.1 + dy), (p1.0, p1.1 - dy), p1)
            }
        }
    }
}

/// Builds a positioned compound diagram layout from cached `MapData` and display `MapOptions`.
pub fn build_layout(data: &MapData, opts: &MapOptions) -> MapLayout {
    let mut counts = StatusCounts::default();
    for p in &data.all_paths {
        match data.changed.get(p).map(|c| c.status).unwrap_or(NodeStatus::Unchanged) {
            NodeStatus::Unchanged => counts.unchanged += 1,
            NodeStatus::Added => counts.added += 1,
            NodeStatus::Modified => counts.modified += 1,
            NodeStatus::Removed => counts.removed += 1,
        }
    }

    let mut neighbor_paths: HashSet<String> = HashSet::new();
    for (a, b) in &data.file_edges {
        let ca = data.changed.contains_key(a);
        let cb = data.changed.contains_key(b);
        if ca && !cb {
            neighbor_paths.insert(b.clone());
        } else if cb && !ca {
            neighbor_paths.insert(a.clone());
        }
    }
    // Include unchanged test files linked to changed production files in Neighbors mode
    for (t, pr) in &data.test_links {
        if data.changed.contains_key(pr) && !data.changed.contains_key(t) {
            neighbor_paths.insert(t.clone());
        } else if data.changed.contains_key(t) && !data.changed.contains_key(pr) {
            neighbor_paths.insert(pr.clone());
        }
    }

    let mut raw_root = DirNode::default();
    for p in &data.all_paths {
        let parts: Vec<&str> = p.split('/').filter(|s| !s.is_empty()).collect();
        if !parts.is_empty() {
            raw_root.insert(&parts, p);
        }
    }
    let root = compress_dir(&raw_root, "", "", data);

    let mut builder = Builder {
        data,
        opts,
        neighbor_paths,
        groups: Vec::new(),
        nodes: Vec::new(),
        file_rep: HashMap::new(),
        dir_rep: HashMap::new(),
        call_edges: Vec::new(),
        test_edges: Vec::new(),
        hierarchy_edges: Vec::new(),
        group_dims: HashMap::new(),
        group_children: HashMap::new(),
        unit_paths: HashMap::new(),
    };

    let mut top_units = Vec::new();
    for d in &root.dirs {
        if let Some(u) = builder.emit_dir(d, None) {
            top_units.push(u);
        }
    }
    let (mut ch_root, mut un_root): (Vec<&String>, Vec<&String>) = root
        .files
        .iter()
        .partition(|p| data.changed.contains_key(*p));
    ch_root.sort();
    un_root.sort_by_key(|p| (!builder.neighbor_paths.contains(*p), (*p).clone()));
    for f in ch_root {
        if let Some(u) = builder.emit_file(f, None) {
            top_units.push(u);
        }
    }
    for f in un_root {
        if let Some(u) = builder.emit_file(f, None) {
            top_units.push(u);
        }
    }

    let top_edges = builder.aggregate_unit_edges(&top_units);
    let (mut width, mut height) = if top_edges.is_empty() && top_units.len() > 1 {
        // Add a subtle root repo node at layer 0 so disconnected folders still form a clean Mermaid tree.
        let root_idx = builder.nodes.len();
        builder.nodes.push(MapNode {
            id: "repo:root".to_string(),
            label: if data.repo_title.is_empty() {
                "Repository".to_string()
            } else {
                data.repo_title.clone()
            },
            sublabel: format!("{} files", data.all_paths.len()),
            kind: NodeKind::Module,
            status: root.status,
            path: String::new(),
            fi: None,
            line_target: None,
            additions: root.additions,
            deletions: root.deletions,
            viewed: false,
            filtered_out: false,
            has_symbols: false,
            symbols_expanded: false,
            test_kind: None,
            coverage: None,
            group: None,
            x: 0.0,
            y: 0.0,
            w: NODE_W,
            h: NODE_H,
        });
        let (cw, ch) = builder.layout_units(&top_units, true);
        let lr = opts.direction == Direction::LR;
        let (ox, oy) = if lr {
            (NODE_W + LAYER_GAP_LR, 0.0)
        } else {
            (0.0, NODE_H + LAYER_GAP_TD)
        };
        for u in &top_units {
            builder.shift_unit(u, ox, oy);
            let target_node = match u {
                Unit::Node(n) => Some(*n),
                Unit::Group(g) => builder
                    .group_children
                    .get(g)
                    .and_then(|kids| kids.first())
                    .and_then(|k| match k {
                        Unit::Node(n) => Some(*n),
                        Unit::Group(_) => None,
                    }),
            };
            if let Some(tn) = target_node {
                builder.hierarchy_edges.push((root_idx, tn));
            }
        }
        if lr {
            builder.nodes[root_idx].x = 0.0;
            builder.nodes[root_idx].y = (ch - NODE_H).max(0.0) * 0.5;
            (ox + cw, ch.max(NODE_H))
        } else {
            builder.nodes[root_idx].x = (cw - NODE_W).max(0.0) * 0.5;
            builder.nodes[root_idx].y = 0.0;
            (cw.max(NODE_W), oy + ch)
        }
    } else {
        builder.layout_units(&top_units, true)
    };

    // Add outer margin so borders and arrowheads never clip at 0.
    let pad = 28.0;
    for g in &mut builder.groups {
        g.x += pad;
        g.y += pad;
    }
    for n in &mut builder.nodes {
        n.x += pad;
        n.y += pad;
    }
    width += pad * 2.0;
    height += pad * 2.0;

    // Resolve final edges (tests, dependency, call, hierarchy)
    let mut raw_edges: Vec<(usize, usize, EdgeKind, NodeStatus)> = Vec::new();
    let mut seen_edges: HashSet<(usize, usize, EdgeKind)> = HashSet::new();
    let test_link_pairs: HashSet<(&str, &str)> = data
        .test_links
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    if opts.show_tests {
        for (a, b) in &data.test_links {
            if let (Some(na), Some(nb)) =
                (builder.resolve_node_for_path(a), builder.resolve_node_for_path(b))
            {
                if na != nb && seen_edges.insert((na, nb, EdgeKind::Tests)) {
                    let st = if builder.nodes[na].status.is_changed()
                        || builder.nodes[nb].status.is_changed()
                    {
                        NodeStatus::Modified
                    } else {
                        NodeStatus::Unchanged
                    };
                    raw_edges.push((na, nb, EdgeKind::Tests, st));
                }
            }
        }
    }
    for (a, b) in &data.file_edges {
        if opts.show_tests && test_link_pairs.contains(&(a.as_str(), b.as_str())) {
            continue;
        }
        if let (Some(na), Some(nb)) = (builder.resolve_node_for_path(a), builder.resolve_node_for_path(b)) {
            if na != nb && seen_edges.insert((na, nb, EdgeKind::Dependency)) {
                let st = if builder.nodes[na].status.is_changed() && builder.nodes[nb].status.is_changed() {
                    if builder.nodes[na].status == builder.nodes[nb].status {
                        builder.nodes[na].status
                    } else {
                        NodeStatus::Modified
                    }
                } else {
                    NodeStatus::Unchanged
                };
                raw_edges.push((na, nb, EdgeKind::Dependency, st));
            }
        }
    }
    for (a, b, st) in &builder.test_edges {
        if a != b && seen_edges.insert((*a, *b, EdgeKind::Tests)) {
            raw_edges.push((*a, *b, EdgeKind::Tests, *st));
        }
    }
    for (a, b, st) in &builder.call_edges {
        if a != b && seen_edges.insert((*a, *b, EdgeKind::Call)) {
            raw_edges.push((*a, *b, EdgeKind::Call, *st));
        }
    }
    for (a, b) in &builder.hierarchy_edges {
        if a != b && seen_edges.insert((*a, *b, EdgeKind::Hierarchy)) {
            raw_edges.push((*a, *b, EdgeKind::Hierarchy, NodeStatus::Unchanged));
        }
    }

    // Fan multiple edges sharing the same source/target port gently.
    let mut out_total: HashMap<usize, usize> = HashMap::new();
    let mut in_total: HashMap<usize, usize> = HashMap::new();
    for &(a, b, _, _) in &raw_edges {
        *out_total.entry(a).or_insert(0) += 1;
        *in_total.entry(b).or_insert(0) += 1;
    }
    let mut out_seen: HashMap<usize, usize> = HashMap::new();
    let mut in_seen: HashMap<usize, usize> = HashMap::new();

    let mut edges = Vec::with_capacity(raw_edges.len());
    for (a, b, kind, status) in raw_edges {
        let oi = *out_seen.entry(a).or_insert(0);
        *out_seen.get_mut(&a).unwrap() += 1;
        let ii = *in_seen.entry(b).or_insert(0);
        *in_seen.get_mut(&b).unwrap() += 1;
        let (p0, c1, c2, p1) = route_bezier(
            &builder.nodes[a],
            &builder.nodes[b],
            opts.direction,
            (oi, out_total[&a]),
            (ii, in_total[&b]),
        );
        edges.push(MapEdge {
            from: a,
            to: b,
            kind,
            status,
            p0,
            c1,
            c2,
            p1,
        });
    }

    MapLayout {
        groups: builder.groups,
        nodes: builder.nodes,
        edges,
        counts,
        width,
        height,
    }
}

fn mermaid_id(prefix: &str, idx: usize) -> String {
    format!("{prefix}_{idx}")
}

fn mermaid_label(s: &str) -> String {
    s.replace('"', "'").replace('\n', " ")
}

impl MapLayout {
    /// Exports this layout as valid Mermaid flowchart markup colored grey/green/yellow/red.
    pub fn to_mermaid(&self, dir: Direction) -> String {
        let mut out = String::new();
        out.push_str(match dir {
            Direction::LR => "flowchart LR\n",
            Direction::TD => "flowchart TD\n",
        });
        out.push_str("  classDef unchanged fill:#30363d,stroke:#8d96a0,color:#e6edf3\n");
        out.push_str("  classDef added fill:#12261e,stroke:#3fb950,color:#e6edf3\n");
        out.push_str("  classDef modified fill:#332b00,stroke:#d29922,color:#e6edf3\n");
        out.push_str("  classDef removed fill:#2d1517,stroke:#f85149,color:#e6edf3\n");

        let status_cls = |s: NodeStatus| match s {
            NodeStatus::Unchanged => "unchanged",
            NodeStatus::Added => "added",
            NodeStatus::Modified => "modified",
            NodeStatus::Removed => "removed",
        };

        fn emit_group(
            layout: &MapLayout,
            gi: usize,
            indent: usize,
            out: &mut String,
            status_cls: &dyn Fn(NodeStatus) -> &'static str,
        ) {
            let g = &layout.groups[gi];
            let pad = "  ".repeat(indent);
            out.push_str(&format!(
                "{pad}subgraph {}[\"{}\"]\n",
                mermaid_id("g", gi),
                mermaid_label(&g.label)
            ));
            for (ci, cg) in layout.groups.iter().enumerate() {
                if cg.parent_group == Some(gi) {
                    emit_group(layout, ci, indent + 1, out, status_cls);
                }
            }
            for (ni, n) in layout.nodes.iter().enumerate() {
                if n.group == Some(gi) {
                    out.push_str(&format!(
                        "{pad}  {}[\"{}\"]:::{}\n",
                        mermaid_id("n", ni),
                        mermaid_label(&n.label),
                        status_cls(n.status)
                    ));
                }
            }
            out.push_str(&format!("{pad}end\n"));
        }

        for (gi, g) in self.groups.iter().enumerate() {
            if g.parent_group.is_none() {
                emit_group(self, gi, 1, &mut out, &status_cls);
            }
        }
        for (ni, n) in self.nodes.iter().enumerate() {
            if n.group.is_none() {
                out.push_str(&format!(
                    "  {}[\"{}\"]:::{}\n",
                    mermaid_id("n", ni),
                    mermaid_label(&n.label),
                    status_cls(n.status)
                ));
            }
        }
        for e in &self.edges {
            let arrow = match e.kind {
                EdgeKind::Dependency => "-->",
                EdgeKind::Call => "-.->",
                EdgeKind::Tests => "-. tests .->",
                EdgeKind::Hierarchy => "---",
            };
            out.push_str(&format!(
                "  {} {arrow} {}\n",
                mermaid_id("n", e.from),
                mermaid_id("n", e.to)
            ));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn sample_data() -> MapData {
        let mut changed = HashMap::new();
        changed.insert(
            "src/auth/new.rs".into(),
            ChangedFile {
                fi: 0,
                path: "src/auth/new.rs".into(),
                old_path: None,
                status: NodeStatus::Added,
                additions: 20,
                deletions: 0,
                viewed: false,
                filtered_out: false,
            },
        );
        changed.insert(
            "src/core/engine.rs".into(),
            ChangedFile {
                fi: 1,
                path: "src/core/engine.rs".into(),
                old_path: None,
                status: NodeStatus::Modified,
                additions: 5,
                deletions: 3,
                viewed: false,
                filtered_out: false,
            },
        );
        changed.insert(
            "src/legacy/old.rs".into(),
            ChangedFile {
                fi: 2,
                path: "src/legacy/old.rs".into(),
                old_path: None,
                status: NodeStatus::Removed,
                additions: 0,
                deletions: 15,
                viewed: false,
                filtered_out: false,
            },
        );
        let mut file_symbols = HashMap::new();
        file_symbols.insert(
            "src/core/engine.rs".into(),
            vec![
                DiffSymbol {
                    name: "init".into(),
                    kind: SymbolKind::Function,
                    status: PartStatus::Unchanged,
                    old_lines: Some((1, 4)),
                    new_lines: Some((1, 4)),
                    calls: vec!["run".into()],
                    is_test: false,
                },
                DiffSymbol {
                    name: "run".into(),
                    kind: SymbolKind::Function,
                    status: PartStatus::Modified,
                    old_lines: Some((6, 10)),
                    new_lines: Some((6, 12)),
                    calls: vec![],
                    is_test: false,
                },
                DiffSymbol {
                    name: "deprecated".into(),
                    kind: SymbolKind::Function,
                    status: PartStatus::Removed,
                    old_lines: Some((14, 18)),
                    new_lines: None,
                    calls: vec![],
                    is_test: false,
                },
            ],
        );
        MapData {
            repo_title: "demo".into(),
            all_paths: vec![
                "src/auth/new.rs".into(),
                "src/core/engine.rs".into(),
                "src/core/util.rs".into(),
                "src/legacy/old.rs".into(),
                "src/unchanged/a.rs".into(),
                "src/unchanged/b.rs".into(),
            ],
            changed,
            file_edges: vec![
                ("src/core/engine.rs".into(), "src/auth/new.rs".into()),
                ("src/core/engine.rs".into(), "src/core/util.rs".into()),
            ],
            file_symbols,
            test_files: HashMap::new(),
            test_links: Vec::new(),
            file_coverage: HashMap::new(),
            symbol_coverage: HashMap::new(),
        }
    }

    fn rects_overlap(a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)) -> bool {
        let eps = 0.5;
        a.0 + a.2 > b.0 + eps && b.0 + b.2 > a.0 + eps && a.1 + a.3 > b.1 + eps && b.1 + b.3 > a.1 + eps
    }

    #[test]
    fn dir_status_aggregation_and_no_overlaps() {
        let data = sample_data();
        for dir in [Direction::LR, Direction::TD] {
            let layout = build_layout(&data, &MapOptions { direction: dir, ..Default::default() });
            assert_eq!(layout.counts.added, 1);
            assert_eq!(layout.counts.modified, 1);
            assert_eq!(layout.counts.removed, 1);
            assert_eq!(layout.counts.unchanged, 3);

            let auth = layout.groups.iter().find(|g| g.path == "src/auth").unwrap();
            assert_eq!(auth.status, NodeStatus::Added);
            let legacy = layout.groups.iter().find(|g| g.path == "src/legacy").unwrap();
            assert_eq!(legacy.status, NodeStatus::Removed);
            let core = layout.groups.iter().find(|g| g.path == "src/core").unwrap();
            assert_eq!(core.status, NodeStatus::Modified);
            let unch = layout.nodes.iter().find(|n| n.path == "src/unchanged").unwrap();
            assert_eq!(unch.status, NodeStatus::Unchanged);

            // Check no sibling nodes overlap
            for i in 0..layout.nodes.len() {
                for j in (i + 1)..layout.nodes.len() {
                    if layout.nodes[i].group == layout.nodes[j].group {
                        let a = (layout.nodes[i].x, layout.nodes[i].y, layout.nodes[i].w, layout.nodes[i].h);
                        let b = (layout.nodes[j].x, layout.nodes[j].y, layout.nodes[j].w, layout.nodes[j].h);
                        assert!(!rects_overlap(a, b), "overlap in {dir:?}: {} vs {}", layout.nodes[i].id, layout.nodes[j].id);
                    }
                }
            }
            // Check no sibling groups overlap
            for i in 0..layout.groups.len() {
                for j in (i + 1)..layout.groups.len() {
                    if layout.groups[i].parent_group == layout.groups[j].parent_group {
                        let a = (layout.groups[i].x, layout.groups[i].y, layout.groups[i].w, layout.groups[i].h);
                        let b = (layout.groups[j].x, layout.groups[j].y, layout.groups[j].w, layout.groups[j].h);
                        assert!(!rects_overlap(a, b), "group overlap in {dir:?}: {} vs {}", layout.groups[i].id, layout.groups[j].id);
                    }
                }
            }
        }
    }

    #[test]
    fn legend_status_filter_shows_only_selected_statuses() {
        let data = sample_data();
        let file_statuses = |opts: &MapOptions| -> Vec<(String, NodeStatus)> {
            build_layout(&data, opts)
                .nodes
                .iter()
                .filter(|n| n.kind == NodeKind::File)
                .map(|n| (n.path.clone(), n.status))
                .collect()
        };

        let mut opts = MapOptions::default();
        opts.status_filter.insert(NodeStatus::Added);
        let only_added = file_statuses(&opts);
        assert_eq!(only_added, vec![("src/auth/new.rs".to_string(), NodeStatus::Added)]);
        let layout = build_layout(&data, &opts);
        assert!(!layout.groups.iter().any(|g| g.path == "src/legacy"));
        assert!(!layout.nodes.iter().any(|n| n.path == "src/unchanged"));
        // Legend counts stay global so the user can still see what is hidden.
        assert_eq!(layout.counts.unchanged, 3);

        opts.status_filter.insert(NodeStatus::Removed);
        let mut paths: Vec<String> = file_statuses(&opts).into_iter().map(|x| x.0).collect();
        paths.sort();
        assert_eq!(paths, vec!["src/auth/new.rs".to_string(), "src/legacy/old.rs".to_string()]);

        let mut unch = MapOptions::default();
        unch.status_filter.insert(NodeStatus::Unchanged);
        let layout = build_layout(&data, &unch);
        assert!(layout.nodes.iter().all(|n| n.status == NodeStatus::Unchanged || n.kind == NodeKind::Module));
        assert!(layout.nodes.iter().any(|n| n.path == "src/unchanged"));
        assert!(!layout.nodes.iter().any(|n| n.path == "src/auth/new.rs"));
    }

    #[test]
    fn symbol_expansion_and_call_edges() {
        let data = sample_data();
        let layout = build_layout(&data, &MapOptions { show_symbols: true, ..Default::default() });
        assert!(layout.groups.iter().any(|g| g.is_file_group && g.path == "src/core/engine.rs"));
        let run = layout.nodes.iter().find(|n| n.label == "run").unwrap();
        assert_eq!(run.status, NodeStatus::Modified);
        assert_eq!(run.line_target, Some((6, false)));
        let dep = layout.nodes.iter().find(|n| n.label == "deprecated").unwrap();
        assert_eq!(dep.status, NodeStatus::Removed);
        assert_eq!(dep.line_target, Some((14, true)));
        assert!(layout.edges.iter().any(|e| e.kind == EdgeKind::Call));
    }

    #[test]
    fn changed_and_neighbors_scope_hides_unrelated_grey() {
        let data = sample_data();
        let layout = build_layout(&data, &MapOptions { scope: MapScope::ChangedAndNeighbors, ..Default::default() });
        assert!(layout.nodes.iter().any(|n| n.path == "src/core/util.rs"));
        assert!(!layout.nodes.iter().any(|n| n.path == "src/unchanged"));
    }

    #[test]
    fn changed_only_scope_hides_all_unchanged_files() {
        let data = sample_data();
        let layout = build_layout(&data, &MapOptions { scope: MapScope::ChangedOnly, ..Default::default() });
        assert!(!layout.nodes.iter().any(|n| n.path == "src/core/util.rs"));
        assert!(!layout.nodes.iter().any(|n| n.path == "src/unchanged"));
        assert!(layout.nodes.iter().all(|n| n.status.is_changed()));
        assert!(layout.groups.iter().all(|g| g.status.is_changed()));
        assert!(layout.nodes.iter().any(|n| n.path == "src/auth/new.rs"));
        assert!(layout.nodes.iter().any(|n| n.path == "src/core/engine.rs"));
        assert!(layout.nodes.iter().any(|n| n.path == "src/legacy/old.rs"));
    }

    #[test]
    fn camera_fit_and_cursor_invariant_zoom() {
        let mut cam = Camera::default();
        cam.fit(1000.0, 500.0, 800.0, 600.0, 20.0);
        assert!(cam.zoom > 0.7 && cam.zoom < 0.8);
        let (wx0, wy0) = cam.screen_to_world(320.0, 210.0);
        cam.zoom_at(1.5, 320.0, 210.0);
        let (wx1, wy1) = cam.screen_to_world(320.0, 210.0);
        assert!((wx0 - wx1).abs() < 1e-3 && (wy0 - wy1).abs() < 1e-3);
    }

    #[test]
    fn mermaid_export_has_classes_and_edges() {
        let data = sample_data();
        let layout = build_layout(&data, &MapOptions::default());
        let mm = layout.to_mermaid(Direction::LR);
        assert!(mm.starts_with("flowchart LR\n"));
        assert!(mm.contains("classDef added"));
        assert!(mm.contains("classDef modified"));
        assert!(mm.contains("classDef removed"));
        assert!(mm.contains("subgraph"));
        assert!(mm.contains("-->"));
    }

    #[test]
    fn load_map_data_real_git_repo() {
        let d = std::env::temp_dir().join(format!("perusal-codemap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("src")).unwrap();
        let g = |a: &[&str]| {
            let ok = Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(a)
                .current_dir(&d)
                .status()
                .unwrap()
                .success();
            assert!(ok, "git {a:?} failed");
        };
        g(&["init", "-q", "-b", "main"]);
        std::fs::write(d.join("Cargo.toml"), "[package]\nname = \"demo\"\n").unwrap();
        std::fs::write(d.join("src/main.rs"), "mod auth;\nmod util;\nfn main() { auth::check(); }\n").unwrap();
        std::fs::write(d.join("src/auth.rs"), "pub fn check() -> bool { true }\npub fn old_auth() {}\n").unwrap();
        std::fs::write(d.join("src/util.rs"), "pub fn fmt() {}\n").unwrap();
        std::fs::write(d.join("src/legacy.rs"), "pub fn dead() {}\n").unwrap();
        std::fs::write(d.join("src/rename_old.rs"), "pub fn r() {}\n").unwrap();
        g(&["add", "-A"]);
        g(&["commit", "-qm", "base"]);

        g(&["checkout", "-qb", "feat"]);
        std::fs::write(d.join("src/auth.rs"), "pub fn check() -> bool { false }\npub fn new_auth() {}\n").unwrap();
        std::fs::write(d.join("src/added.rs"), "pub fn extra() {}\n").unwrap();
        std::fs::remove_file(d.join("src/legacy.rs")).unwrap();
        g(&["mv", "src/rename_old.rs", "src/rename_new.rs"]);
        g(&["add", "-A"]);
        g(&["commit", "-qm", "feat"]);

        let files = perusal_diff::index_range(&d, "main", "feat").unwrap();
        let visible: HashSet<usize> = (0..files.len()).collect();
        let data = load_map_data(&d, "main", "feat", "demo", &files, &visible, None);
        assert!(!data.all_paths.contains(&"src/rename_old.rs".to_string()));
        assert!(data.all_paths.contains(&"src/rename_new.rs".to_string()));
        assert_eq!(data.changed["src/auth.rs"].status, NodeStatus::Modified);
        assert_eq!(data.changed["src/added.rs"].status, NodeStatus::Added);
        assert_eq!(data.changed["src/legacy.rs"].status, NodeStatus::Removed);
        assert!(data.file_edges.contains(&("src/main.rs".into(), "src/auth.rs".into())));
        assert!(data.file_edges.contains(&("src/main.rs".into(), "src/util.rs".into())));
        assert!(data.file_symbols.contains_key("src/auth.rs"));

        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn load_map_data_works_offline_on_partial_clone() {
        let d = std::env::temp_dir().join(format!("perusal-codemap-offline-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let up = d.join("up");
        std::fs::create_dir_all(up.join("src")).unwrap();
        let g = |dir: &Path, a: &[&str]| {
            let ok = Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(a)
                .current_dir(dir)
                .status()
                .unwrap()
                .success();
            assert!(ok, "git {a:?} failed");
        };
        g(&up, &["init", "-q", "-b", "main"]);
        std::fs::write(up.join("Cargo.toml"), "[package]\nname = \"demo\"\n").unwrap();
        std::fs::write(up.join("src/keep.rs"), "pub fn keep() {}\n").unwrap();
        std::fs::write(up.join("src/mod_me.rs"), "pub fn f() {}\n").unwrap();
        std::fs::write(up.join("src/old.rs"), "pub fn old() {}\n").unwrap();
        g(&up, &["add", "-A"]);
        g(&up, &["commit", "-qm", "base"]);
        let base_sha = perusal_gitops::git(&up, &["rev-parse", "HEAD"]).unwrap();

        g(&up, &["checkout", "-qb", "pr"]);
        std::fs::write(up.join("src/mod_me.rs"), "pub fn f() { let _ = 1; }\n").unwrap();
        std::fs::write(up.join("src/new.rs"), "pub fn n() {}\n").unwrap();
        std::fs::remove_file(up.join("src/old.rs")).unwrap();
        g(&up, &["add", "-A"]);
        g(&up, &["commit", "-qm", "change"]);
        g(&up, &["update-ref", "refs/pull/42/head", "HEAD"]);
        g(&up, &["checkout", "-q", "main"]);
        g(&up, &["config", "uploadpack.allowFilter", "true"]);
        g(&up, &["config", "uploadpack.allowAnySHA1InWant", "true"]);

        let c = perusal_gitops::cache_dir(&d.join("cache"), "host/o/r");
        perusal_gitops::ensure_clone(&format!("file://{}", up.display()), &c).unwrap();
        let head_sha = perusal_gitops::fetch_mr(&c, false, 42).unwrap();
        // Remove upstream completely so any network/remote read would fail.
        std::fs::remove_dir_all(&up).unwrap();

        assert!(perusal_gitops::is_partial_clone(&c));
        let files = vec![
            FileStat::new("src/new.rs", Status::Added, 1, 0),
            FileStat::new("src/mod_me.rs", Status::Modified, 1, 1),
            FileStat::new("src/old.rs", Status::Deleted, 0, 1),
        ];
        let visible: HashSet<usize> = (0..files.len()).collect();
        let data = load_map_data(&c, &base_sha, &head_sha, "offline", &files, &visible, None);
        let layout = build_layout(&data, &MapOptions::default());

        assert_eq!(layout.counts.added, 1);
        assert_eq!(layout.counts.modified, 1);
        assert_eq!(layout.counts.removed, 1);
        assert_eq!(layout.counts.unchanged, 2); // Cargo.toml + src/keep.rs
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn coverage_gradient_and_lcov_parsing() {
        let (h0, _, _) = coverage_gradient_hsl(0.0, true);
        let (h5, _, _) = coverage_gradient_hsl(0.5, true);
        let (h1, _, _) = coverage_gradient_hsl(1.0, true);
        assert!((h0 - 0.0).abs() < 1e-4);
        assert!((h5 - 45.0 / 360.0).abs() < 1e-4);
        assert!((h1 - 135.0 / 360.0).abs() < 1e-4);

        let repo = Path::new("/repo");
        let lcov = "\
SF:/repo/src/a.rs
LF:10
LH:8
end_of_record
SF:src/b.rs
DA:1,2
DA:2,0
DA:3,1
DA:4,0
end_of_record
";
        let m = parse_lcov(lcov, repo);
        assert!((m["src/a.rs"] - 0.8).abs() < 1e-4);
        assert!((m["src/b.rs"] - 0.5).abs() < 1e-4);
    }

    #[test]
    fn test_links_static_coverage_and_show_tests_toggle() {
        let d = std::env::temp_dir().join(format!("perusal-codemap-cov-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("src")).unwrap();
        std::fs::create_dir_all(d.join("tests")).unwrap();
        let g = |a: &[&str]| {
            let ok = Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(a)
                .current_dir(&d)
                .status()
                .unwrap()
                .success();
            assert!(ok, "git {a:?} failed");
        };
        g(&["init", "-q", "-b", "main"]);
        std::fs::write(d.join("Cargo.toml"), "[package]\nname = \"demo\"\n").unwrap();
        std::fs::write(
            d.join("src/calc.rs"),
            "pub fn direct() { inner(); }\nfn inner() {}\npub fn untested() {}\n#[cfg(test)]\nmod tests {\n  use super::*;\n  #[test]\n  fn t_direct() { direct(); }\n}\n",
        )
        .unwrap();
        std::fs::write(
            d.join("tests/calc_int.rs"),
            "use demo::calc;\n#[test]\nfn it_works() { calc::direct(); }\n",
        )
        .unwrap();
        g(&["add", "-A"]);
        g(&["commit", "-qm", "base"]);

        g(&["checkout", "-qb", "feat"]);
        std::fs::write(
            d.join("src/calc.rs"),
            "pub fn direct() { inner(); }\nfn inner() { let _ = 1; }\npub fn untested() {}\n#[cfg(test)]\nmod tests {\n  use super::*;\n  #[test]\n  fn t_direct() { direct(); }\n}\n",
        )
        .unwrap();
        g(&["add", "-A"]);
        g(&["commit", "-qm", "feat"]);

        let files = perusal_diff::index_range(&d, "main", "feat").unwrap();
        let visible: HashSet<usize> = (0..files.len()).collect();
        let data = load_map_data(&d, "main", "feat", "demo", &files, &visible, None);
        assert_eq!(data.test_files.get("tests/calc_int.rs"), Some(&TestKind::Integration));
        let cov = data.file_coverage["src/calc.rs"];
        assert_eq!(cov.source, CoverageSource::Static);
        assert_eq!(cov.total_symbols, 3);
        assert!((data.symbol_coverage[&("src/calc.rs".into(), "direct".into())] - 1.0).abs() < 1e-4);
        assert!((data.symbol_coverage[&("src/calc.rs".into(), "inner".into())] - 0.5).abs() < 1e-4);
        assert!((data.symbol_coverage[&("src/calc.rs".into(), "untested".into())] - 0.0).abs() < 1e-4);
        assert!((cov.ratio - 0.5).abs() < 1e-4); // (1.0 + 0.5 + 0.0) / 3 = 0.5
        assert!(cov.test_count >= 1);

        let with_tests = build_layout(&data, &MapOptions { show_symbols: true, show_tests: true, ..Default::default() });
        assert!(with_tests.edges.iter().any(|e| e.kind == EdgeKind::Tests));
        assert!(with_tests.nodes.iter().any(|n| n.kind == NodeKind::Symbol(SymbolKind::Test)));

        let no_tests = build_layout(&data, &MapOptions { show_symbols: true, show_tests: false, ..Default::default() });
        assert!(!no_tests.edges.iter().any(|e| e.kind == EdgeKind::Tests));
        assert!(!no_tests.nodes.iter().any(|n| n.kind == NodeKind::Symbol(SymbolKind::Test)));
        assert!(!no_tests.nodes.iter().any(|n| n.path == "tests/calc_int.rs"));
        assert!(no_tests.groups.iter().find(|g| g.path == "src/calc.rs").unwrap().coverage.is_some());

        let _ = std::fs::remove_dir_all(&d);
    }
}
