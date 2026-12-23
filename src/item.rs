#[derive(Clone, Debug, Default)]
pub struct Item {
    title: String,
    done: bool,
}

impl Item {
    pub fn new(title: String, done: bool) -> Self {
        Self { title, done }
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

    // TODO: Remove this test-only code
    #[cfg(test)]
    pub fn done(&self) -> bool {
        self.done
    }

    pub fn set_done(&mut self, done: bool) {
        self.done = done;
    }
}
