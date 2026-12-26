use std::{
    fs::File,
    hint::unreachable_unchecked,
    io::{self, Write},
    mem,
    path::{Path, PathBuf},
    time::Duration,
};

use crossterm::event::{self, Event, KeyCode};

use crate::globals;
use crate::helpers;
use crate::item::Item;
use crate::render::{DrawListCtx, Renderer};
use crate::tab::Tab;
use crate::{
    action::{Action, InsertAction, TabAction},
    list::List,
};

#[derive(Clone)]
pub(crate) enum InsertMode {
    New,
    Edit(String),
}

#[derive(Clone)]
pub(crate) enum Mode {
    Normal,
    Insert(InsertMode),
    Help,
}

#[derive(Clone)]
pub struct AppState {
    pub todos: List,
    pub dones: List,
    pub curr_tab: Tab,
    pub show_number: bool,
    pub mode: Mode,
}

pub(crate) enum AppSignal {
    SaveAndQuit,
    NoSave,
    TerminalError(io::Error),
}

impl From<io::Error> for AppSignal {
    fn from(e: io::Error) -> Self {
        AppSignal::TerminalError(e)
    }
}

impl AppState {
    fn active_list(&self) -> &List {
        match self.curr_tab {
            Tab::Todos => &self.todos,
            Tab::Dones => &self.dones,
        }
    }

    fn active_list_mut(&mut self) -> &mut List {
        match self.curr_tab {
            Tab::Todos => &mut self.todos,
            Tab::Dones => &mut self.dones,
        }
    }

    fn row_count(list: &List) -> usize {
        list.items().iter().map(Self::subtree_size).sum()
    }

    fn subtree_size(item: &Item) -> usize {
        1 + item
            .visible_children()
            .map_or(0, |items| items.iter().map(Self::subtree_size).sum())
    }

    /// Appends the sibling-index path from `list` to the `row`-th item in
    /// depth-first order. Returns `false` if `row` is out of bounds.
    fn path_to_row(items: &[Item], row: &mut usize, path: &mut Vec<usize>) -> bool {
        for (i, item) in items.iter().enumerate() {
            path.push(i);
            if *row == 0 {
                return true;
            }
            *row -= 1;
            if let Some(children) = item.visible_children()
                && Self::path_to_row(children, row, path)
            {
                return true;
            }
            path.pop();
        }
        false
    }

    /// Returns the child list reached by following `path` from `list`.
    fn list_at_path<'a>(list: &'a mut List, path: &[usize]) -> Option<&'a mut List> {
        let Some((&idx, rest)) = path.split_first() else {
            return Some(list);
        };
        Self::list_at_path(list.items_mut().get_mut(idx)?.children_mut(), rest)
    }

    fn selected_path(&self) -> Option<Vec<usize>> {
        let mut path = Vec::new();
        let mut row = self.active_list().idx();
        Self::path_to_row(self.active_list().items(), &mut row, &mut path).then_some(path)
    }

    /// Makes the selected item the last child of its preceding sibling.
    /// The item keeps the same depth-first row.
    fn indent(&mut self) -> bool {
        let Some(path) = self.selected_path() else {
            return false;
        };
        let Some((&idx, parent_path)) = path.split_last() else {
            return false;
        };
        if idx == 0 {
            return false;
        }
        let Some(siblings) = Self::list_at_path(self.active_list_mut(), parent_path) else {
            return false;
        };
        let Some(item) = siblings.items_mut().try_remove(idx) else {
            return false;
        };
        let Some(prev) = siblings.items_mut().get_mut(idx - 1) else {
            unsafe { unreachable_unchecked() }
        };
        prev.children_mut().items_mut().push(item);
        true
    }

    /// Moves the selected child out of its parent, directly after the parent
    /// in the grandparent's sibling list.
    fn dedent(&mut self) -> bool {
        let Some(path) = self.selected_path() else {
            return false;
        };
        let Some((&item_idx, rest)) = path.split_last() else {
            return false;
        };
        let Some((&parent_idx, grandparent_path)) = rest.split_last() else {
            return false;
        };
        let Some(parent_list) = Self::list_at_path(self.active_list_mut(), grandparent_path) else {
            return false;
        };
        let Some(parent) = parent_list.items_mut().get_mut(parent_idx) else {
            return false;
        };
        let Some(trailing) = parent.children().items().get(item_idx + 1..) else {
            return false;
        };
        let after_rows: usize = trailing.iter().map(Self::subtree_size).sum();
        let Some(item) = parent.children_mut().items_mut().try_remove(item_idx) else {
            return false;
        };
        parent_list.items_mut().insert(parent_idx + 1, item);
        let list = self.active_list_mut();
        list.set_idx(list.idx() + after_rows);
        true
    }

    /// Returns the `n`-th item in depth-first order, consuming rows from `n`.
    fn nth<'a>(items: &'a [Item], n: &mut usize) -> Option<&'a Item> {
        for item in items {
            if *n == 0 {
                return Some(item);
            }
            *n -= 1;
            if let Some(children) = item.visible_children()
                && let Some(found) = Self::nth(children, n)
            {
                return Some(found);
            }
        }
        None
    }

    /// Mutable variant of `nth`, syncing `List::idx` on nested levels along
    /// the descent so every child list knows its selected sibling index.
    fn nth_mut<'a>(items: &'a mut [Item], n: &mut usize, idx: &mut usize) -> Option<&'a mut Item> {
        for (i, item) in items.iter_mut().enumerate() {
            *idx = i;
            if *n == 0 {
                return Some(item);
            }
            *n -= 1;
            if item.children().folded() {
                continue;
            }
            let (children, child_idx) = item.children_mut().items_and_idx_mut();
            if let Some(found) = Self::nth_mut(children, n, child_idx) {
                return Some(found);
            }
        }
        None
    }

    fn selected(&self) -> Option<&Item> {
        let mut cursor = self.active_list().idx();
        Self::nth(self.active_list().items(), &mut cursor)
    }

    fn selected_mut(&mut self) -> Option<&mut Item> {
        let mut cursor = self.active_list().idx();
        let mut scratch = 0;
        Self::nth_mut(
            self.active_list_mut().items_mut(),
            &mut cursor,
            &mut scratch,
        )
    }

    fn set_subtree_done(item: &mut Item, done: bool) {
        item.set_done(done);
        for child in item.children_mut().items_mut() {
            Self::set_subtree_done(child, done);
        }
    }

    fn item_mut_at_path<'a>(list: &'a mut List, path: &[usize]) -> Option<&'a mut Item> {
        let (&idx, parent_path) = path.split_last()?;
        let siblings = Self::list_at_path(list, parent_path)?;
        siblings.items_mut().get_mut(idx)
    }

    fn move_root_to_other_tab(&mut self, root_idx: usize, subtree_done: Option<bool>) {
        let (from, to) = match self.curr_tab {
            Tab::Todos => (&mut self.todos, &mut self.dones),
            Tab::Dones => (&mut self.dones, &mut self.todos),
        };
        let Some(mut item) = from.items_mut().try_remove(root_idx) else {
            return;
        };
        if let Some(done) = subtree_done {
            Self::set_subtree_done(&mut item, done);
        }
        to.items_mut().push(item);
        self.active_list_mut().set_idx(root_idx);
    }

    fn enter_press(&mut self) {
        let Some(path) = self.selected_path() else {
            return;
        };
        let Some((&root_idx, rest)) = path.split_first() else {
            return;
        };

        if rest.is_empty() {
            let done = matches!(self.curr_tab, Tab::Todos);
            self.move_root_to_other_tab(root_idx, Some(done));
            return;
        }

        let now_done = {
            let Some(item) = Self::item_mut_at_path(self.active_list_mut(), &path) else {
                return;
            };
            let done = !item.done();
            item.set_done(done);
            done
        };

        if now_done {
            for len in (1..path.len()).rev() {
                let Some(ancestor) = Self::item_mut_at_path(self.active_list_mut(), &path[..len])
                else {
                    return;
                };
                if !ancestor.children().items().iter().all(Item::done) {
                    break;
                }
                ancestor.set_done(true);
            }
            if self
                .active_list()
                .items()
                .get(root_idx)
                .is_some_and(Item::done)
                && matches!(self.curr_tab, Tab::Todos)
            {
                self.move_root_to_other_tab(root_idx, Some(true));
            }
        } else {
            for len in 1..path.len() {
                let Some(ancestor) = Self::item_mut_at_path(self.active_list_mut(), &path[..len])
                else {
                    return;
                };
                ancestor.set_done(false);
            }
            if matches!(self.curr_tab, Tab::Dones) {
                self.move_root_to_other_tab(root_idx, None);
            }
        }
    }

    fn switch_tab(&mut self, tab_action: TabAction) {
        match tab_action {
            TabAction::Toggle => self.curr_tab = self.curr_tab.toggle(),
            TabAction::Left => self.curr_tab = Tab::Todos,
            TabAction::Right => self.curr_tab = Tab::Dones,
        }
    }

    fn cursor_move(&mut self, direction: KeyCode) {
        let delta = match direction {
            KeyCode::Up => -1,
            KeyCode::Down => 1,
            _ => unreachable!(),
        };
        let list = self.active_list_mut();
        let cursor = list.idx().saturating_add_signed(delta);
        list.set_idx(cursor);
    }

    fn delete(&mut self) {
        let Some(path) = self.selected_path() else {
            return;
        };
        let Some((&idx, parent_path)) = path.split_last() else {
            return;
        };
        let Some(siblings) = Self::list_at_path(self.active_list_mut(), parent_path) else {
            return;
        };
        let _ = siblings.items_mut().try_remove(idx);
    }

    fn move_item(&mut self, direction: KeyCode) {
        let Some(path) = self.selected_path() else {
            return;
        };
        let Some((&idx, parent_path)) = path.split_last() else {
            return;
        };
        let Some(siblings) = Self::list_at_path(self.active_list_mut(), parent_path) else {
            return;
        };
        let (new_idx, shift, down) = match direction {
            KeyCode::Down => {
                let Some(next) = siblings.items().get(idx + 1) else {
                    return;
                };
                (idx + 1, Self::subtree_size(next), true)
            }
            KeyCode::Up => {
                let Some(prev) = idx.checked_sub(1).and_then(|i| siblings.items().get(i)) else {
                    return;
                };
                (idx - 1, Self::subtree_size(prev), false)
            }
            _ => unreachable!(),
        };
        siblings.items_mut().swap(idx, new_idx);
        let list = self.active_list_mut();
        let row = if down {
            list.idx() + shift
        } else {
            list.idx() - shift
        };
        list.set_idx(row);
    }

    fn start_insert(&mut self, direction: KeyCode) {
        self.mode = Mode::Insert(InsertMode::New);
        let Some(path) = self.selected_path() else {
            let done = matches!(self.curr_tab, Tab::Dones);
            let list = self.active_list_mut();
            let mut item = Item::default();
            item.set_done(done);
            list.items_mut().push(item);
            list.set_idx(0);
            return;
        };
        let Some((&idx, parent_path)) = path.split_last() else {
            return;
        };
        let Some(siblings) = Self::list_at_path(self.active_list_mut(), parent_path) else {
            return;
        };
        let Some(selected) = siblings.items().get(idx) else {
            return;
        };
        let (insert_idx, shift) = match direction {
            KeyCode::Up => (idx, 0),
            KeyCode::Down => (idx + 1, Self::subtree_size(selected)),
            _ => unreachable!(),
        };
        let done = selected.done();
        let mut item = Item::default();
        item.set_done(done);
        siblings.items_mut().insert(insert_idx, item);
        let list = self.active_list_mut();
        list.set_idx(list.idx() + shift);
    }

    fn start_edit(&mut self) {
        if let Some(snap) = self.get_current_buffer() {
            self.mode = Mode::Insert(InsertMode::Edit(snap.to_string()));
        }
    }

    fn insert_action(&mut self, action: InsertAction) {
        match action {
            InsertAction::Enter => self.mode = Mode::Normal,
            InsertAction::Cancel => match mem::replace(&mut self.mode, Mode::Normal) {
                Mode::Insert(InsertMode::Edit(snap)) => {
                    if let Some(buf) = self.selected_mut() {
                        buf.set_title(snap);
                    }
                }
                Mode::Insert(InsertMode::New) => self.delete(),
                _ => unreachable!(),
            },
            InsertAction::Char(c) => {
                if let Some(buf) = self.selected_mut() {
                    buf.title_mut().push(c);
                }
            }
            InsertAction::DeleteChar => {
                if let Some(buf) = self.selected_mut() {
                    buf.title_mut().pop();
                }
            }
        }
    }

    fn handle_help_action(&mut self, action: &Action) {
        match action {
            Action::SaveQuit | Action::NoSaveQuit => self.mode = Mode::Normal,
            _ => {}
        }
    }

    fn show_help(&mut self) {
        self.mode = Mode::Help;
    }

    fn toggle_show_number(&mut self) {
        self.show_number = !self.show_number;
    }

    fn get_current_buffer(&self) -> Option<&str> {
        self.selected().map(Item::title)
    }

    fn goto_list_pos(&mut self, pos: usize) {
        self.active_list_mut().set_idx(pos);
    }

    fn clamp_indexes(&mut self) {
        for list in [&mut self.todos, &mut self.dones] {
            let max = Self::row_count(list).saturating_sub(1);
            let row = list.idx().min(max);
            list.set_idx(row);
            let mut cursor = row;
            let mut scratch = 0;
            Self::nth_mut(list.items_mut(), &mut cursor, &mut scratch);
        }
    }
}

