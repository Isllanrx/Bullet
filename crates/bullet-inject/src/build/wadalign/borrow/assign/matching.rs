use std::collections::HashMap;
use std::collections::hash_map::Entry;

#[derive(Debug, Default)]
pub struct Matching {
    slot_of: HashMap<usize, usize>,
    item_of: HashMap<usize, usize>,
}

impl Matching {
    pub fn slot_of(&self, item: usize) -> Option<usize> {
        self.slot_of.get(&item).copied()
    }

    pub fn item_of(&self, slot: usize) -> Option<usize> {
        self.item_of.get(&slot).copied()
    }

    pub fn free(&mut self, item: usize) {
        if let Some(slot) = self.slot_of.remove(&item) {
            self.item_of.remove(&slot);
        }
    }

    pub fn place(&mut self, item: usize, edges: &[Vec<usize>]) -> Result<(), Vec<usize>> {
        let mut reached_by: HashMap<usize, usize> = HashMap::new();
        let mut tree = vec![item];
        let mut next = 0;
        while let Some(&current) = tree.get(next) {
            next += 1;
            let free = edges[current]
                .iter()
                .find(|slot| !self.item_of.contains_key(slot));
            if let Some(&free) = free {
                self.shift(current, free, &reached_by);
                return Ok(());
            }
            for &slot in &edges[current] {
                if let Some(owner) = self.item_of(slot)
                    && let Entry::Vacant(unseen) = reached_by.entry(slot)
                {
                    unseen.insert(current);
                    tree.push(owner);
                }
            }
        }
        Err(tree)
    }

    fn shift(&mut self, item: usize, free: usize, reached_by: &HashMap<usize, usize>) {
        let mut item = item;
        let mut slot = free;
        loop {
            self.item_of.insert(slot, item);
            let Some(left) = self.slot_of.insert(item, slot) else {
                return;
            };
            let Some(&taker) = reached_by.get(&left) else {
                return;
            };
            slot = left;
            item = taker;
        }
    }
}
