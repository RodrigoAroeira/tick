use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

#[derive(Clone, Copy)]
pub enum TabAction {
    Toggle,
    Left,
    Right,
}

#[derive(Clone, Copy)]
pub enum Direction {
    Up,
    Down,
}

#[derive(Clone, Copy)]
pub enum Action {
    Enter,
    SwitchTab(TabAction),
    Insert(Direction),
    Edit,
    MoveCursor(Direction),
    MoveItem(Direction),
    GotoBegin,
    GotoEnd,
    Delete,
    Save,
    SaveQuit,
    NoSaveQuit,
    ShowHelp,
    ShowNumber,
    Undo,
    Redo,
    ToggleFullscreen,
    Indent,
    Dedent,
    Fold,
}

#[derive(Clone, Copy)]
enum ModRule {
    Any,
    Exact(KeyModifiers),
    WithoutShift,
}

impl ModRule {
    fn matches(self, mods: KeyModifiers) -> bool {
        match self {
            Self::Any => true,
            Self::Exact(expected) => mods == expected,
            Self::WithoutShift => !mods.contains(KeyModifiers::SHIFT),
        }
    }
}

#[derive(Clone, Copy)]
enum HelpSection {
    Actions(&'static str),
    Movement(&'static str),
    LeavingHelp(&'static str),
}

impl HelpSection {
    const fn title(self) -> &'static str {
        match self {
            Self::Actions(_) => "ACTIONS",
            Self::Movement(_) => "MOVEMENT",
            Self::LeavingHelp(_) => "LEAVING HELP",
        }
    }

    const fn description(self) -> &'static str {
        match self {
            Self::Actions(desc) | Self::Movement(desc) | Self::LeavingHelp(desc) => desc,
        }
    }
}

#[derive(Clone, Copy)]
struct KeyBinding {
    code: KeyCode,
    mods: ModRule,
    label: &'static str,
}

impl KeyBinding {
    const fn new(code: KeyCode, mods: ModRule, label: &'static str) -> Self {
        KeyBinding { code, mods, label }
    }
}

struct ActionBinding {
    sections: &'static [HelpSection],
    keys: &'static [KeyBinding],
}

// This bind only exists because creating &'static [T] slices on the spot isn't allowed for some
// reason
macro_rules! bind {
    (
        sections: [$($sec:expr),+ $(,)?],
        keys: [$($key:expr),+ $(,)?] $(,)?
    ) => {{
        const SECTIONS: &[HelpSection] = &[$($sec),+];
        const KEYS: &[KeyBinding] = &[$($key),+];
        ActionBinding {
            sections: SECTIONS,
            keys: KEYS,
        }
    }};
}

impl Action {
    const fn binding(&self) -> ActionBinding {
        match self {
            Self::Enter => bind!(
                sections: [HelpSection::Actions("Toggle completion / move between tabs")],
                keys: [KeyBinding::new(KeyCode::Enter, ModRule::Any, "Enter")],
            ),
            Self::ShowHelp => bind!(
                sections: [HelpSection::Actions("Show this screen")],
                keys: [KeyBinding::new(KeyCode::F(1), ModRule::Any, "F1")],
            ),
            Self::ShowNumber => bind!(
                sections: [HelpSection::Actions("Toggle item numbers")],
                keys: [KeyBinding::new(KeyCode::Char('n'), ModRule::Any, "n")],
            ),
            Self::ToggleFullscreen => bind!(
                sections: [HelpSection::Actions("Toggle fullscreen")],
                keys: [KeyBinding::new(KeyCode::Char('f'), ModRule::Any, "f")],
            ),
            Self::Save => bind!(
                sections: [HelpSection::Actions("Save")],
                keys: [KeyBinding::new(KeyCode::Char('s'), ModRule::Any, "s")],
            ),
            Self::Fold => bind!(
                sections: [HelpSection::Actions("Toggle fold")],
                keys: [KeyBinding::new(KeyCode::Char('z'), ModRule::Any, "z")],
            ),
            Self::Insert(Direction::Up) => bind!(
                sections: [HelpSection::Actions("Insert item above")],
                keys: [KeyBinding::new(KeyCode::Char('i'), ModRule::Any, "i")],
            ),
            Self::Insert(Direction::Down) => bind!(
                sections: [HelpSection::Actions("Insert item below")],
                keys: [KeyBinding::new(KeyCode::Char('o'), ModRule::Any, "o")],
            ),
            Self::Edit => bind!(
                sections: [HelpSection::Actions("Edit item under cursor")],
                keys: [KeyBinding::new(KeyCode::Char('e'), ModRule::Any, "e")],
            ),
            Self::Indent => bind!(
                sections: [HelpSection::Actions("Indent item")],
                keys: [KeyBinding::new(KeyCode::Char('>'), ModRule::Any, ">")],
            ),
            Self::Dedent => bind!(
                sections: [HelpSection::Actions("Dedent item")],
                keys: [KeyBinding::new(KeyCode::Char('<'), ModRule::Any, "<")],
            ),
            Self::Delete => bind!(
                sections: [HelpSection::Actions("Delete item")],
                keys: [KeyBinding::new(KeyCode::Char('d'), ModRule::Any, "d")],
            ),
            Self::SaveQuit => bind!(
                sections: [
                    HelpSection::Actions("Save and quit"),
                    HelpSection::LeavingHelp("Save and quit help screen"),
                ],
                keys: [KeyBinding::new(KeyCode::Char('q'), ModRule::Any, "q")],
            ),
            Self::NoSaveQuit => bind!(
                sections: [
                    HelpSection::Actions("Quit without saving"),
                    HelpSection::LeavingHelp("Quit help screen without saving"),
                ],
                keys: [
                    KeyBinding::new(KeyCode::Char('Q'), ModRule::Any, "Q"),
                    KeyBinding::new(
                        KeyCode::Char('c'),
                        ModRule::Exact(KeyModifiers::CONTROL),
                        "Ctrl+c",
                    ),
                ],
            ),
            Self::Undo => bind!(
                sections: [HelpSection::Actions("Undo")],
                keys: [KeyBinding::new(KeyCode::Char('u'), ModRule::Any, "u")],
            ),
            Self::Redo => bind!(
                sections: [HelpSection::Actions("Redo")],
                keys: [KeyBinding::new(
                    KeyCode::Char('r'),
                    ModRule::Exact(KeyModifiers::CONTROL),
                    "Ctrl+r",
                )],
            ),
            Self::SwitchTab(TabAction::Toggle) => bind!(
                sections: [HelpSection::Movement("Toggle between tabs")],
                keys: [KeyBinding::new(KeyCode::Tab, ModRule::Any, "Tab")],
            ),
            Self::SwitchTab(TabAction::Left) => bind!(
                sections: [HelpSection::Movement("Switch to TODO tab")],
                keys: [
                    KeyBinding::new(KeyCode::Char('h'), ModRule::Any, "h"),
                    KeyBinding::new(KeyCode::Left, ModRule::WithoutShift, "Left"),
                ],
            ),
            Self::SwitchTab(TabAction::Right) => bind!(
                sections: [HelpSection::Movement("Switch to DONE tab")],
                keys: [
                    KeyBinding::new(KeyCode::Char('l'), ModRule::Any, "l"),
                    KeyBinding::new(KeyCode::Right, ModRule::WithoutShift, "Right"),
                ],
            ),
            Self::MoveCursor(Direction::Up) => bind!(
                sections: [HelpSection::Movement("Move cursor up")],
                keys: [
                    KeyBinding::new(KeyCode::Char('k'), ModRule::Any, "k"),
                    KeyBinding::new(KeyCode::Up, ModRule::WithoutShift, "Up"),
                ],
            ),
            Self::MoveCursor(Direction::Down) => bind!(
                sections: [HelpSection::Movement("Move cursor down")],
                keys: [
                    KeyBinding::new(KeyCode::Char('j'), ModRule::Any, "j"),
                    KeyBinding::new(KeyCode::Down, ModRule::WithoutShift, "Down"),
                ],
            ),
            Self::MoveItem(Direction::Up) => bind!(
                sections: [HelpSection::Movement("Move item up")],
                keys: [
                    KeyBinding::new(KeyCode::Char('K'), ModRule::Any, "K"),
                    KeyBinding::new(
                        KeyCode::Up,
                        ModRule::Exact(KeyModifiers::SHIFT),
                        "Shift+Up",
                    ),
                ],
            ),
            Self::MoveItem(Direction::Down) => bind!(
                sections: [HelpSection::Movement("Move item down")],
                keys: [
                    KeyBinding::new(KeyCode::Char('J'), ModRule::Any, "J"),
                    KeyBinding::new(
                        KeyCode::Down,
                        ModRule::Exact(KeyModifiers::SHIFT),
                        "Shift+Down",
                    ),
                ],
            ),
            Self::GotoBegin => bind!(
                sections: [HelpSection::Movement("Jump to beginning")],
                keys: [KeyBinding::new(KeyCode::Char('g'), ModRule::Any, "g")],
            ),
            Self::GotoEnd => bind!(
                sections: [HelpSection::Movement("Jump to end")],
                keys: [KeyBinding::new(KeyCode::Char('G'), ModRule::Any, "G")],
            ),
        }
    }