pub struct App {
    file_path: PathBuf,
    curr_state: AppState,
    undo_stack: Vec<AppState>,
    redo_stack: Vec<AppState>,
    fullscreen: bool,
}

/// Constructor / Entry Point
impl App {
    pub fn new<P>(file_path: P) -> anyhow::Result<Self>
    where
        P: AsRef<Path>,
    {
        let (todos, dones) = helpers::get_todos_dones(&file_path)?;
        let s = Self {
            file_path: file_path.as_ref().to_path_buf(),
            curr_state: AppState {
                todos,
                dones,
                curr_tab: Tab::Todos,
                show_number: false,
                mode: Mode::Normal,
            },
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            fullscreen: false,
        };
        Ok(s)
    }

    pub fn run(&mut self) -> anyhow::Result<()> {
        match self.main_loop() {
            Err(AppSignal::NoSave) => return Ok(()),
            Err(AppSignal::SaveAndQuit) | Ok(()) => {}
            Err(AppSignal::TerminalError(e)) => {
                _ = writeln!(io::stderr(), "Terminal error: {e}");
                return Err(e.into());
            }
        }

        if !self.undo_stack.is_empty() {
            self.save()?;
            println!("Saved state to {}", self.file_path.display());
        }
        Ok(())
    }
}

/// Main loop / Screen Drawing
impl App {
    fn main_loop(&mut self) -> Result<(), AppSignal> {
        let mut r = Renderer::new()?;
        loop {
            r.clear()?;
            self.write_screen(&mut r)?;
            r.present()?;

            if !event::poll(Duration::from_millis(1000 / 60))? {
                continue;
            }
            match event::read()? {
                Event::Key(event) => match self.curr_state.mode {
                    Mode::Normal => {
                        if let Ok(action) = Action::try_from(event) {
                            self.execute_action(action)?;
                        }
                    }
                    Mode::Insert(_) => {
                        if let Ok(action) = InsertAction::try_from(event) {
                            self.curr_state.insert_action(action)
                        }
                    }
                    Mode::Help => {
                        if let Ok(action) = Action::try_from(event) {
                            self.curr_state.handle_help_action(&action);
                        }
                    }
                },
                Event::Resize(x, y) => r.set_size((x, y)),
                _ => {}
            }
            self.curr_state.clamp_indexes();
        }
    }

    fn write_screen(&self, r: &mut Renderer) -> io::Result<()> {
        let term_size = r.size();
        if matches!(self.curr_state.mode, Mode::Help) {
            self.write_help_screen(r, term_size)?;
        } else {
            self.write_header(r, term_size)?;
            self.write_todos_dones(r, term_size)?;
        }
        self.write_status(r, term_size)?;
        Ok(())
    }

    fn write_header(&self, r: &mut Renderer, term_size: (u16, u16)) -> io::Result<()> {
        let col_mid = term_size.0 / 2;
        let is_tab_todo = matches!(self.curr_state.curr_tab, Tab::Todos);

        if self.fullscreen {
            let title = if is_tab_todo { "TODO" } else { "DONE" };
            return r.text((0, 0), title, true);
        }
        r.text((0, 0), "TODO", is_tab_todo)?;
        r.text((col_mid, 0), "DONE", !is_tab_todo)?;
        Ok(())
    }

