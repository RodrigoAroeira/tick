use crate::item::Item;

#[derive(Clone, Debug, Default)]
pub struct List {
    items: Vec<Item>,
    idx: usize,
}

impl List {
    pub fn new(items: Vec<Item>) -> Self {
        Self { items, idx: 0 }
    }

    pub fn items(&self) -> &[Item] {
        &self.items
    }

    pub fn items_mut(&mut self) -> &mut Vec<Item> {
        &mut self.items
    }

    pub fn idx(&self) -> usize {
        self.idx
    }

    pub fn set_idx(&mut self, idx: usize) {
        self.idx = idx;
    }

    pub fn clamp_idx(&mut self) {
        self.idx = self.idx.clamp(0, self.items.len().saturating_sub(1));
    }

    pub fn items_and_idx_mut(&mut self) -> (&mut Vec<Item>, &mut usize) {
        (&mut self.items, &mut self.idx)
    }
}

impl FromIterator<Item> for List {
    fn from_iter<I: IntoIterator<Item = Item>>(iter: I) -> Self {
        Self::new(iter.into_iter().collect())
    }
}