    // TODO: Stop relying on defining order here and checking through tests if we forgot any or if
    // it is not in order. Currently, if we forget any action from this list, it won't be displayed
    // in the help menu.
    const ALL: [Self; 25] = [
        Self::Enter,
        Self::ShowHelp,
        Self::ShowNumber,
        Self::ToggleFullscreen,
        Self::Save,
        Self::Fold,
        Self::Insert(Direction::Up),
        Self::Insert(Direction::Down),
        Self::Edit,
        Self::Indent,
        Self::Dedent,
        Self::Delete,
        Self::SaveQuit,
        Self::NoSaveQuit,
        Self::Undo,
        Self::Redo,
        Self::SwitchTab(TabAction::Toggle),
        Self::SwitchTab(TabAction::Left),
        Self::SwitchTab(TabAction::Right),
        Self::MoveCursor(Direction::Up),
        Self::MoveCursor(Direction::Down),
        Self::MoveItem(Direction::Up),
        Self::MoveItem(Direction::Down),
        Self::GotoBegin,
        Self::GotoEnd,
    ];

    pub(crate) fn help_entries() -> Vec<(&'static str, String, &'static str)> {
        let mut entries = Vec::new();
        for action in &Self::ALL {
            let binding = action.binding();
            let keys = binding
                .keys
                .iter()
                .map(|k| k.label)
                .collect::<Vec<_>>()
                .join(" / ");
            for section in binding.sections {
                entries.push((section.title(), keys.clone(), section.description()));
            }
        }
        entries
    }
}

impl TryFrom<KeyEvent> for Action {
    type Error = ();