    fn write_status(&self, r: &mut Renderer, (rows, cols): (u16, u16)) -> io::Result<()> {
        let txt = match self.curr_state.mode {
            Mode::Normal => "NORMAL",
            Mode::Insert(InsertMode::New) => "INSERT",
            Mode::Insert(InsertMode::Edit(_)) => "EDIT",
            Mode::Help => "HELP",
        };

        let last_line = cols - 1;
        let help_txt = "Press F1 for help";
        r.text(
            ((rows - help_txt.chars().count() as u16) / 2, last_line),
            help_txt,
            true,
        )?;
        r.text((0, last_line), txt, true)
    }

    fn help_lines(cols: usize) -> Vec<String> {
        let sep = "=".repeat(cols);
        let mut lines = vec![sep.clone(), "HELP".into(), sep.clone(), String::new()];
        let sections: &[(&str, &[(&str, &str)])] = &[
            (
                "ACTIONS",
                &[
                    ("f1", "Show this screen"),
                    ("f", "Toggle fullscreen"),
                    ("i / o", "Insert item above / below"),
                    ("e", "Edit item under cursor"),
                    ("J / K", "Move item under cursor down / up"),
                    ("> / <", "Indent / dedent item"),
                    ("u", "Undo"),
                    ("Ctrl+r", "Redo"),
                    ("s", "Save"),
                    ("q", "Save and quit"),
                    ("Q", "Quit without saving"),
                    ("z", "Toggle fold"),
                ],
            ),
            (
                "MOVEMENT",
                &[
                    ("j / k", "Move cursor down / up"),
                    ("g / G", "Jump to beginning / end"),
                    ("Tab", "Toggle Tab"),
                    ("<- / ->", "Change to todo/done tab"),
                ],
            ),
            (
                "INSERT / EDIT MODE",
                &[
                    ("(type normally)", "Edit text"),
                    ("Enter", "Save changes"),
                    ("Esc", "Cancel"),
                ],
            ),
            ("LEAVING HELP", &[("q / Q", "Quit help screen")]),
        ];
        let max_key_len = sections
            .iter()
            .flat_map(|(_, lines)| lines.iter().map(|(k, _)| k.len()))
            .max()
            .unwrap_or(0);

        for (title, rows) in sections.iter() {
            lines.push((*title).into());
            for (key, desc) in rows.iter() {
                let padded = format!("{:width$}", key, width = max_key_len);
                lines.push(format!("  {}  - {}", padded, desc));
            }
            lines.push(String::new());
        }
        lines.push(sep);
        lines
    }

    fn write_help_screen(&self, r: &mut Renderer, term_size: (u16, u16)) -> io::Result<()> {
        let last_row = term_size.1 - 1;

        for (row, line) in Self::help_lines(term_size.0 as usize).iter().enumerate() {
            let row = row as u16;
            if row >= last_row {
                break;
            }
            r.text((0, row), line, false)?;
        }

        Ok(())
    }

    fn write_todos_dones(&self, r: &mut Renderer, term_size: (u16, u16)) -> io::Result<()> {
        let (cols, rows) = term_size;
        let col_mid = cols / 2;
        let last_row = rows - 1;

        if self.fullscreen {
            let full_width = (cols as usize).saturating_sub(1);
            match self.curr_state.curr_tab {
                Tab::Todos => r.draw_items(
                    self.curr_state.todos.items(),
                    0,
                    &mut DrawListCtx {
                        is_active_tab: true,
                        selected_row: Some(self.curr_state.todos.idx()),
                        row: 0,
                        current_line: 1,
                        col_offset: 0,
                        max_width: full_width,
                        last_row,
                        show_number: self.curr_state.show_number,
                    },
                )?,
                Tab::Dones => r.draw_items(
                    self.curr_state.dones.items(),
                    0,
                    &mut DrawListCtx {
                        is_active_tab: true,
                        selected_row: Some(self.curr_state.dones.idx()),
                        row: 0,
                        current_line: 1,
                        col_offset: 0,
                        max_width: full_width,
                        last_row,
                        show_number: self.curr_state.show_number,
                    },
                )?,
            }
        } else {
            let left_width = (col_mid as usize).saturating_sub(1);
            let right_width = (cols - col_mid) as usize;

            r.draw_items(
                self.curr_state.todos.items(),
                0,
                &mut DrawListCtx {
                    is_active_tab: matches!(self.curr_state.curr_tab, Tab::Todos),
                    selected_row: (matches!(self.curr_state.curr_tab, Tab::Todos))
                        .then_some(self.curr_state.todos.idx()),
                    row: 0,
                    current_line: 1,
                    col_offset: 0,
                    max_width: left_width,
                    last_row,
                    show_number: self.curr_state.show_number,
                },
            )?;
            r.draw_items(
                self.curr_state.dones.items(),
                0,
                &mut DrawListCtx {
                    is_active_tab: matches!(self.curr_state.curr_tab, Tab::Dones),
                    selected_row: (matches!(self.curr_state.curr_tab, Tab::Dones))
                        .then_some(self.curr_state.dones.idx()),
                    row: 0,
                    current_line: 1,
                    col_offset: col_mid,
                    max_width: right_width,
                    last_row,
                    show_number: self.curr_state.show_number,
                },
            )?;
        }
        Ok(())
    }
}

/// Actions / Mode Handling
impl App {
    fn execute_action(&mut self, action: Action) -> Result<(), AppSignal> {
        match action {
            Action::Enter => {
                self.push_state();
                self.curr_state.enter_press();
            }
            Action::SwitchTab(tab) => self.curr_state.switch_tab(tab),
            Action::Insert(direction) => {
                self.push_state();
                self.curr_state.start_insert(direction);
            }
            Action::Edit => {
                self.push_state();
                self.curr_state.start_edit();
            }
            Action::MoveCursor(direction) => self.curr_state.cursor_move(direction),
            Action::MoveItem(direction) => {
                self.push_state();
                self.curr_state.move_item(direction);
            }
            Action::GotoBegin => self.curr_state.goto_list_pos(0),
            Action::GotoEnd => self.curr_state.goto_list_pos(usize::MAX),
            Action::Delete => {
                self.push_state();
                self.curr_state.delete();
            }
            Action::Save => self.save()?,
            Action::SaveQuit => return Err(AppSignal::SaveAndQuit),
            Action::NoSaveQuit => return Err(AppSignal::NoSave),
            Action::ShowHelp => self.curr_state.show_help(),
            Action::ShowNumber => self.curr_state.toggle_show_number(),
            Action::Undo => self.undo(),
            Action::Redo => self.redo(),
            Action::ToggleFullscreen => self.fullscreen = !self.fullscreen,
            Action::Indent => self.nested_edit(AppState::indent),
            Action::Dedent => self.nested_edit(AppState::dedent),
            Action::Fold => {
                if let Some(list) = self.curr_state.selected_mut().map(|it| it.children_mut())
                    && !list.items().is_empty()
                {
                    list.toggle_fold();
                }
            }
        }
        Ok(())
    }

    fn save(&self) -> io::Result<()> {
        let path = &self.file_path;
        if self.curr_state.todos.items().is_empty()
            && self.curr_state.dones.items().is_empty()
            && !self.file_path.exists()
        {
            return Ok(());
        }
        let tmp_path = self.file_path.with_extension("tmp");
        let mut tmp_file = File::create(&tmp_path)?;
        fn write_item(file: &mut File, item: &Item, prefix: &str, depth: usize) -> io::Result<()> {
            let indent: String = std::iter::repeat_n(globals::INDENT_INDICATOR, depth).collect();
            writeln!(file, "{indent}{prefix}{}", item.title())?;
            for child in item.children().items() {
                let child_prefix = if child.done() {
                    globals::DONE_PREFIX
                } else {
                    globals::TODO_PREFIX
                };
                write_item(file, child, child_prefix, depth + 1)?;
            }

            Ok(())
        }

        for root in self.curr_state.todos.items() {
            write_item(&mut tmp_file, root, globals::TODO_PREFIX, 0)?;
        }

        for root in self.curr_state.dones.items() {
            write_item(&mut tmp_file, root, globals::DONE_PREFIX, 0)?;
        }

        tmp_file.flush()?;
        std::fs::rename(tmp_path, path)?;
        Ok(())
    }
}

/// Utilities / Internal Helpers
impl App {
    fn push_state(&mut self) {
        self.redo_stack.clear();
        self.undo_stack.push(self.curr_state.clone());
    }

    fn nested_edit(&mut self, edit: fn(&mut AppState) -> bool) {
        let before = self.curr_state.clone();
        if edit(&mut self.curr_state) {
            self.redo_stack.clear();
            self.undo_stack.push(before);
        }
    }

