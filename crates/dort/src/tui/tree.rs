//! Read-only tree over typed discovery rows.
use super::{app::App, inventory::Page};
use std::{collections::BTreeMap, path::PathBuf, sync::Arc};
#[derive(Clone)]
pub struct Node {
    pub key: usize,
    pub raw: Option<usize>,
    pub path: PathBuf,
    pub depth: usize,
    pub branch: bool,
}
pub fn nodes(app: &App) -> Arc<[Node]> {
    match app.files_page {
        Page::Discover => super::discovery_tree::snapshot(app).all.clone(),
        Page::Managed => managed_nodes(app).into(),
        Page::Templates => std::sync::Arc::default(),
        Page::Generated => app
            .visible_file_rows()
            .into_iter()
            .map(|raw| Node {
                key: raw,
                raw: Some(raw),
                path: app.data.as_ref().expect("template inventory").managed[raw]
                    .target
                    .clone(),
                depth: 0,
                branch: false,
            })
            .collect(),
    }
}
fn managed_nodes(app: &App) -> Vec<Node> {
    let mut paths = vec![];
    for raw in app.visible_file_rows() {
        let path = app.data.as_ref().and_then(|d| {
            d.managed
                .get(raw)
                .map(|r| r.target.clone())
                .or_else(|| d.files.get(raw).map(|r| PathBuf::from(&r.0)))
        });
        if let Some(path) = path {
            paths.push((path, raw));
        }
    }
    let base = app
        .data
        .as_ref()
        .and_then(|d| d.overview.as_ref())
        .map(|o| o.host.home.clone());
    build(paths, base, |_| false)
}
/// Pure metadata hierarchy construction, also used by the passive Discover worker.
pub(super) fn build(
    paths: Vec<(PathBuf, usize)>,
    mut base: Option<PathBuf>,
    directory: impl Fn(usize) -> bool,
) -> Vec<Node> {
    if base
        .as_ref()
        .is_none_or(|b| paths.iter().any(|(p, _)| !p.starts_with(b)))
    {
        base = paths
            .first()
            .and_then(|(p, _)| p.parent())
            .map(|p| p.to_owned());
        while base
            .as_ref()
            .is_some_and(|b| paths.iter().any(|(p, _)| !p.starts_with(b)))
        {
            base = base.and_then(|b| b.parent().map(|p| p.to_owned()));
        }
    }
    let base = base.unwrap_or_default();
    let mut map: BTreeMap<PathBuf, (Option<usize>, bool)> = BTreeMap::new();
    for (path, raw) in paths {
        for parent in path.ancestors().skip(1) {
            if parent == base || !parent.starts_with(&base) || parent.as_os_str().is_empty() {
                break;
            }
            match map.entry(parent.to_owned()) {
                std::collections::btree_map::Entry::Occupied(mut entry) => {
                    entry.get_mut().1 = true;
                    break;
                }
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert((None, true));
                }
            }
        }
        map.entry(path).or_default().0 = Some(raw);
    }
    let mut nodes = Vec::with_capacity(map.len());
    let mut group = 0;
    for (path, (raw, has_children)) in map {
        let branch = has_children || raw.is_some_and(&directory);
        let key = raw.unwrap_or_else(|| {
            group += 1;
            usize::MAX - group
        });
        let depth = path
            .strip_prefix(&base)
            .unwrap_or(&path)
            .components()
            .count()
            .saturating_sub(1);
        nodes.push(Node {
            key,
            raw,
            path,
            depth,
            branch,
        });
    }
    nodes
}
pub fn visible(app: &App) -> super::discovery_tree::Rows {
    if app.discovering() {
        return super::discovery_tree::rows(app);
    }
    let all = nodes(app);
    let closed: std::collections::BTreeSet<_> = all
        .iter()
        .filter(|n| n.branch && app.inventory.managed_folded.contains(&n.path))
        .map(|n| n.path.as_path())
        .collect();
    let hidden: Vec<_> = all
        .iter()
        .map(|n| i32::from(n.path.ancestors().skip(1).any(|p| closed.contains(p))))
        .collect();
    let mask = super::visibility::Mask::new(&hidden);
    super::discovery_tree::Rows::new(all, mask)
}
pub fn position(app: &App, key: usize) -> Option<usize> {
    if app.discovering() {
        super::discovery_tree::position(app, key)
    } else {
        visible(app).iter().position(|n| n.key == key)
    }
}
pub fn marked(app: &App, node: &Node) -> bool {
    if node.branch || app.files_page == Page::Generated {
        return false;
    }
    if app.discovering() {
        app.inventory.candidate_marks.contains(&node.path)
    } else {
        node.raw
            .and_then(|r| app.data.as_ref()?.files.get(r))
            .is_some_and(|r| app.inventory.managed_marks.contains(&r.0))
    }
}
pub fn select(app: &mut App, key: usize) {
    if app.file_selection() != key {
        app.inventory.mark_refusal = None;
    }
    let visible = visible(app);
    if let Some(node) = position(app, key).and_then(|i| visible.get(i)) {
        app.inventory.group = if node.branch { Some(key) } else { None };
        if let Some(raw) = node.raw {
            match app.files_page {
                Page::Discover => app.candidate_selected = raw,
                Page::Managed => app.selected = raw,
                Page::Generated => app.inventory.generated_selected = raw,
                Page::Templates => app.templates.select(raw),
            }
        }
        // Synthetic groups retain an explicit cursor, not the previous file identity.
        if node.raw.is_none() {
            app.inventory.group = Some(key);
        }
    }
}
pub fn selected(app: &App) -> Option<Node> {
    let visible = visible(app);
    position(app, app.file_selection())
        .and_then(|i| visible.get(i))
        .cloned()
}
pub fn fold(app: &mut App, close: bool) {
    if app.files_page == Page::Generated {
        return;
    }
    if let Some(node) = selected(app) {
        let path = if node.branch {
            Some(node.path)
        } else if close {
            node.path.parent().map(|p| p.to_owned())
        } else {
            None
        };
        if let Some(path) = path {
            let all = nodes(app);
            let group_key = all
                .binary_search_by(|n| n.path.cmp(&path))
                .ok()
                .map(|i| all[i].key);
            if app.discovering() {
                super::discovery_tree::set_fold(app, path, close);
            } else {
                Arc::make_mut(&mut app.inventory.managed_folded).set(path, close);
            }
            if let Some(key) = group_key {
                app.inventory.group = Some(key);
                select(app, key);
            }
        }
    }
}
/// Right arrow: unfold a closed group, then move into its first visible child.
pub fn expand(app: &mut App) {
    let Some(node) = selected(app) else {
        return;
    };
    if !node.branch {
        return;
    }
    let folded = if app.discovering() {
        app.inventory.candidate_folded.clone()
    } else {
        app.inventory.managed_folded.clone()
    };
    if folded.contains(&node.path) {
        fold(app, false);
        return;
    }
    if let Some(child) = visible(app)
        .iter()
        .find(|n| n.depth == node.depth + 1 && n.path.starts_with(&node.path))
    {
        select(app, child.key);
    }
}
pub fn toggle(app: &mut App) {
    if app.files_page == Page::Generated {
        return;
    }
    let Some(node) = selected(app) else {
        return;
    };
    let all_nodes = nodes(app);
    let scope = if node.branch {
        all_nodes.as_ref()
    } else {
        std::slice::from_ref(&node)
    };
    let matching = scope
        .iter()
        .filter(|n| {
            !n.branch && (n.path == node.path || (node.branch && n.path.starts_with(&node.path)))
        })
        .count();
    let eligible: Vec<_> = scope
        .iter()
        .filter(|n| {
            !n.branch && (n.path == node.path || (node.branch && n.path.starts_with(&node.path)))
        })
        .filter(|n| {
            if app.discovering() {
                n.raw
                    .and_then(|r| app.discovery.as_ref()?.report.candidates.get(r))
                    .is_some_and(|c| {
                        c.supported_for_adoption
                            && app
                                .managed_destination(&c.entry.path)
                                .is_none_or(|row| row.mode != dort_core::model::FileMode::Template)
                    })
            } else {
                true
            }
        })
        .collect();
    if eligible.is_empty() {
        let reason = if app.discovering() {
            "Cannot mark: no eligible files to adopt."
        } else {
            "No files to mark."
        };
        app.inventory.mark_refusal = Some(reason.into());
        app.status = reason.into();
        return;
    }
    let skipped = matching.saturating_sub(eligible.len());
    app.inventory.mark_refusal =
        (skipped > 0).then(|| format!("Skipped {skipped} files that cannot be marked."));
    let all = eligible.iter().all(|n| marked(app, n));
    if app.discovering() {
        app.inventory.candidate_mark_revision =
            app.inventory.candidate_mark_revision.wrapping_add(1);
    }
    for n in eligible {
        if app.discovering() {
            if all {
                app.inventory.candidate_marks.remove(&n.path);
            } else {
                app.inventory.candidate_marks.insert(n.path.clone());
            }
        } else if let Some(id) = n
            .raw
            .and_then(|r| app.data.as_ref()?.files.get(r))
            .map(|r| r.0.clone())
        {
            if all {
                app.inventory.managed_marks.remove(&id);
            } else {
                app.inventory.managed_marks.insert(id);
            }
        }
    }
    app.status="Marks stay through filters and folded folders. Marking a folder marks its eligible files. E reviews discovery marks; A, K and D preview managed files.".into();
}
