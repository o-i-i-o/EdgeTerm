//! Workspace pane layout tree, ported from `src/layout.ts`.
//!
//! A tree whose leaves are panes (each with its own tab strip) and whose
//! inner nodes split their space between children, side by side (`Row`) or
//! stacked (`Column`). Sizes are fractions of the parent that sum to 1, so the
//! tree carries no pixels and survives any window size. Trees are kept in
//! normal form: no split with a single child and no split nested inside a
//! split of the same direction.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitDir {
    Row,
    Column,
}

/// Where a new pane goes relative to an existing one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitSide {
    Left,
    Right,
    Up,
    Down,
}

impl SplitSide {
    pub fn direction(self) -> SplitDir {
        match self {
            SplitSide::Left | SplitSide::Right => SplitDir::Row,
            SplitSide::Up | SplitSide::Down => SplitDir::Column,
        }
    }

    pub fn is_before(self) -> bool {
        matches!(self, SplitSide::Left | SplitSide::Up)
    }
}

#[derive(Debug, Clone)]
pub enum LayoutNode {
    Leaf(String),
    Split {
        direction: SplitDir,
        children: Vec<LayoutNode>,
        /// One fraction per child, summing to 1 in normal form.
        sizes: Vec<f32>,
    },
}

/// A rectangle in fractions of the workspace: 0…1 on both axes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// A draggable boundary between two children of a split.
#[derive(Debug, Clone)]
pub struct SplitterRect {
    /// Child indices from the root down to the split node.
    pub path: Vec<usize>,
    /// The boundary after this child.
    pub index: usize,
    pub direction: SplitDir,
    pub rect: Rect,
    /// The split's own size along its axis, as a fraction of the workspace.
    pub extent: f32,
}

#[derive(Debug, Clone, Default)]
pub struct LayoutRects {
    pub panes: Vec<(String, Rect)>,
    pub splitters: Vec<SplitterRect>,
}

impl LayoutRects {
    pub fn pane(&self, id: &str) -> Option<Rect> {
        self.panes
            .iter()
            .find(|(pane, _)| pane == id)
            .map(|(_, rect)| *rect)
    }
}

impl LayoutNode {
    pub fn leaf(id: &str) -> Self {
        LayoutNode::Leaf(id.to_string())
    }

    pub fn pane_ids(&self) -> Vec<String> {
        match self {
            LayoutNode::Leaf(id) => vec![id.clone()],
            LayoutNode::Split { children, .. } => {
                children.iter().flat_map(|child| child.pane_ids()).collect()
            }
        }
    }

    /// The pane `step` places after (1) or before (-1) `pane_id`, wrapping.
    pub fn adjacent_pane(&self, pane_id: &str, step: i32) -> Option<String> {
        let ids = self.pane_ids();
        if ids.is_empty() {
            return None;
        }
        let index = ids.iter().position(|id| id == pane_id);
        let Some(index) = index else {
            return ids.first().cloned();
        };
        let len = ids.len() as i32;
        let next = ((index as i32 + step) % len + len) % len;
        ids.get(next as usize).cloned()
    }

    /// Puts a new pane beside an existing one, on the given side, taking half
    /// of its room. A pane already inside a split running that way becomes
    /// another child of that split instead of creating a nested row/column.
    pub fn split_pane(
        self,
        pane_id: &str,
        side: SplitSide,
        new_pane_id: &str,
    ) -> LayoutNode {
        let direction = side.direction();
        let before = side.is_before();
        self.split_pane_inner(pane_id, direction, before, new_pane_id)
            .normalize()
    }

