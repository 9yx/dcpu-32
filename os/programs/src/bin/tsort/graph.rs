//! Ordering constraints between byte-string identifiers.
use alloc::{collections::BTreeMap, rc::Rc, vec, vec::Vec};

#[derive(Default)]
pub struct Graph {
    ids: BTreeMap<Rc<[u8]>, usize>,
    names: Vec<Rc<[u8]>>,
    successors: Vec<Vec<usize>>,
}

impl Graph {
    pub fn item(&mut self, name: &[u8]) -> usize {
        if let Some(&id) = self.ids.get(name) {
            return id;
        }
        let id = self.names.len();
        let name = Rc::<[u8]>::from(name);
        self.ids.insert(name.clone(), id);
        self.names.push(name);
        self.successors.push(Vec::new());
        id
    }

    pub fn precedes(&mut self, first: usize, second: usize) {
        if first != second {
            self.successors[first].push(second);
        }
    }

    pub fn name(&self, id: usize) -> &[u8] {
        &self.names[id]
    }

    /// Reverse DFS finishing order respects every edge of an acyclic graph.
    /// Each edge back to the current path closes one concrete cycle.
    pub fn order<E>(&mut self, mut cycle: impl FnMut(&Self, &[usize]) -> Result<(), E>) -> Result<Vec<usize>, E> {
        for edges in &mut self.successors {
            edges.sort_unstable();
            edges.dedup();
        }
        let mut finished = vec![false; self.names.len()];
        let mut active = vec![None; self.names.len()];
        let mut path = Vec::new();
        let mut cursors = Vec::new();
        let mut ordered = Vec::with_capacity(self.names.len());
        for root in 0..self.names.len() {
            if finished[root] { continue; }
            path.push(root);
            active[root] = Some(0);
            cursors.push(0);
            while let Some(&node) = path.last() {
                let cursor = cursors.last_mut().unwrap();
                if let Some(&next) = self.successors[node].get(*cursor) {
                    *cursor += 1;
                    if let Some(start) = active[next] {
                        cycle(self, &path[start..])?;
                    } else if !finished[next] {
                        active[next] = Some(path.len());
                        path.push(next);
                        cursors.push(0);
                    }
                } else {
                    active[node] = None;
                    finished[node] = true;
                    ordered.push(node);
                    path.pop();
                    cursors.pop();
                }
            }
        }
        ordered.reverse();
        Ok(ordered)
    }
}
