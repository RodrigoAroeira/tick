use crate::list::List;

#[derive(Clone, Debug, Default)]
pub struct Item {
    title: String,
    children: List,
    done: bool,
}

impl Item {
    pub fn new(title: String, children: List, done: bool) -> Self {
        Self {
            title,
            children,
            done,
        }
    }

    pub fn set_title(&mut self, title: String) {
        self.title = title;
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn children(&self) -> &List {
        &self.children
    }

    /// Children to walk when rendering or navigating: `None` when folded
    /// with children, `Some(&[])` for a leaf.
    pub fn visible_children(&self) -> Option<&[Item]> {
        (!self.children.folded() || self.children.items().is_empty())
            .then_some(self.children.items())
    }

    pub fn children_mut(&mut self) -> &mut List {
        &mut self.children
    }

    pub fn title_mut(&mut self) -> &mut String {
        &mut self.title
    }

    pub fn done(&self) -> bool {
        self.done
    }

    pub fn set_done(&mut self, done: bool) {
        self.done = done;
    }
}
