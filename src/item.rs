#[derive(Clone, Debug, Default)]
pub struct Item {
    title: String,
}

impl Item {
    pub fn new(title: String) -> Self {
        Self { title }
    }

    pub fn set_title(&mut self, title: String) {
        self.title = title;
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn title_mut(&mut self) -> &mut String {
        &mut self.title
    }
}
