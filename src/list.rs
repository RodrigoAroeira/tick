use crate::item::Item;

#[derive(Clone, Debug, Default)]
pub struct List {
    items: Vec<Item>,
    idx: usize,
    folded: bool,
}

impl List {
    pub fn new(items: Vec<Item>) -> Self {
        let folded = !items.is_empty();
        Self {
            items,
            idx: 0,
            folded,
        }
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

    pub fn folded(&self) -> bool {
        self.folded
    }

    pub fn toggle_fold(&mut self) {
        self.folded.toggle()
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