    fn undo(&mut self) {
        if let Some(state) = self.undo_stack.pop() {
            self.redo_stack
                .push(mem::replace(&mut self.curr_state, state));
        }
    }

    fn redo(&mut self) {
        if let Some(state) = self.redo_stack.pop() {
            self.undo_stack
                .push(mem::replace(&mut self.curr_state, state));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(todos: &[&str], dones: &[&str]) -> AppState {
        AppState {
            todos: todos
                .iter()
                .map(|s| Item::new(s.to_string(), List::default(), false))
                .collect(),
            dones: dones
                .iter()
                .map(|s| Item::new(s.to_string(), List::default(), true))
                .collect(),
            curr_tab: Tab::Todos,
            show_number: false,
            mode: Mode::Normal,
        }
    }

    fn titles(tags: &[Item]) -> Vec<&str> {
        tags.iter().map(Item::title).collect()
    }

    // Mirror the clamp at the end of `App::main_loop` for direct state calls.
    fn set_cursor(s: &mut AppState, pos: usize) {
        s.active_list_mut().set_idx(pos);
        s.clamp_indexes();
    }

    fn move_cursor(s: &mut AppState, direction: KeyCode) {
        s.cursor_move(direction);
        s.clamp_indexes();
    }

    #[test]
    fn test_enter_press_moves_todo_to_done() {
        let mut s = state(&["task1", "task2"], &[]);
        s.enter_press();
        assert_eq!(titles(s.todos.items()), ["task2"]);
        assert_eq!(titles(s.dones.items()), ["task1"]);
    }

    #[test]
    fn test_enter_press_moves_done_to_todo() {
        let mut s = state(&[], &["done1", "done2"]);
        s.curr_tab = Tab::Dones;
        s.enter_press();
        assert_eq!(titles(s.dones.items()), ["done2"]);
        assert_eq!(titles(s.todos.items()), ["done1"]);
    }

    #[test]
    fn test_enter_press_sets_done_status() {
        let mut s = state(&["task1"], &[]);
        s.enter_press();
        assert!(s.dones.items()[0].done());
        assert_eq!(s.dones.items()[0].title(), "task1");

        s.curr_tab = Tab::Dones;
        s.enter_press();
        assert!(!s.todos.items()[0].done());
    }

    #[test]
    fn test_start_insert_in_dones_sets_done_status() {
        let mut s = state(&[], &["done1"]);
        s.curr_tab = Tab::Dones;
        s.start_insert(KeyCode::Down);
        assert!(s.dones.items().iter().all(Item::done));
    }

    #[test]
    fn test_enter_press_empty_todos() {
        let mut s = state(&[], &["done1"]);
        s.enter_press();
        assert!(s.todos.items().is_empty());
        assert_eq!(titles(s.dones.items()), ["done1"]);
    }

    #[test]
    fn test_enter_press_empty_dones() {
        let mut s = state(&["task1"], &[]);
        s.curr_tab = Tab::Dones;
        s.enter_press();
        assert!(s.dones.items().is_empty());
        assert_eq!(titles(s.todos.items()), ["task1"]);
    }

    #[test]
    fn test_switch_tab_toggle() {
        let mut s = state(&[], &[]);
        assert!(matches!(s.curr_tab, Tab::Todos));
        s.switch_tab(TabAction::Toggle);
        assert!(matches!(s.curr_tab, Tab::Dones));
        s.switch_tab(TabAction::Toggle);
        assert!(matches!(s.curr_tab, Tab::Todos));
    }

    #[test]
    fn test_switch_tab_left_right() {
        let mut s = state(&[], &[]);
        s.switch_tab(TabAction::Right);
        assert!(matches!(s.curr_tab, Tab::Dones));
        s.switch_tab(TabAction::Left);
        assert!(matches!(s.curr_tab, Tab::Todos));
    }

    #[test]
    fn test_cursor_move_down_in_todos() {
        let mut s = state(&["a", "b", "c"], &[]);
        move_cursor(&mut s, KeyCode::Down);
        assert_eq!(s.active_list().idx(), 1);
        move_cursor(&mut s, KeyCode::Down);
        assert_eq!(s.active_list().idx(), 2);
    }

    #[test]
    fn test_cursor_move_up_in_todos() {
        let mut s = state(&["a", "b", "c"], &[]);
        set_cursor(&mut s, 2);
        move_cursor(&mut s, KeyCode::Up);
        assert_eq!(s.active_list().idx(), 1);
    }

    #[test]
    fn test_cursor_move_up_at_zero_stays_zero() {
        let mut s = state(&["a", "b"], &[]);
        move_cursor(&mut s, KeyCode::Up);
        assert_eq!(s.active_list().idx(), 0);
    }

    #[test]
    fn test_cursor_move_down_in_dones() {
        let mut s = state(&[], &["x", "y"]);
        s.curr_tab = Tab::Dones;
        move_cursor(&mut s, KeyCode::Down);
        assert_eq!(s.active_list().idx(), 1);
    }

    #[test]
    fn test_delete_removes_from_todos() {
        let mut s = state(&["a", "b", "c"], &[]);
        s.delete();
        assert_eq!(titles(s.todos.items()), ["b", "c"]);
    }

    #[test]
    fn test_delete_removes_from_dones() {
        let mut s = state(&[], &["x", "y"]);
        s.curr_tab = Tab::Dones;
        s.delete();
        assert_eq!(titles(s.dones.items()), ["y"]);
    }

    #[test]
    fn test_delete_empty_list() {
        let mut s = state(&[], &[]);
        s.delete();
        assert!(s.todos.items().is_empty());
    }

    #[test]
    fn test_delete_respects_index() {
        let mut s = state(&["a", "b", "c"], &[]);
        set_cursor(&mut s, 1);
        s.delete();
        assert_eq!(titles(s.todos.items()), ["a", "c"]);
    }

    #[test]
    fn test_move_item_down_swaps_in_todos() {
        let mut s = state(&["a", "b"], &[]);
        s.move_item(KeyCode::Down);
        assert_eq!(titles(s.todos.items()), ["b", "a"]);
        assert_eq!(s.active_list().idx(), 1);
    }

    #[test]
    fn test_move_item_up_swaps_in_todos() {
        let mut s = state(&["a", "b"], &[]);
        set_cursor(&mut s, 1);
        s.move_item(KeyCode::Up);
        assert_eq!(titles(s.todos.items()), ["b", "a"]);
        assert_eq!(s.active_list().idx(), 0);
    }

    #[test]
    fn test_move_item_down_at_bottom_stays() {
        let mut s = state(&["a", "b"], &[]);
        set_cursor(&mut s, 1);
        s.move_item(KeyCode::Down);
        assert_eq!(titles(s.todos.items()), ["a", "b"]);
        assert_eq!(s.active_list().idx(), 1);
    }

    #[test]
    fn test_move_item_up_at_top_stays() {
        let mut s = state(&["a", "b"], &[]);
        s.move_item(KeyCode::Up);
        assert_eq!(titles(s.todos.items()), ["a", "b"]);
        assert_eq!(s.active_list().idx(), 0);
    }

    #[test]
    fn test_move_item_empty_list() {
        let mut s = state(&[], &[]);
        s.move_item(KeyCode::Down);
        assert!(s.todos.items().is_empty());
    }

    #[test]
    fn test_start_insert_above_current() {
        let mut s = state(&["b", "c"], &[]);
        s.start_insert(KeyCode::Up);
        assert_eq!(titles(s.todos.items()), ["", "b", "c"]);
        assert_eq!(s.active_list().idx(), 0);
        assert!(matches!(s.mode, Mode::Insert(InsertMode::New)));
    }

    #[test]
    fn test_start_insert_below_current() {
        let mut s = state(&["a", "c"], &[]);
        s.start_insert(KeyCode::Down);
        assert_eq!(titles(s.todos.items()), ["a", "", "c"]);
        assert_eq!(s.active_list().idx(), 1);
        assert!(matches!(s.mode, Mode::Insert(InsertMode::New)));
    }

    #[test]
    fn test_start_insert_at_end() {
        let mut s = state(&["a"], &[]);
        s.start_insert(KeyCode::Down);
        assert_eq!(titles(s.todos.items()), ["a", ""]);
        assert_eq!(s.active_list().idx(), 1);
    }

    #[test]
    fn test_insert_action_enter_saves() {
        let mut s = state(&["hi"], &[]);
        s.mode = Mode::Insert(InsertMode::New);
        s.insert_action(InsertAction::Enter);
        assert!(matches!(s.mode, Mode::Normal));
    }

    #[test]
    fn test_insert_action_cancel_new_removes_item() {
        let mut s = state(&["a", "b"], &[]);
        s.mode = Mode::Insert(InsertMode::New);
        s.insert_action(InsertAction::Cancel);
        assert_eq!(titles(s.todos.items()), ["b"]);
        assert!(matches!(s.mode, Mode::Normal));
    }

    #[test]
    fn test_insert_action_cancel_edit_restores_snapshot() {
        let mut s = state(&["original"], &[]);
        s.mode = Mode::Insert(InsertMode::Edit("original".into()));
        // Simulate typing in insert mode
        s.todos.items_mut()[0].title_mut().push_str("+edited");
        assert_eq!(titles(s.todos.items()), ["original+edited"]);
        // Cancel should restore
        s.insert_action(InsertAction::Cancel);
        assert_eq!(titles(s.todos.items()), ["original"]);
        assert!(matches!(s.mode, Mode::Normal));
    }

    #[test]
    fn test_insert_action_char_appends() {
        let mut s = state(&["he"], &[]);
        s.mode = Mode::Insert(InsertMode::New);
        s.insert_action(InsertAction::Char('l'));
        s.insert_action(InsertAction::Char('l'));
        s.insert_action(InsertAction::Char('o'));
        assert_eq!(titles(s.todos.items()), ["hello"]);
    }

    #[test]
    fn test_insert_action_delete_char_removes() {
        let mut s = state(&["hello"], &[]);
        s.mode = Mode::Insert(InsertMode::New);
        s.insert_action(InsertAction::DeleteChar);
        assert_eq!(titles(s.todos.items()), ["hell"]);
    }

    #[test]
    fn test_start_edit_sets_edit_mode() {
        let mut s = state(&["editable"], &[]);
        s.start_edit();
        assert!(matches!(s.mode, Mode::Insert(InsertMode::Edit(_))));
    }

    #[test]
    fn test_start_edit_empty_list_does_nothing() {
        let mut s = state(&[], &[]);
        s.start_edit();
        assert!(matches!(s.mode, Mode::Normal));
    }

    #[test]
    fn test_start_edit_captures_snapshot() {
        let mut s = state(&["hello"], &[]);
        s.start_edit();
        if let Mode::Insert(InsertMode::Edit(snap)) = &s.mode {
            assert_eq!(snap, "hello");
        } else {
            panic!("expected Edit mode");
        }
    }

    #[test]
    fn test_show_help_sets_help_mode() {
        let mut s = state(&[], &[]);
        s.show_help();
        assert!(matches!(s.mode, Mode::Help));
    }

    #[test]
    fn test_toggle_show_number() {
        let mut s = state(&[], &[]);
        assert!(!s.show_number);
        s.toggle_show_number();
        assert!(s.show_number);
        s.toggle_show_number();
        assert!(!s.show_number);
    }

    #[test]
    fn test_handle_help_action_exits_with_q() {
        let mut s = state(&[], &[]);
        s.mode = Mode::Help;
        s.handle_help_action(&Action::SaveQuit);
        assert!(matches!(s.mode, Mode::Normal));
    }

    #[test]
    fn test_handle_help_action_exits_with_big_q() {
        let mut s = state(&[], &[]);
        s.mode = Mode::Help;
        s.handle_help_action(&Action::NoSaveQuit);
        assert!(matches!(s.mode, Mode::Normal));
    }

    #[test]
    fn test_handle_help_action_ignores_other() {
        let mut s = state(&[], &[]);
        s.mode = Mode::Help;
        s.handle_help_action(&Action::Enter);
        assert!(matches!(s.mode, Mode::Help));
    }

    #[test]
    fn test_get_current_buffer_returns_selected_item() {
        let s = state(&["first", "second"], &[]);
        assert_eq!(s.get_current_buffer(), Some("first"));
    }

    #[test]
    fn test_get_current_buffer_out_of_bounds() {
        let mut s = state(&[], &[]);
        s.todos.set_idx(0);
        assert!(s.get_current_buffer().is_none());
    }

    #[test]
    fn test_goto_list_pos_sets_index() {
        let mut s = state(&["a", "b", "c"], &[]);
        s.goto_list_pos(2);
        assert_eq!(s.active_list().idx(), 2);
    }

    #[test]
    fn test_goto_end_sets_max() {
        let mut s = state(&["a", "b", "c"], &[]);
        s.goto_list_pos(usize::MAX);
        assert_eq!(s.active_list().idx(), usize::MAX);
    }

    #[test]
    fn test_goto_list_pos_in_dones_tab() {
        let mut s = state(&[], &["x", "y", "z"]);
        s.curr_tab = Tab::Dones;
        s.goto_list_pos(1);
        assert_eq!(s.active_list().idx(), 1);
    }

    #[test]
    fn test_clamp_indexes_brings_out_of_bounds_down() {
        let mut s = state(&["a", "b"], &[]);
        s.todos.set_idx(5);
        s.clamp_indexes();
        assert_eq!(s.active_list().idx(), 1);
    }

    #[test]
    fn test_clamp_indexes_empty_list_sets_zero() {
        let mut s = state(&[], &[]);
        s.todos.set_idx(0);
        s.clamp_indexes();
        assert_eq!(s.active_list().idx(), 0);
    }

    #[test]
    fn test_clamp_indexes_dones() {
        let mut s = state(&[], &["x"]);
        s.curr_tab = Tab::Dones;
        s.dones.set_idx(10);
        s.clamp_indexes();
        assert_eq!(s.active_list().idx(), 0);
    }

    #[test]
    fn test_clamp_indexes_valid_index_unchanged() {
        let mut s = state(&["a", "b", "c"], &[]);
        s.todos.set_idx(1);
        s.clamp_indexes();
        assert_eq!(s.active_list().idx(), 1);
    }

    fn todo_file(dir: &Path, contents: &str) -> PathBuf {
        let path = dir.join("TODO");
        std::fs::write(&path, contents).unwrap();
        path
    }

    fn assert_load_save(
        contents: &str,
        expected_todos: &[&str],
        expected_dones: &[&str],
        expected_saved: &str,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let path = todo_file(dir.path(), contents);
        let app = App::new(&path).unwrap();
        assert_eq!(titles(app.curr_state.todos.items()), expected_todos);
        assert_eq!(titles(app.curr_state.dones.items()), expected_dones);
        assert!(app.curr_state.todos.items().iter().all(|item| !item.done()));
        assert!(app.curr_state.dones.items().iter().all(Item::done));
        app.save().unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), expected_saved);
    }

