//! Repository dependency graph of a multi-repository workspace (W7).
//!
//! Pure functions only: callers pass the repositories in workspace position
//! order with their `dependsOn` lists. Later phases (orchestration, release
//! sequencing) reuse [`dependency_order`] to decide what runs first, and task
//! prerequisites (SC-02) reuse it over task ids for cycle detection.

use serde::Serialize;
use std::collections::{HashMap, HashSet};

/// One repository node: its id and the ids it depends on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoNode {
    pub id: String,
    pub depends_on: Vec<String>,
}

/// Dependencies-first order plus parallelizable layers.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DependencyOrder {
    /// Every repository, each after all of its dependencies; ties keep
    /// workspace position order.
    pub order: Vec<String>,
    /// `layers[0]` has no dependencies; every repository in `layers[n]` only
    /// depends on repositories in earlier layers. Within a layer: position order.
    pub layers: Vec<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GraphError {
    SelfDependency(String),
    UnknownRepository {
        repo: String,
        dependency: String,
    },
    /// A dependency cycle, as a closed path (`a -> b -> a`).
    Cycle(Vec<String>),
}

impl std::fmt::Display for GraphError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GraphError::SelfDependency(id) => write!(f, "{id} cannot depend on itself"),
            GraphError::UnknownRepository { repo, dependency } => write!(
                f,
                "{repo} depends on {dependency}, which is not a repository of this workspace"
            ),
            GraphError::Cycle(path) => write!(f, "dependency cycle: {}", path.join(" -> ")),
        }
    }
}

/// Computes the topological order and layers. Duplicate dependency entries
/// are ignored. Errors on self-dependencies, unknown ids and cycles.
pub fn dependency_order(nodes: &[RepoNode]) -> Result<DependencyOrder, GraphError> {
    let index: HashMap<&str, usize> = nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id.as_str(), i))
        .collect();
    let mut deps: Vec<HashSet<usize>> = Vec::with_capacity(nodes.len());
    for n in nodes {
        let mut set = HashSet::new();
        for d in &n.depends_on {
            if d == &n.id {
                return Err(GraphError::SelfDependency(n.id.clone()));
            }
            let Some(&j) = index.get(d.as_str()) else {
                return Err(GraphError::UnknownRepository {
                    repo: n.id.clone(),
                    dependency: d.clone(),
                });
            };
            set.insert(j);
        }
        deps.push(set);
    }

    let mut placed = vec![false; nodes.len()];
    let mut layers: Vec<Vec<String>> = Vec::new();
    let mut remaining = nodes.len();
    while remaining > 0 {
        let layer: Vec<usize> = (0..nodes.len())
            .filter(|&i| !placed[i] && deps[i].iter().all(|&j| placed[j]))
            .collect();
        if layer.is_empty() {
            return Err(GraphError::Cycle(find_cycle(nodes, &deps, &placed)));
        }
        for &i in &layer {
            placed[i] = true;
        }
        remaining -= layer.len();
        layers.push(layer.into_iter().map(|i| nodes[i].id.clone()).collect());
    }
    Ok(DependencyOrder {
        order: layers.iter().flatten().cloned().collect(),
        layers,
    })
}

/// Walks unplaced nodes (each has an unplaced dependency) until one repeats.
fn find_cycle(nodes: &[RepoNode], deps: &[HashSet<usize>], placed: &[bool]) -> Vec<String> {
    let Some(start) = (0..nodes.len()).find(|&i| !placed[i]) else {
        return Vec::new();
    };
    let mut path = vec![start];
    let mut cur = start;
    loop {
        // Smallest unplaced dependency keeps the message deterministic.
        let next = deps[cur]
            .iter()
            .copied()
            .filter(|&j| !placed[j])
            .min()
            .expect("unplaced node has an unplaced dependency");
        if let Some(pos) = path.iter().position(|&p| p == next) {
            let mut cycle: Vec<String> = path[pos..].iter().map(|&i| nodes[i].id.clone()).collect();
            cycle.push(nodes[next].id.clone());
            return cycle;
        }
        path.push(next);
        cur = next;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: &str, deps: &[&str]) -> RepoNode {
        RepoNode {
            id: id.into(),
            depends_on: deps.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn orders_dependencies_first_and_stable_by_position() {
        // web -> api -> shared; docs independent; mobile -> api.
        let nodes = [
            node("web", &["api"]),
            node("docs", &[]),
            node("api", &["shared", "shared"]),
            node("mobile", &["api"]),
            node("shared", &[]),
        ];
        let o = dependency_order(&nodes).expect("acyclic");
        assert_eq!(
            o.layers,
            vec![vec!["docs", "shared"], vec!["api"], vec!["web", "mobile"]]
        );
        assert_eq!(o.order, ["docs", "shared", "api", "web", "mobile"]);
    }

    #[test]
    fn empty_and_independent_graphs() {
        assert_eq!(dependency_order(&[]).unwrap().order, Vec::<String>::new());
        let o = dependency_order(&[node("b", &[]), node("a", &[])]).unwrap();
        assert_eq!(o.layers, vec![vec!["b", "a"]]);
    }

    #[test]
    fn rejects_cycles_with_a_readable_path() {
        let err = dependency_order(&[
            node("a", &["b"]),
            node("b", &["c"]),
            node("c", &["a"]),
            node("d", &[]),
        ])
        .unwrap_err();
        assert_eq!(
            err,
            GraphError::Cycle(vec!["a".into(), "b".into(), "c".into(), "a".into()])
        );
        assert_eq!(err.to_string(), "dependency cycle: a -> b -> c -> a");

        // Two-node cycle reached from an acyclic tail.
        let err = dependency_order(&[node("x", &["y"]), node("y", &["z"]), node("z", &["y"])])
            .unwrap_err();
        assert_eq!(
            err,
            GraphError::Cycle(vec!["y".into(), "z".into(), "y".into()])
        );
    }

    #[test]
    fn rejects_self_and_unknown_dependencies() {
        assert_eq!(
            dependency_order(&[node("a", &["a"])]).unwrap_err(),
            GraphError::SelfDependency("a".into())
        );
        assert!(matches!(
            dependency_order(&[node("a", &["ghost"])]).unwrap_err(),
            GraphError::UnknownRepository { .. }
        ));
    }
}