    fn split_pane_inner(
        self,
        pane_id: &str,
        direction: SplitDir,
        before: bool,
        new_pane_id: &str,
    ) -> LayoutNode {
        match self {
            LayoutNode::Leaf(id) => {
                if id != pane_id {
                    return LayoutNode::Leaf(id);
                }
                let added = LayoutNode::leaf(new_pane_id);
                let (children, sizes) = if before {
                    (vec![added, LayoutNode::Leaf(id)], vec![0.5, 0.5])
                } else {
                    (vec![LayoutNode::Leaf(id), added], vec![0.5, 0.5])
                };
                LayoutNode::Split {
                    direction,
                    children,
                    sizes,
                }
            }
            LayoutNode::Split {
                direction: dir,
                children,
                mut sizes,
            } => {
                let direct = children
                    .iter()
                    .position(|child| matches!(child, LayoutNode::Leaf(id) if id == pane_id));
                if let Some(index) = direct {
                    if dir == direction {
                        if sizes.len() != children.len() {
                            sizes = vec![1.0; children.len()];
                        }
                        let half = sizes[index] / 2.0;
                        sizes[index] = half;
                        let at = if before { index } else { index + 1 };
                        sizes.insert(at, half);
                        let mut next_children = children;
                        next_children.insert(at, LayoutNode::leaf(new_pane_id));
                        return LayoutNode::Split {
                            direction: dir,
                            children: next_children,
                            sizes,
                        };
                    }
                }
                let children = children
                    .into_iter()
                    .map(|child| child.split_pane_inner(pane_id, direction, before, new_pane_id))
                    .collect();
                LayoutNode::Split {
                    direction: dir,
                    children,
                    sizes,
                }
            }
        }
    }

    /// Folds same-direction nested splits into their parent and rescales the
    /// fractions so they sum to 1 again.
    pub fn normalize(self) -> LayoutNode {
        match self {
            LayoutNode::Leaf(id) => LayoutNode::Leaf(id),
            LayoutNode::Split {
                direction,
                children,
                sizes,
            } => normalize_split(direction, children, sizes),
        }
    }

    /// Takes a pane out; its siblings share the room it had. `None` when it
    /// was the only pane. A split left with one child gives way to that child.
    pub fn remove_pane(self, pane_id: &str) -> Option<LayoutNode> {
        match self {
            LayoutNode::Leaf(id) => {
                if id == pane_id {
                    None
                } else {
                    Some(LayoutNode::Leaf(id))
                }
            }
            LayoutNode::Split {
                direction,
                children,
                sizes,
            } => {
                let mut kept_children = Vec::new();
                let mut kept_sizes = Vec::new();
                for (index, child) in children.into_iter().enumerate() {
                    let size = sizes.get(index).copied().unwrap_or(1.0);
                    if let Some(kept) = child.remove_pane(pane_id) {
                        kept_children.push(kept);
                        kept_sizes.push(size);
                    }
                }
                match kept_children.len() {
                    0 => None,
                    1 => kept_children.into_iter().next(),
                    _ => Some(normalize_split(direction, kept_children, kept_sizes)),
                }
            }
        }
    }

    /// Moves the boundary after child `index` of the split at `path` by
    /// `delta` (a fraction of that split's extent); neither neighbour goes
    /// below `min_size`. Returns whether the tree changed.
    pub fn resize_split(
        &mut self,
        path: &[usize],
        index: usize,
        delta: f32,
        min_size: f32,
    ) -> bool {
        let Some((head, rest)) = path.split_first() else {
            let LayoutNode::Split { sizes, .. } = self else {
                return false;
            };
            if index + 1 >= sizes.len() {
                return false;
            }
            let low = min_size - sizes[index];
            let high = sizes[index + 1] - min_size;
            if low > high {
                return false;
            }
            let applied = delta.clamp(low, high);
            if applied == 0.0 {
                return false;
            }
            sizes[index] += applied;
            sizes[index + 1] -= applied;
            return true;
        };
        let LayoutNode::Split { children, .. } = self else {
            return false;
        };
        let Some(child) = children.get_mut(*head) else {
            return false;
        };
        child.resize_split(rest, index, delta, min_size)
    }