    #[test]
    fn test_flat_save_is_byte_identical_for_canonical_order() {
        let contents = "TODO: first\nTODO: second\nDONE: third\nDONE: fourth\n";
        assert_load_save(
            contents,
            &["first", "second"],
            &["third", "fourth"],
            contents,
        );
    }

    #[test]
    fn test_flat_load_accepts_mixed_order_and_save_groups() {
        assert_load_save(
            "DONE: a\nTODO: b\nDONE: c\n",
            &["b"],
            &["a", "c"],
            "TODO: b\nDONE: a\nDONE: c\n",
        );
    }

    #[test]
    fn test_flat_save_empty_title() {
        assert_load_save("TODO: \nDONE: \n", &[""], &[""], "TODO: \nDONE: \n");
    }

    #[test]
    fn test_flat_save_empty_file() {
        assert_load_save("", &[], &[], "");
    }

    #[test]
    fn test_flat_load_starts_with_zero_indices() {
        let dir = tempfile::tempdir().unwrap();
        let path = todo_file(dir.path(), "TODO: a\nTODO: b\nDONE: x\n");
        let s = App::new(&path).unwrap().curr_state;
        assert_eq!(s.active_list().idx(), 0);
        assert_eq!(s.todos.idx(), 0);
        assert_eq!(s.dones.idx(), 0);
    }

    #[test]
    fn test_flat_load_missing_file_does_not_create_on_save() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("TODO");
        let app = App::new(&path).unwrap();
        app.save().unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn test_flat_load_malformed_line_errors() {
        let dir = tempfile::tempdir().unwrap();
        let path = todo_file(dir.path(), "TODO: ok\nnot a todo line\n");
        let Err(err) = App::new(&path) else {
            panic!("expected malformed line error");
        };
        assert!(err.to_string().contains("Malformed line"));
    }

    fn unfolded(items: Vec<Item>) -> List {
        let mut list = List::new(items);
        if list.folded() {
            list.toggle_fold();
        }
        list
    }

    fn todo(title: &str, children: Vec<Item>) -> Item {
        Item::new(title.into(), unfolded(children), false)
    }

