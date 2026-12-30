use std::collections::{BTreeSet, HashMap};

type Node = (usize, usize);

#[derive(Debug, Default, Clone)]
pub struct FeatureOrder {
    pub steps: Vec<Vec<String>>,
}

impl FeatureOrder {
    pub fn new<'a>(biomes: impl IntoIterator<Item = &'a [Vec<String>]>) -> Self {
        let mut names: Vec<&str> = Vec::new();
        let mut ids: HashMap<&str, usize> = HashMap::new();
        let mut next: HashMap<Node, BTreeSet<Node>> = HashMap::new();
        for steps in biomes {
            let mut previous: Option<Node> = None;
            for (step, features) in steps.iter().enumerate() {
                for feature in features {
                    let id = *ids.entry(feature).or_insert_with(|| {
                        names.push(feature);
                        names.len() - 1
                    });
                    let node = (step, id);
                    next.entry(node).or_default();
                    if let Some(before) = previous.replace(node) {
                        next.entry(before).or_default().insert(node);
                    }
                }
            }
        }
        let roots: BTreeSet<Node> = next.keys().copied().collect();
        let mut done: BTreeSet<Node> = BTreeSet::new();
        let mut finished = Vec::with_capacity(roots.len());
        for root in roots {
            visit(root, &next, &mut done, &mut finished);
        }
        let count = finished.iter().map(|n| n.0 + 1).max().unwrap_or(0);
        let mut steps = vec![Vec::new(); count];
        for (step, id) in finished.into_iter().rev() {
            steps[step].push(names[id].to_owned());
        }
        Self { steps }
    }
}

fn visit(
    node: Node,
    next: &HashMap<Node, BTreeSet<Node>>,
    done: &mut BTreeSet<Node>,
    finished: &mut Vec<Node>,
) {
    if !done.insert(node) {
        return;
    }
    for &child in next.get(&node).into_iter().flatten() {
        visit(child, next, done, finished);
    }
    finished.push(node);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn steps(lists: &[&[&str]]) -> Vec<Vec<String>> {
        lists
            .iter()
            .map(|l| l.iter().map(|s| (*s).to_owned()).collect())
            .collect()
    }

    #[test]
    fn one_biome_keeps_its_order() {
        let biome = steps(&[&["a", "b"], &[], &["c"]]);
        let order = FeatureOrder::new([biome.as_slice()]);
        assert_eq!(order.steps, biome);
    }

    #[test]
    fn every_biome_list_stays_in_order() {
        let first = steps(&[&["a", "c", "d"]]);
        let second = steps(&[&["b", "c", "e"]]);
        let order = FeatureOrder::new([first.as_slice(), second.as_slice()]);
        let at = |name: &str| order.steps[0].iter().position(|f| f == name);
        assert!(at("a") < at("c") && at("b") < at("c"));
        assert!(at("c") < at("d") && at("c") < at("e"));
        assert_eq!(order.steps[0], ["b", "a", "c", "e", "d"]);
    }
}
