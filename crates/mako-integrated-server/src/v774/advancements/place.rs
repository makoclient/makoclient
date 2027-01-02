//! Where the client draws the entries of a tree: C. Buchheim, M. Jünger, S. Leipert, "Improving
//! Walker's Algorithm to Run in Linear Time" (Graph Drawing 2002). Neighbours stand 1 apart and a
//! parent in the middle of its first and last child. All 367 recorded places come out exactly.

struct Node {
    parent: Option<usize>,
    children: Vec<usize>,
    /// Which child of its parent it is.
    number: usize,
    y: f32,
    /// What everything below it still has to move by.
    below: f32,
    change: f32,
    shift: f32,
    /// Where the outline of the subtree goes on when there is no child.
    thread: Option<usize>,
    ancestor: usize,
    /// For its children: the one that is in the way when no ancestor tells.
    in_the_way: usize,
}

struct Tree(Vec<Node>);

/// `order` has every entry after its parent. An entry that is not `drawn` has no place: its children
/// stand where it would, as children of its parent.
pub(super) fn places(
    parents: &[Option<usize>],
    order: &[usize],
    drawn: &[bool],
) -> Vec<Option<[f32; 2]>> {
    let mut tree = Tree((0..parents.len()).map(Node::new).collect());
    let mut drawn_above = vec![None; parents.len()];
    for &at in order {
        drawn_above[at] = parents[at].and_then(|parent| {
            if drawn[parent] || parents[parent].is_none() {
                Some(parent)
            } else {
                drawn_above[parent]
            }
        });
        if drawn[at]
            && let Some(parent) = drawn_above[at]
        {
            tree.add(parent, at);
        }
    }
    let mut places = vec![None; parents.len()];
    for &root in order.iter().filter(|&&at| parents[at].is_none()) {
        let found = tree.places_below(root);
        let drawn = || found.iter().filter(|(at, _)| drawn[*at]);
        let smallest = drawn().fold(f32::INFINITY, |least, (_, [_, y])| least.min(*y));
        for &(at, [x, y]) in drawn() {
            places[at] = Some([x, y - smallest]);
        }
    }
    places
}

impl Node {
    fn new(at: usize) -> Self {
        Self {
            parent: None,
            children: Vec::new(),
            number: 0,
            y: 0.0,
            below: 0.0,
            change: 0.0,
            shift: 0.0,
            thread: None,
            ancestor: at,
            in_the_way: at,
        }
    }
}

impl Tree {
    fn add(&mut self, parent: usize, at: usize) {
        self.0[at].parent = Some(parent);
        self.0[at].number = self.0[parent].children.len();
        if self.0[parent].children.is_empty() {
            self.0[parent].in_the_way = at;
        }
        self.0[parent].children.push(at);
    }

    fn places_below(&mut self, root: usize) -> Vec<(usize, [f32; 2])> {
        let mut down = Vec::new();
        let mut open = vec![root];
        while let Some(at) = open.pop() {
            down.push(at);
            open.extend(&self.0[at].children);
        }
        // From the back: children before their parent and brothers from first to last.
        for &at in down.iter().rev() {
            self.stand(at);
            self.move_apart(at);
        }
        let mut found = Vec::with_capacity(down.len());
        let mut open = vec![(root, 0.0, 0.0)];
        while let Some((at, x, moved)) = open.pop() {
            let node = &self.0[at];
            found.push((at, [x, node.y + moved]));
            let children = node.children.iter();
            open.extend(children.map(|&child| (child, x + 1.0, moved + node.below)));
        }
        found
    }

    fn brother(&self, at: usize) -> Option<usize> {
        let before = self.0[at].number.checked_sub(1)?;
        self.0[self.0[at].parent?].children.get(before).copied()
    }

    fn upper(&self, at: usize) -> Option<usize> {
        self.0[at].children.first().copied().or(self.0[at].thread)
    }