    fn done(title: &str, children: Vec<Item>) -> Item {
        Item::new(title.into(), unfolded(children), true)
    }

    fn assert_tree_eq(actual: &List, expected: &List) {
        assert_eq!(actual.items().len(), expected.items().len());
        for (actual, expected) in actual.items().iter().zip(expected.items()) {
            assert_eq!(actual.title(), expected.title());
            assert_eq!(actual.done(), expected.done());
            assert_tree_eq(actual.children(), expected.children());
        }
    }

    fn assert_list_eq(actual: &List, expected: &List) {
        assert_eq!(actual.idx(), expected.idx());
        assert_tree_eq(actual, expected);
    }

    fn assert_nested_load_save(
        contents: &str,
        expected_todos: Vec<Item>,
        expected_dones: Vec<Item>,
        expected_saved: &str,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let path = todo_file(dir.path(), contents);
        let app = App::new(&path).unwrap();
        assert_list_eq(&app.curr_state.todos, &unfolded(expected_todos));
        assert_list_eq(&app.curr_state.dones, &unfolded(expected_dones));
        app.save().unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), expected_saved);
    }

    #[test]
    fn test_nested_spec_valid_example_normalizes_indentation() {
        let contents = "\
TODO: FOO
>TODO: BAR
>>>DONE: BAZ
>>>>>>DONE: BATZ
>TODO: BAT
TODO: ----
DONE: HEY
";
        let expected_saved = "\
TODO: FOO
>TODO: BAR
>>DONE: BAZ
>>>DONE: BATZ
>TODO: BAT
TODO: ----
DONE: HEY
";
        let expected_todos = vec![
            todo(
                "FOO",
                vec![
                    todo("BAR", vec![done("BAZ", vec![done("BATZ", vec![])])]),
                    todo("BAT", vec![]),
                ],
            ),
            todo("----", vec![]),
        ];
        let expected_dones = vec![done("HEY", vec![])];

        assert_nested_load_save(
            contents,
            expected_todos.clone(),
            expected_dones.clone(),
            expected_saved,
        );
        // Canonical output reloads to the same tree and saves identically.
        assert_nested_load_save(
            expected_saved,
            expected_todos,
            expected_dones,
            expected_saved,
        );
    }

    #[test]
    fn test_nested_spec_invalid_example_errors() {
        let contents = "\
TODO: FOO
>TODO: BAR
>>>DONE: BAZ
>>DONE: BAT
TODO: ----
DONE: ----
";
        let dir = tempfile::tempdir().unwrap();
        let path = todo_file(dir.path(), contents);
        let Err(err) = App::new(&path) else {
            panic!("expected malformed line error");
        };
        assert!(err.to_string().contains("Malformed line"));
    }

    #[test]
    fn test_nested_done_child_under_todo_parent() {
        let contents = "\
TODO: parent
>DONE: sub done
>TODO: sub todo
";
        assert_nested_load_save(
            contents,
            vec![todo(
                "parent",
                vec![done("sub done", vec![]), todo("sub todo", vec![])],
            )],
            vec![],
            contents,
        );
    }

    #[test]
    fn test_nested_children_under_done_root() {
        let contents = "\
DONE: root
>TODO: sub
>>DONE: leaf
";
        assert_nested_load_save(
            contents,
            vec![],
            vec![done("root", vec![todo("sub", vec![done("leaf", vec![])])])],
            contents,
        );
    }

    #[test]
    fn test_nested_mixed_root_order_groups_on_save() {
        let expected_saved = "\
TODO: B
>TODO: b1
DONE: A
>TODO: a1
";
        assert_nested_load_save(
            "DONE: A\n>TODO: a1\nTODO: B\n>TODO: b1\n",
            vec![todo("B", vec![todo("b1", vec![])])],
            vec![done("A", vec![todo("a1", vec![])])],
            expected_saved,
        );
    }

    #[test]
    fn test_nested_malformed_lines_error() {
        for contents in [
            ">TODO: orphan\n",
            "TODO: foo\n >TODO: space\n",
            "TODO: foo\n>\tTODO: tab\n",
            "TODO: foo\n>NOTATODO: bad\n",
            "TODO: foo\n>TODO: a\n>>>TODO: b\n>>TODO: c\n",
        ] {
            let dir = tempfile::tempdir().unwrap();
            let path = todo_file(dir.path(), contents);
            let Err(err) = App::new(&path) else {
                panic!("expected malformed line error for {contents:?}");
            };
            assert!(
                err.to_string().contains("Malformed line"),
                "unexpected error for {contents:?}: {err}"
            );
        }
    }

    fn nested_state() -> AppState {
        AppState {
            todos: unfolded(vec![
                todo(
                    "A",
                    vec![todo("A1", vec![todo("A1a", vec![])]), todo("A2", vec![])],
                ),
                todo("B", vec![]),
            ]),
            dones: unfolded(vec![done("X", vec![])]),
            curr_tab: Tab::Todos,
            show_number: false,
            mode: Mode::Normal,
        }
    }

    #[test]
    fn test_nested_cursor_walks_depth_first() {
        let mut s = nested_state();
        assert_eq!(AppState::row_count(&s.todos), 5);
        let expected = ["A", "A1", "A1a", "A2", "B"];
        for (row, title) in expected.iter().enumerate() {
            assert_eq!(s.active_list().idx(), row);
            assert_eq!(s.selected().map(Item::title), Some(*title));
            assert_eq!(s.get_current_buffer(), Some(*title));
            move_cursor(&mut s, KeyCode::Down);
        }
        assert_eq!(s.active_list().idx(), 4);
        for (row, title) in expected.iter().enumerate().rev() {
            assert_eq!(s.active_list().idx(), row);
            assert_eq!(s.selected().map(Item::title), Some(*title));
            move_cursor(&mut s, KeyCode::Up);
        }
        assert_eq!(s.active_list().idx(), 0);
    }

    #[test]
    fn test_nested_cursor_syncs_level_indices() {
        let mut s = nested_state();
        set_cursor(&mut s, 3);
        assert_eq!(s.active_list().idx(), 3);
        assert_eq!(s.selected().map(Item::title), Some("A2"));
        assert_eq!(s.todos.idx(), 3); // root idx is the depth-first cursor
        assert_eq!(s.todos.items()[0].children().idx(), 1);
        assert_eq!(s.todos.items()[0].children().items()[1].children().idx(), 0);
    }

    #[test]
    fn test_nested_selected_mut_edits_child() {
        let mut s = nested_state();
        set_cursor(&mut s, 2);
        s.selected_mut().unwrap().set_title("A1a!".into());
        assert_eq!(s.get_current_buffer(), Some("A1a!"));
        s.insert_action(InsertAction::Char('?'));
        assert_eq!(s.get_current_buffer(), Some("A1a!?"));
        s.insert_action(InsertAction::DeleteChar);
        assert_eq!(s.get_current_buffer(), Some("A1a!"));
    }

    #[test]
    fn test_nested_cursor_clamps_and_switches_tab() {
        let mut s = nested_state();
        set_cursor(&mut s, usize::MAX);
        assert_eq!(s.active_list().idx(), 4);
        assert_eq!(s.selected().map(Item::title), Some("B"));
        s.switch_tab(TabAction::Toggle);
        s.clamp_indexes();
        assert_eq!(s.active_list().idx(), 0);
        assert_eq!(s.selected().map(Item::title), Some("X"));
    }

    #[test]
    fn test_tabs_keep_independent_cursors() {
        let mut s = state(&["a", "b", "c"], &["x", "y"]);
        move_cursor(&mut s, KeyCode::Down);
        move_cursor(&mut s, KeyCode::Down);
        assert_eq!(s.todos.idx(), 2);
        assert_eq!(s.dones.idx(), 0);

        s.switch_tab(TabAction::Toggle);
        move_cursor(&mut s, KeyCode::Down);
        assert_eq!(s.todos.idx(), 2);
        assert_eq!(s.dones.idx(), 1);
        assert_eq!(s.selected().map(Item::title), Some("y"));

        s.switch_tab(TabAction::Toggle);
        assert_eq!(s.active_list().idx(), 2);
        assert_eq!(s.selected().map(Item::title), Some("c"));
    }

    fn nested_tree() -> List {
        unfolded(vec![
            todo(
                "A",
                vec![todo("A1", vec![todo("A1a", vec![])]), todo("A2", vec![])],
            ),
            todo("B", vec![todo("B1", vec![])]),
        ])
    }

    #[test]
    fn test_indent_under_previous_sibling_keeps_row() {
        let mut s = nested_state();
        s.todos = nested_tree();
        set_cursor(&mut s, 4);
        assert_eq!(s.selected().map(Item::title), Some("B"));
        assert!(s.indent());
        s.clamp_indexes();
        assert_eq!(s.active_list().idx(), 4);
        assert_eq!(s.selected().map(Item::title), Some("B"));
        assert_tree_eq(
            &s.todos,
            &unfolded(vec![todo(
                "A",
                vec![
                    todo("A1", vec![todo("A1a", vec![])]),
                    todo("A2", vec![]),
                    todo("B", vec![todo("B1", vec![])]),
                ],
            )]),
        );
    }

    #[test]
    fn test_indent_nested_item_under_previous_sibling() {
        let mut s = nested_state();
        s.todos = nested_tree();
        set_cursor(&mut s, 3);
        assert_eq!(s.selected().map(Item::title), Some("A2"));
        assert!(s.indent());
        s.clamp_indexes();
        assert_eq!(s.active_list().idx(), 3);
        assert_eq!(s.selected().map(Item::title), Some("A2"));
        assert_tree_eq(
            &s.todos,
            &unfolded(vec![
                todo(
                    "A",
                    vec![todo("A1", vec![todo("A1a", vec![]), todo("A2", vec![])])],
                ),
                todo("B", vec![todo("B1", vec![])]),
            ]),
        );
    }

    #[test]
    fn test_indent_first_sibling_is_noop() {
        let mut s = nested_state();
        s.todos = nested_tree();
        for row in [0, 2] {
            set_cursor(&mut s, row);
            let before = s.todos.clone();
            assert!(!s.indent());
            assert_tree_eq(&s.todos, &before);
        }
    }

    #[test]
    fn test_dedent_moves_item_after_parent() {
        let mut s = nested_state();
        s.todos = nested_tree();
        set_cursor(&mut s, 3);
        assert_eq!(s.selected().map(Item::title), Some("A2"));
        assert!(s.dedent());
        s.clamp_indexes();
        assert_eq!(s.active_list().idx(), 3);
        assert_eq!(s.selected().map(Item::title), Some("A2"));
        assert_tree_eq(
            &s.todos,
            &unfolded(vec![
                todo("A", vec![todo("A1", vec![todo("A1a", vec![])])]),
                todo("A2", vec![]),
                todo("B", vec![todo("B1", vec![])]),
            ]),
        );
    }

    #[test]
    fn test_dedent_past_trailing_siblings_updates_cursor() {
        let mut s = nested_state();
        s.todos = unfolded(vec![
            todo(
                "A",
                vec![todo("A1", vec![]), todo("B", vec![]), todo("A2", vec![])],
            ),
            todo("C", vec![]),
        ]);
        set_cursor(&mut s, 2);
        assert_eq!(s.selected().map(Item::title), Some("B"));
        assert!(s.dedent());
        s.clamp_indexes();
        assert_eq!(s.active_list().idx(), 3);
        assert_eq!(s.selected().map(Item::title), Some("B"));
        assert_tree_eq(
            &s.todos,
            &unfolded(vec![
                todo("A", vec![todo("A1", vec![]), todo("A2", vec![])]),
                todo("B", vec![]),
                todo("C", vec![]),
            ]),
        );
    }

    #[test]
    fn test_dedent_deep_child() {
        let mut s = nested_state();
        s.todos = nested_tree();
        set_cursor(&mut s, 2);
        assert_eq!(s.selected().map(Item::title), Some("A1a"));
        assert!(s.dedent());
        s.clamp_indexes();
        assert_eq!(s.active_list().idx(), 2);
        assert_eq!(s.selected().map(Item::title), Some("A1a"));
        assert_tree_eq(
            &s.todos,
            &unfolded(vec![
                todo(
                    "A",
                    vec![todo("A1", vec![]), todo("A1a", vec![]), todo("A2", vec![])],
                ),
                todo("B", vec![todo("B1", vec![])]),
            ]),
        );
    }

    #[test]
    fn test_dedent_root_item_is_noop() {
        let mut s = nested_state();
        s.todos = nested_tree();
        let before = s.todos.clone();
        assert!(!s.dedent());
        assert_tree_eq(&s.todos, &before);
    }

    #[test]
    fn test_indent_dedent_undo_redo() {
        let mut app = App {
            file_path: PathBuf::new(),
            curr_state: nested_state(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            fullscreen: false,
        };
        app.curr_state.todos = nested_tree();
        set_cursor(&mut app.curr_state, 4);

        assert!(app.execute_action(Action::Indent).is_ok());
        app.curr_state.clamp_indexes();
        assert_eq!(app.undo_stack.len(), 1);
        assert_eq!(app.curr_state.selected().map(Item::title), Some("B"));

        assert!(app.execute_action(Action::Undo).is_ok());
        assert_eq!(app.undo_stack.len(), 0);
        assert_eq!(app.redo_stack.len(), 1);
        assert_tree_eq(&app.curr_state.todos, &nested_tree());

        assert!(app.execute_action(Action::Redo).is_ok());
        assert_eq!(app.undo_stack.len(), 1);
        assert_eq!(app.curr_state.selected().map(Item::title), Some("B"));

        // No-op indents do not push an undo snapshot.
        set_cursor(&mut app.curr_state, 0);
        assert!(app.execute_action(Action::Indent).is_ok());
        assert_eq!(app.undo_stack.len(), 1);
    }

    #[test]
    fn test_indent_dedent_in_dones_tab() {
        let mut s = nested_state();
        s.curr_tab = Tab::Dones;
        s.dones = unfolded(vec![done("X", vec![done("X1", vec![])]), done("Y", vec![])]);
        set_cursor(&mut s, 2);
        assert_eq!(s.selected().map(Item::title), Some("Y"));
        assert!(s.indent());
        s.clamp_indexes();
        assert_eq!(s.active_list().idx(), 2);
        assert!(s.dones.items().iter().all(Item::done));
        assert_eq!(s.todos.idx(), 0);

        assert!(s.dedent());
        s.clamp_indexes();
        assert_eq!(s.active_list().idx(), 2);
        assert_eq!(s.selected().map(Item::title), Some("Y"));
        assert_tree_eq(
            &s.dones,
            &unfolded(vec![done("X", vec![done("X1", vec![])]), done("Y", vec![])]),
        );
    }

    #[test]
    fn test_enter_on_child_toggles_in_place() {
        let mut s = nested_state();
        s.dones = List::default();
        s.todos = nested_tree();
        set_cursor(&mut s, 3);
        assert_eq!(s.selected().map(Item::title), Some("A2"));
        s.enter_press();
        s.clamp_indexes();
        assert_eq!(s.active_list().idx(), 3);
        assert_eq!(s.selected().map(Item::title), Some("A2"));
        assert!(s.selected().unwrap().done());
        assert_tree_eq(
            &s.todos,
            &unfolded(vec![
                todo(
                    "A",
                    vec![todo("A1", vec![todo("A1a", vec![])]), done("A2", vec![])],
                ),
                todo("B", vec![todo("B1", vec![])]),
            ]),
        );
        assert!(s.dones.items().is_empty());
    }

    #[test]
    fn test_enter_on_last_child_bubbles_and_moves_root() {
        let mut s = nested_state();
        s.dones = List::default();
        s.todos = unfolded(vec![
            todo("A", vec![done("A1", vec![]), todo("A2", vec![])]),
            todo("B", vec![]),
        ]);
        set_cursor(&mut s, 2);
        assert_eq!(s.selected().map(Item::title), Some("A2"));
        s.enter_press();
        s.clamp_indexes();
        assert_tree_eq(&s.todos, &unfolded(vec![todo("B", vec![])]));
        assert_tree_eq(
            &s.dones,
            &unfolded(vec![done(
                "A",
                vec![done("A1", vec![]), done("A2", vec![])],
            )]),
        );
        assert_eq!(s.todos.idx(), 0);
        assert_eq!(s.selected().map(Item::title), Some("B"));
    }

    #[test]
    fn test_enter_on_deep_child_bubbles_only_when_all_siblings_done() {
        let mut s = nested_state();
        s.dones = List::default();
        s.todos = unfolded(vec![todo(
            "A",
            vec![
                todo("A1", vec![done("A1a", vec![]), todo("A1b", vec![])]),
                done("A2", vec![]),
            ],
        )]);
        set_cursor(&mut s, 3);
        assert_eq!(s.selected().map(Item::title), Some("A1b"));
        s.enter_press();
        s.clamp_indexes();
        assert!(s.todos.items().is_empty());
        assert_tree_eq(
            &s.dones,
            &unfolded(vec![done(
                "A",
                vec![
                    done("A1", vec![done("A1a", vec![]), done("A1b", vec![])]),
                    done("A2", vec![]),
                ],
            )]),
        );
    }

    #[test]
    fn test_enter_on_root_with_children_moves_whole_subtree() {
        let mut s = nested_state();
        s.dones = List::default();
        s.todos = nested_tree();
        set_cursor(&mut s, 0);
        s.enter_press();
        s.clamp_indexes();
        assert_tree_eq(
            &s.todos,
            &unfolded(vec![todo("B", vec![todo("B1", vec![])])]),
        );
        assert_tree_eq(
            &s.dones,
            &unfolded(vec![done(
                "A",
                vec![done("A1", vec![done("A1a", vec![])]), done("A2", vec![])],
            )]),
        );
        assert_eq!(s.todos.idx(), 0);
        assert_eq!(s.selected().map(Item::title), Some("B"));

        s.curr_tab = Tab::Dones;
        s.dones.set_idx(0);
        s.enter_press();
        s.clamp_indexes();
        assert_tree_eq(
            &s.todos,
            &unfolded(vec![
                todo("B", vec![todo("B1", vec![])]),
                todo(
                    "A",
                    vec![todo("A1", vec![todo("A1a", vec![])]), todo("A2", vec![])],
                ),
            ]),
        );
        assert!(s.dones.items().is_empty());
    }

    #[test]
    fn test_enter_uncheck_child_in_dones_moves_root_to_todos() {
        let mut s = nested_state();
        s.dones = List::default();
        s.todos = List::default();
        s.curr_tab = Tab::Dones;
        s.dones = unfolded(vec![done(
            "X",
            vec![done("X1", vec![]), done("X2", vec![])],
        )]);
        set_cursor(&mut s, 1);
        assert_eq!(s.selected().map(Item::title), Some("X1"));
        s.enter_press();
        s.clamp_indexes();
        assert_tree_eq(
            &s.todos,
            &unfolded(vec![todo(
                "X",
                vec![todo("X1", vec![]), done("X2", vec![])],
            )]),
        );
        assert!(s.dones.items().is_empty());
        assert_eq!(s.todos.idx(), 0);
        s.switch_tab(TabAction::Toggle);
        assert_eq!(s.selected().map(Item::title), Some("X"));
    }

    #[test]
    fn test_enter_uncheck_done_child_in_todos_leaves_root_in_todos() {
        let mut s = nested_state();
        s.dones = List::default();
        s.todos = unfolded(vec![todo(
            "A",
            vec![done("A1", vec![]), todo("A2", vec![])],
        )]);
        set_cursor(&mut s, 1);
        s.enter_press();
        s.clamp_indexes();
        assert_tree_eq(
            &s.todos,
            &unfolded(vec![todo(
                "A",
                vec![todo("A1", vec![]), todo("A2", vec![])],
            )]),
        );
        assert!(s.dones.items().is_empty());
    }

    #[test]
    fn test_nested_delete_removes_subtree() {
        let mut s = nested_state();
        s.todos = nested_tree();
        set_cursor(&mut s, 1);
        assert_eq!(s.selected().map(Item::title), Some("A1"));
        s.delete();
        s.clamp_indexes();
        assert_eq!(s.active_list().idx(), 1);
        assert_eq!(s.selected().map(Item::title), Some("A2"));
        assert_tree_eq(
            &s.todos,
            &unfolded(vec![
                todo("A", vec![todo("A2", vec![])]),
                todo("B", vec![todo("B1", vec![])]),
            ]),
        );
    }

    #[test]
    fn test_nested_move_item_stays_in_sibling_list() {
        let mut s = nested_state();
        s.todos = nested_tree();
        set_cursor(&mut s, 1);
        assert_eq!(s.selected().map(Item::title), Some("A1"));
        s.move_item(KeyCode::Down);
        s.clamp_indexes();
        assert_eq!(s.active_list().idx(), 2);
        assert_eq!(s.selected().map(Item::title), Some("A1"));
        assert_tree_eq(
            &s.todos,
            &unfolded(vec![
                todo(
                    "A",
                    vec![todo("A2", vec![]), todo("A1", vec![todo("A1a", vec![])])],
                ),
                todo("B", vec![todo("B1", vec![])]),
            ]),
        );
        s.move_item(KeyCode::Up);
        s.clamp_indexes();
        assert_eq!(s.active_list().idx(), 1);
        assert_eq!(s.selected().map(Item::title), Some("A1"));
        assert_tree_eq(&s.todos, &nested_tree());
    }

    #[test]
    fn test_nested_move_item_shifts_cursor_by_subtree_size() {
        let mut s = nested_state();
        s.todos = unfolded(vec![todo(
            "A",
            vec![
                todo("A1", vec![todo("A1a", vec![])]),
                todo("A2", vec![todo("A2a", vec![])]),
                todo("A3", vec![]),
            ],
        )]);
        set_cursor(&mut s, 1);
        s.move_item(KeyCode::Down);
        s.clamp_indexes();
        assert_eq!(s.active_list().idx(), 3);
        assert_eq!(s.selected().map(Item::title), Some("A1"));
        s.move_item(KeyCode::Up);
        s.clamp_indexes();
        assert_eq!(s.active_list().idx(), 1);
        assert_eq!(s.selected().map(Item::title), Some("A1"));
    }

    #[test]
    fn test_nested_move_item_at_sibling_boundary_is_noop() {
        let mut s = nested_state();
        s.todos = nested_tree();
        let before = s.todos.clone();
        set_cursor(&mut s, 2);
        assert_eq!(s.selected().map(Item::title), Some("A1a"));
        s.move_item(KeyCode::Up);
        assert_tree_eq(&s.todos, &before);
        set_cursor(&mut s, 5);
        assert_eq!(s.selected().map(Item::title), Some("B1"));
        s.move_item(KeyCode::Down);
        assert_tree_eq(&s.todos, &before);
    }

    #[test]
    fn test_nested_insert_above_and_below() {
        let mut s = nested_state();
        s.todos = nested_tree();
        set_cursor(&mut s, 3);
        assert_eq!(s.selected().map(Item::title), Some("A2"));

        s.start_insert(KeyCode::Up);
        assert_eq!(s.active_list().idx(), 3);
        s.insert_action(InsertAction::Char('N'));
        s.insert_action(InsertAction::Enter);
        assert_eq!(s.selected().map(Item::title), Some("N"));
        assert!(!s.selected().unwrap().done());

        move_cursor(&mut s, KeyCode::Down);
        assert_eq!(s.selected().map(Item::title), Some("A2"));
        s.start_insert(KeyCode::Down);
        assert_eq!(s.active_list().idx(), 5);
        s.insert_action(InsertAction::Char('M'));
        s.insert_action(InsertAction::Enter);
        s.clamp_indexes();
        assert_eq!(s.active_list().idx(), 5);
        assert_eq!(s.selected().map(Item::title), Some("M"));
        assert_tree_eq(
            &s.todos,
            &unfolded(vec![
                todo(
                    "A",
                    vec![
                        todo("A1", vec![todo("A1a", vec![])]),
                        todo("N", vec![]),
                        todo("A2", vec![]),
                        todo("M", vec![]),
                    ],
                ),
                todo("B", vec![todo("B1", vec![])]),
            ]),
        );
    }

    #[test]
    fn test_nested_insert_cancel_removes_new_item() {
        let mut s = nested_state();
        s.todos = nested_tree();
        set_cursor(&mut s, 2);
        assert_eq!(s.selected().map(Item::title), Some("A1a"));
        s.start_insert(KeyCode::Down);
        s.insert_action(InsertAction::Cancel);
        s.clamp_indexes();
        assert_eq!(s.active_list().idx(), 3);
        assert_eq!(s.selected().map(Item::title), Some("A2"));
        assert_tree_eq(&s.todos, &nested_tree());
    }

    #[test]
    fn test_indent_dedent_keybinds() {
        use crossterm::event::KeyModifiers;
        assert!(matches!(
            Action::try_from(crossterm::event::KeyEvent::new(
                KeyCode::Char('>'),
                KeyModifiers::SHIFT
            )),
            Ok(Action::Indent)
        ));
        assert!(matches!(
            Action::try_from(crossterm::event::KeyEvent::new(
                KeyCode::Char('<'),
                KeyModifiers::SHIFT
            )),
            Ok(Action::Dedent)
        ));
    }
}