    fn try_from(event: KeyEvent) -> Result<Self, Self::Error> {
        for action in &Action::ALL {
            let binding = action.binding();
            if binding
                .keys
                .iter()
                .any(|k| k.code == event.code && k.mods.matches(event.modifiers))
            {
                return Ok(*action);
            }
        }
        Err(())
    }
}

pub enum InsertAction {
    Char(char),
    DeleteChar,
    Enter,
    Cancel,
}

struct InsertBinding {
    label: &'static str,
    description: &'static str,
}

const INSERT_BINDINGS: &[InsertBinding] = &[
    InsertBinding {
        label: "(type normally)",
        description: "Edit text",
    },
    InsertBinding {
        label: "Backspace",
        description: "Delete character",
    },
    InsertBinding {
        label: "Enter",
        description: "Save changes",
    },
    InsertBinding {
        label: "Esc",
        description: "Cancel",
    },
];

impl InsertAction {
    pub(crate) fn help_entries() -> Vec<(&'static str, &'static str)> {
        INSERT_BINDINGS
            .iter()
            .map(|b| (b.label, b.description))
            .collect()
    }
}

impl TryFrom<KeyEvent> for InsertAction {
    type Error = ();

    fn try_from(event: KeyEvent) -> Result<Self, Self::Error> {
        if let KeyCode::Char(c) = event.code {
            return Ok(Self::Char(c));
        }
        match event.code {
            KeyCode::Backspace => Ok(Self::DeleteChar),
            KeyCode::Enter => Ok(Self::Enter),
            KeyCode::Esc => Ok(Self::Cancel),
            _ => Err(()),
        }
    }
}

#[cfg(test)]
mod binding_tests {
    use super::*;

    const fn action_discriminant(action: Action) -> usize {
        match action {
            Action::Enter => 0,
            Action::ShowHelp => 1,
            Action::ShowNumber => 2,
            Action::ToggleFullscreen => 3,
            Action::Save => 4,
            Action::Fold => 5,
            Action::Insert(Direction::Up) => 6,
            Action::Insert(Direction::Down) => 7,
            Action::Edit => 8,
            Action::Indent => 9,
            Action::Dedent => 10,
            Action::Delete => 11,
            Action::SaveQuit => 12,
            Action::NoSaveQuit => 13,
            Action::Undo => 14,
            Action::Redo => 15,
            Action::SwitchTab(TabAction::Toggle) => 16,
            Action::SwitchTab(TabAction::Left) => 17,
            Action::SwitchTab(TabAction::Right) => 18,
            Action::MoveCursor(Direction::Up) => 19,
            Action::MoveCursor(Direction::Down) => 20,
            Action::MoveItem(Direction::Up) => 21,
            Action::MoveItem(Direction::Down) => 22,
            Action::GotoBegin => 23,
            Action::GotoEnd => 24,
        }
    }

    #[test]
    fn all_actions_are_unique_and_complete() {
        let mut seen = [false; 25];
        for action in Action::ALL {
            let idx = action_discriminant(action);
            assert!(!seen[idx], "duplicate Action in Action::ALL at index {idx}");
            seen[idx] = true;
        }
        assert!(seen.iter().all(|&b| b));
    }
}