    fn lower(&self, at: usize) -> Option<usize> {
        self.0[at].children.last().copied().or(self.0[at].thread)
    }

    /// Places `at` beside its brother, or in the middle of its children when it is the first.
    fn stand(&mut self, at: usize) {
        let (mut shift, mut change) = (0.0, 0.0);
        for number in (0..self.0[at].children.len()).rev() {
            let child = self.0[at].children[number];
            let child = &mut self.0[child];
            child.y += shift;
            child.below += shift;
            change += child.change;
            shift += child.shift + change;
        }
        let children = &self.0[at].children;
        let middle = match (children.first(), children.last()) {
            (Some(&first), Some(&last)) => Some((self.0[first].y + self.0[last].y) / 2.0),
            _ => None,
        };
        if let Some(brother) = self.brother(at) {
            self.0[at].y = self.0[brother].y + 1.0;
            if let Some(middle) = middle {
                self.0[at].below = self.0[at].y - middle;
            }
        } else if let Some(middle) = middle {
            self.0[at].y = middle;
        }
    }

    /// Moves `at` with everything below it until it is clear of all its earlier brothers.
    fn move_apart(&mut self, at: usize) {
        let (Some(parent), Some(brother)) = (self.0[at].parent, self.brother(at)) else {
            return;
        };
        let in_the_way = self.0[parent].in_the_way;
        // The outlines: `inner` and `outer` of this subtree, `near` and `far` of the brothers'.
        let (mut inner, mut outer) = (at, at);
        let (mut near, mut far) = (brother, self.0[parent].children[0]);
        let (mut inner_moved, mut outer_moved) = (self.0[inner].below, self.0[outer].below);
        let (mut near_moved, mut far_moved) = (self.0[near].below, self.0[far].below);
        while let (Some(next_near), Some(next_inner)) = (self.lower(near), self.upper(inner)) {
            let (Some(next_far), Some(next_outer)) = (self.upper(far), self.lower(outer)) else {
                break;
            };
            (near, inner, far, outer) = (next_near, next_inner, next_far, next_outer);
            self.0[outer].ancestor = at;
            let by = self.0[near].y + near_moved - (self.0[inner].y + inner_moved) + 1.0;
            if by > 0.0 {
                let ancestor = self.0[near].ancestor;
                let other = if self.0[ancestor].parent == Some(parent) {
                    ancestor
                } else {
                    in_the_way
                };
                self.shift(other, at, by);
                inner_moved += by;
                outer_moved += by;
            }
            near_moved += self.0[near].below;
            inner_moved += self.0[inner].below;
            far_moved += self.0[far].below;
            outer_moved += self.0[outer].below;
        }
        if let Some(next) = self.lower(near)
            && self.lower(outer).is_none()
        {
            self.0[outer].thread = Some(next);
            self.0[outer].below += near_moved - outer_moved;
        }
        if let Some(next) = self.upper(inner)
            && self.upper(far).is_none()
        {
            self.0[far].thread = Some(next);
            self.0[far].below += inner_moved - far_moved;
            self.0[parent].in_the_way = at;
        }
    }

    /// Moves `at`; the brothers between it and `other` share the gap.
    fn shift(&mut self, other: usize, at: usize, by: f32) {
        let share = by / (self.0[at].number as f32 - self.0[other].number as f32);
        self.0[other].change += share;
        let node = &mut self.0[at];
        node.change -= share;
        node.shift += by;
        node.y += by;
        node.below += by;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_deep_tree_is_no_problem() {
        const DEPTH: usize = 20_000;
        let parents: Vec<Option<usize>> = (0..DEPTH).map(|at| at.checked_sub(1)).collect();
        let order: Vec<usize> = (0..DEPTH).collect();
        let places = places(&parents, &order, &[true; DEPTH]);
        assert_eq!(places[DEPTH - 1], Some([(DEPTH - 1) as f32, 0.0]));
    }
}
