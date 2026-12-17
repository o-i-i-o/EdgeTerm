//! Terminal-area layout tree, ported from `src/layout.ts`.
//!
//! The tree's leaves are panes (each holding its own tab strip) and its inner
//! nodes split their space between children either side by side (`Row`) or
//! stacked (`Column`). Sizes are fractions of the parent summing to 1, so the
//! tree carries no pixels and survives any window size.
//!
//! Trees stay in normal form: no split with a single child and no split nested
//! in a split of the same direction.

use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitDirection {
    Row,
    Column,
}

/// Where a new pane goes relative to an existing one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Up,
    Down,
}

impl Side {
    pub fn direction(self) -> SplitDirection {
        match self {
            Self::Left | Self::Right => SplitDirection::Row,
            Self::Up | Self::Down => SplitDirection::Column,
        }
    }

    fn before(self) -> bool {
        matches!(self, Self::Left | Self::Up)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum LayoutNode {
    Leaf {
        pane_id: String,
    },
    Split {
        direction: SplitDirection,
        children: Vec<LayoutNode>,
        sizes: Vec<f32>,
    },
}

impl LayoutNode {
    pub fn leaf(pane_id: impl Into<String>) -> Self {
        Self::Leaf {
            pane_id: pane_id.into(),
        }
    }

    pub fn pane_id(&self) -> Option<&str> {
        match self {
            Self::Leaf { pane_id } => Some(pane_id),
            Self::Split { .. } => None,
        }
    }

    /// The pane ids in reading order: left to right, top to bottom.
    pub fn pane_ids(&self) -> Vec<String> {
        let mut out = Vec::new();
        self.collect_panes(&mut out);
        out
    }

    fn collect_panes(&self, out: &mut Vec<String>) {
        match self {
            Self::Leaf { pane_id } => out.push(pane_id.clone()),
            Self::Split { children, .. } => {
                for child in children {
                    child.collect_panes(out);
                }
            }
        }
    }

    pub fn pane_count(&self) -> usize {
        self.pane_ids().len()
    }

    /// The pane `step` places after (1) or before (-1) `pane_id`, wrapping.
    pub fn adjacent_pane(&self, pane_id: &str, step: isize) -> Option<String> {
        let ids = self.pane_ids();
        if ids.is_empty() {
            return None;
        }
        let index = ids.iter().position(|id| id == pane_id);
        let index = match index {
            Some(index) => index,
            None => return ids.first().cloned(),
        };
        let len = ids.len() as isize;
        let target = ((index as isize + step).rem_euclid(len)) as usize;
        ids.get(target).cloned()
    }

    /// Puts a new pane beside `pane_id` on `side`, taking half of its room.
    /// When the pane already sits in a split running that way, the new pane
    /// becomes another child of it so three panes stay one row.
    pub fn split_pane(&self, pane_id: &str, side: Side, new_pane_id: &str) -> Self {
        let direction = side.direction();
        let before = side.before();
        match self {
            Self::Leaf { pane_id: current } => {
                if current != pane_id {
                    return self.clone();
                }
                let added = Self::leaf(new_pane_id);
                let children = if before {
                    vec![added, self.clone()]
                } else {
                    vec![self.clone(), added]
                };
                Self::Split {
                    direction,
                    children,
                    sizes: vec![0.5, 0.5],
                }
            }
            Self::Split {
                direction: current_direction,
                children,
                sizes,
            } => {
                let index = children
                    .iter()
                    .position(|child| child.pane_id() == Some(pane_id));
                if let Some(index) = index
                    && *current_direction == direction
                {
                    let mut children = children.clone();
                    let mut sizes = sizes.clone();
                    let half = sizes[index] / 2.0;
                    sizes[index] = half;
                    let at = if before { index } else { index + 1 };
                    children.insert(at, Self::leaf(new_pane_id));
                    sizes.insert(at, half);
                    return Self::Split {
                        direction: *current_direction,
                        children,
                        sizes,
                    };
                }
                let children = children
                    .iter()
                    .map(|child| child.split_pane(pane_id, side, new_pane_id))
                    .collect();
                Self::Split {
                    direction: *current_direction,
                    children,
                    sizes: sizes.clone(),
                }
            }
        }
    }

    /// Takes a pane out; siblings share its room in proportion. A split left
    /// with one child gives way to that child. `None` when it was the only pane.
    pub fn remove_pane(&self, pane_id: &str) -> Option<Self> {
        match self {
            Self::Leaf { pane_id: current } => {
                if current == pane_id {
                    None
                } else {
                    Some(self.clone())
                }
            }
            Self::Split {
                direction,
                children,
                sizes,
            } => {
                let mut kept_children = Vec::new();
                let mut kept_sizes = Vec::new();
                for (index, child) in children.iter().enumerate() {
                    if let Some(kept) = child.remove_pane(pane_id) {
                        kept_children.push(kept);
                        kept_sizes.push(sizes[index]);
                    }
                }
                match kept_children.len() {
                    0 => None,
                    1 => kept_children.into_iter().next(),
                    _ => Some(normalize_split(*direction, kept_children, kept_sizes)),
                }
            }
        }
    }

    /// Moves the boundary after child `index` of the split at `path` by
    /// `delta` (a fraction of that split's extent). Neither neighbour goes
    /// below `min_size`.
    pub fn resize_split(&self, path: &[usize], index: usize, delta: f32, min_size: f32) -> Self {
        if path.is_empty() {
            let Self::Split {
                direction,
                children,
                sizes,
            } = self
            else {
                return self.clone();
            };
            if index >= sizes.len().saturating_sub(1) {
                return self.clone();
            }
            let mut sizes = sizes.clone();
            let low = min_size - sizes[index];
            let high = sizes[index + 1] - min_size;
            if low > high {
                return self.clone();
            }
            let applied = delta.clamp(low, high);
            if applied == 0.0 {
                return self.clone();
            }
            sizes[index] += applied;
            sizes[index + 1] -= applied;
            return Self::Split {
                direction: *direction,
                children: children.clone(),
                sizes,
            };
        }
        let Self::Split {
            direction,
            children,
            sizes,
        } = self
        else {
            return self.clone();
        };
        let Some(&head) = path.first() else {
            return self.clone();
        };
        let Some(child) = children.get(head) else {
            return self.clone();
        };
        let resized = child.resize_split(&path[1..], index, delta, min_size);
        if resized == *child {
            return self.clone();
        }
        let mut children = children.clone();
        children[head] = resized;
        Self::Split {
            direction: *direction,
            children,
            sizes: sizes.clone(),
        }
    }

    /// Where everything goes, in fractions of the workspace: the rectangle
    /// of each pane and the line of each draggable splitter.
    pub fn layout_rects(&self) -> LayoutRects {
        let mut rects = LayoutRects {
            panes: HashMap::new(),
            splitters: Vec::new(),
        };
        walk_layout(
            self,
            FracRect {
                x: 0.0,
                y: 0.0,
                w: 1.0,
                h: 1.0,
            },
            &[],
            &mut rects,
        );
        rects
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FracRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// A draggable boundary between two children of a split.
#[derive(Debug, Clone, PartialEq)]
pub struct SplitterRect {
    /// Child indices from the root down to the split node.
    pub path: Vec<usize>,
    /// The boundary after this child.
    pub index: usize,
    pub direction: SplitDirection,
    pub rect: FracRect,
    /// The split's own size along the split axis, as a workspace fraction.
    pub extent: f32,
}

#[derive(Debug, Clone, Default)]
pub struct LayoutRects {
    pub panes: HashMap<String, FracRect>,
    pub splitters: Vec<SplitterRect>,
}

fn walk_layout(node: &LayoutNode, rect: FracRect, path: &[usize], out: &mut LayoutRects) {
    match node {
        LayoutNode::Leaf { pane_id } => {
            out.panes.insert(pane_id.clone(), rect);
        }
        LayoutNode::Split {
            direction,
            children,
            sizes,
        } => {
            let row = *direction == SplitDirection::Row;
            let mut offset = 0.0f32;
            for (index, child) in children.iter().enumerate() {
                let size = sizes.get(index).copied().unwrap_or(0.0);
                let child_rect = if row {
                    FracRect {
                        x: rect.x + rect.w * offset,
                        y: rect.y,
                        w: rect.w * size,
                        h: rect.h,
                    }
                } else {
                    FracRect {
                        x: rect.x,
                        y: rect.y + rect.h * offset,
                        w: rect.w,
                        h: rect.h * size,
                    }
                };
                let mut child_path = path.to_vec();
                child_path.push(index);
                walk_layout(child, child_rect, &child_path, out);
                offset += size;
                if index + 1 < children.len() {
                    out.splitters.push(SplitterRect {
                        path: path.to_vec(),
                        index,
                        direction: *direction,
                        rect: if row {
                            FracRect {
                                x: rect.x + rect.w * offset,
                                y: rect.y,
                                w: 0.0,
                                h: rect.h,
                            }
                        } else {
                            FracRect {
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

fn normalize_split(
    direction: SplitDirection,
    children: Vec<LayoutNode>,
    sizes: Vec<f32>,
) -> LayoutNode {
    let mut flat_children = Vec::new();
    let mut flat_sizes = Vec::new();
    for (index, child) in children.into_iter().enumerate() {
        let size = sizes.get(index).copied().unwrap_or(0.0);
        match child {
            LayoutNode::Split {
                direction: child_direction,
                children: grandchildren,
                sizes: grand_sizes,
            } if child_direction == direction => {
                let total = if grand_sizes.is_empty() {
                    1.0
                } else {
                    grand_sizes.iter().sum::<f32>()
                };
                for (grand_index, grandchild) in grandchildren.into_iter().enumerate() {
                    flat_children.push(grandchild);
                    flat_sizes
                        .push(size * grand_sizes.get(grand_index).copied().unwrap_or(0.0) / total);
                }
            }
            other => {
                flat_children.push(other);
                flat_sizes.push(size);
            }
        }
    }
    let total: f32 = flat_sizes.iter().sum();
    let total = if total == 0.0 { 1.0 } else { total };
    LayoutNode::Split {
        direction,
        children: flat_children,
        sizes: flat_sizes.into_iter().map(|size| size / total).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> LayoutNode {
        LayoutNode::leaf("a")
    }

    #[test]
    fn splitting_same_direction_stays_flat() {
        let tree = root()
            .split_pane("a", Side::Right, "b")
            .split_pane("a", Side::Right, "c");
        assert_eq!(tree.pane_ids(), vec!["a", "c", "b"]);
        match &tree {
            LayoutNode::Split {
                direction,
                children,
                sizes,
            } => {
                assert_eq!(*direction, SplitDirection::Row);
                assert_eq!(children.len(), 3);
                let total: f32 = sizes.iter().sum();
                assert!((total - 1.0).abs() < 1e-4);
            }
            _ => panic!("expected row split"),
        }
    }

    #[test]
    fn nested_different_directions_are_kept() {
        let tree = root()
            .split_pane("a", Side::Right, "b")
            .split_pane("b", Side::Down, "c");
        assert_eq!(tree.pane_ids(), vec!["a", "b", "c"]);
        let rects = tree.layout_rects();
        let a = rects.panes["a"];
        let b = rects.panes["b"];
        let c = rects.panes["c"];
        assert!((a.x - 0.0).abs() < 1e-4);
        assert!((b.x - 0.5).abs() < 1e-4);
        assert!((c.y - 0.5).abs() < 1e-4);
        assert_eq!(rects.splitters.len(), 2);
    }

    #[test]
    fn removing_a_pane_gives_its_room_to_siblings() {
        let tree = root()
            .split_pane("a", Side::Right, "b")
            .split_pane("b", Side::Right, "c");
        let two = tree.remove_pane("c").expect("two panes remain");
        assert_eq!(two.pane_ids(), vec!["a", "b"]);
        let one = two.remove_pane("b").expect("one pane remains");
        assert_eq!(one.pane_ids(), vec!["a"]);
        assert!(LayoutNode::leaf("a").remove_pane("a").is_none());
    }

    #[test]
    fn resize_respects_minimum_sizes() {
        let tree = root().split_pane("a", Side::Right, "b");
        let resized = tree.resize_split(&[], 0, 0.25, 0.15);
        match &resized {
            LayoutNode::Split { sizes, .. } => {
                assert!((sizes[0] - 0.75).abs() < 1e-4);
                assert!((sizes[1] - 0.25).abs() < 1e-4);
            }
            _ => panic!("expected split"),
        }
        let clamped = tree.resize_split(&[], 0, -5.0, 0.15);
        match &clamped {
            LayoutNode::Split { sizes, .. } => {
                assert!((sizes[0] - 0.15).abs() < 1e-4);
            }
            _ => panic!("expected split"),
        }
    }

    #[test]
    fn adjacent_pane_wraps_around() {
        let tree = root()
            .split_pane("a", Side::Right, "b")
            .split_pane("b", Side::Right, "c");
        assert_eq!(tree.adjacent_pane("a", 1).as_deref(), Some("b"));
        assert_eq!(tree.adjacent_pane("c", 1).as_deref(), Some("a"));
        assert_eq!(tree.adjacent_pane("a", -1).as_deref(), Some("c"));
    }
}