    /// Replaces the sizes of the split at `path`. Used while dragging a
    /// splitter so every pointer move is computed from the drag origin.
    pub fn set_split_sizes(&mut self, path: &[usize], new_sizes: &[f32]) -> bool {
        let Some((head, rest)) = path.split_first() else {
            let LayoutNode::Split { sizes, .. } = self else {
                return false;
            };
            if sizes.len() != new_sizes.len() {
                return false;
            }
            *sizes = new_sizes.to_vec();
            return true;
        };
        let LayoutNode::Split { children, .. } = self else {
            return false;
        };
        let Some(child) = children.get_mut(*head) else {
            return false;
        };
        child.set_split_sizes(rest, new_sizes)
    }

    /// Where everything goes, in fractions of the workspace: the rectangle of
    /// each pane and the line of each splitter.
    pub fn rects(&self) -> LayoutRects {
        let mut out = LayoutRects::default();
        walk_rects(
            self,
            Rect {
                x: 0.0,
                y: 0.0,
                w: 1.0,
                h: 1.0,
            },
            &[],
            &mut out,
        );
        out
    }
}

fn sum_sizes(sizes: &[f32]) -> f32 {
    sizes.iter().copied().sum()
}

fn child_size(sizes: &[f32], index: usize, count: usize) -> f32 {
    if sizes.len() == count {
        sizes.get(index).copied().unwrap_or(1.0)
    } else {
        1.0
    }
}

fn normalize_split(
    direction: SplitDir,
    children: Vec<LayoutNode>,
    sizes: Vec<f32>,
) -> LayoutNode {
    let count = children.len();
    let mut flat_children = Vec::with_capacity(count);
    let mut flat_sizes = Vec::with_capacity(count);
    for (index, child) in children.into_iter().enumerate() {
        let size = child_size(&sizes, index, count);
        match child.normalize() {
            LayoutNode::Split {
                direction: child_dir,
                children: grand_children,
                sizes: grand_sizes,
            } if child_dir == direction => {
                let total = sum_sizes(&grand_sizes);
                let total = if total > 0.0 { total } else { 1.0 };
                let grand_count = grand_children.len();
                for (grand_index, grand_child) in grand_children.into_iter().enumerate() {
                    let grand_size = if grand_sizes.len() == grand_count {
                        grand_sizes.get(grand_index).copied().unwrap_or(1.0)
                    } else {
                        1.0
                    };
                    flat_children.push(grand_child);
                    flat_sizes.push(size * grand_size / total);
                }
            }
            other => {
                flat_children.push(other);
                flat_sizes.push(size);
            }
        }
    }
    if flat_children.len() == 1 {
        return flat_children.into_iter().next().unwrap();
    }
    let total = sum_sizes(&flat_sizes);
    let total = if total > 0.0 { total } else { 1.0 };
    for size in &mut flat_sizes {
        *size /= total;
    }
    LayoutNode::Split {
        direction,
        children: flat_children,
        sizes: flat_sizes,
    }
}

fn walk_rects(node: &LayoutNode, rect: Rect, path: &[usize], out: &mut LayoutRects) {
    match node {
        LayoutNode::Leaf(id) => {
            out.panes.push((id.clone(), rect));
        }
        LayoutNode::Split {
            direction,
            children,
            sizes,
        } => {
            let row = *direction == SplitDir::Row;
            let count = children.len();
            let mut offset = 0.0f32;
            for (index, child) in children.iter().enumerate() {
                let size = child_size(sizes, index, count);
                let child_rect = if row {
                    Rect {
                        x: rect.x + rect.w * offset,
                        y: rect.y,
                        w: rect.w * size,
                        h: rect.h,
                    }
                } else {
                    Rect {
                        x: rect.x,
                        y: rect.y + rect.h * offset,
                        w: rect.w,
                        h: rect.h * size,
                    }
                };
                let mut child_path = path.to_vec();
                child_path.push(index);
                walk_rects(child, child_rect, &child_path, out);
                offset += size;
                if index + 1 < count {
                    out.splitters.push(SplitterRect {
                        path: path.to_vec(),
                        index,
                        direction: *direction,
                        rect: if row {
                            Rect {
                                x: rect.x + rect.w * offset,
                                y: rect.y,
                                w: 0.0,
                                h: rect.h,
                            }
                        } else {
                            Rect {
                                x: rect.x,
                                y: rect.y + rect.h * offset,
                                w: rect.w,
                                h: 0.0,
                            }
                        },
                        extent: if row { rect.w } else { rect.h },
                    });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_flattens_same_direction() {
        let tree = LayoutNode::leaf("a")
            .split_pane("a", SplitSide::Right, "b")
            .split_pane("b", SplitSide::Right, "c");
        match &tree {
            LayoutNode::Split {
                direction: SplitDir::Row,
                children,
                sizes,
            } => {
                assert_eq!(children.len(), 3);
                assert_eq!(sizes.len(), 3);
                assert!((sizes.iter().sum::<f32>() - 1.0).abs() < 1e-5);
                assert_eq!(tree.pane_ids(), vec!["a", "b", "c"]);
            }
            _ => panic!("expected a row split"),
        }
    }

    #[test]
    fn split_before_inserts_before_leaf() {
        let tree = LayoutNode::leaf("a").split_pane("a", SplitSide::Left, "b");
        assert_eq!(tree.pane_ids(), vec!["b", "a"]);
    }

    #[test]
    fn remove_pane_collapses_remaining_split() {
        let tree = LayoutNode::leaf("a")
            .split_pane("a", SplitSide::Right, "b")
            .split_pane("b", SplitSide::Right, "c");
        let tree = tree.remove_pane("b").expect("two panes remain");
        assert_eq!(tree.pane_ids(), vec!["a", "c"]);
        assert!(matches!(tree, LayoutNode::Split { .. }));
        assert!(tree.remove_pane("a").is_some());
        assert!(LayoutNode::leaf("a").remove_pane("a").is_none());
    }

    #[test]
    fn resize_split_respects_minimum_size() {
        let mut tree = LayoutNode::leaf("a").split_pane("a", SplitSide::Right, "b");
        // Moving the divider 0.6 clamps so neither child drops below 0.4.
        assert!(tree.resize_split(&[], 0, 0.6, 0.4));
        let LayoutNode::Split { sizes, .. } = &tree else {
            panic!("expected split");
        };
        assert!((sizes[0] - 0.6).abs() < 1e-5);
        assert!((sizes[1] - 0.4).abs() < 1e-5);
        // Already at the limit: no further movement in that direction.
        assert!(!tree.resize_split(&[], 0, 0.1, 0.4));
    }

    #[test]
    fn rects_match_split_fractions() {
        let tree = LayoutNode::leaf("a").split_pane("a", SplitSide::Right, "b");
        let rects = tree.rects();
        assert_eq!(rects.panes.len(), 2);
        assert_eq!(rects.splitters.len(), 1);
        let a = rects.pane("a").unwrap();
        let b = rects.pane("b").unwrap();
        assert!((a.w - 0.5).abs() < 1e-5);
        assert!((b.x - 0.5).abs() < 1e-5);
        assert_eq!(rects.splitters[0].index, 0);
        assert_eq!(rects.splitters[0].direction, SplitDir::Row);
    }

    #[test]
    fn adjacent_pane_wraps() {
        let tree = LayoutNode::leaf("a")
            .split_pane("a", SplitSide::Right, "b")
            .split_pane("b", SplitSide::Right, "c");
        assert_eq!(tree.adjacent_pane("a", 1).as_deref(), Some("b"));
        assert_eq!(tree.adjacent_pane("a", -1).as_deref(), Some("c"));
        assert_eq!(tree.adjacent_pane("c", 1).as_deref(), Some("a"));
    }
}
