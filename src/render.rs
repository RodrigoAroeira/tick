use std::io::{self, BufWriter, Write};

use crossterm::{
    cursor, execute, queue, style,
    terminal::{self, EnterAlternateScreen, LeaveAlternateScreen},
};
use unicode_width::UnicodeWidthStr;

use crate::{globals, helpers, item::Item};

// This struct was added only so clippy would stop busting my balls about too many args to a
// function
pub struct DrawListCtx {
    pub is_active_tab: bool,
    pub selected_row: Option<usize>,
    pub row: usize,
    pub current_line: u16,
    pub col_offset: u16,
    pub max_width: usize,
    pub last_row: u16,
    pub show_number: bool,
}

pub struct Renderer {
    out: BufWriter<io::Stdout>,
    size: (u16, u16),
}

impl Renderer {
    pub fn new() -> io::Result<Self> {
        let mut out = BufWriter::new(io::stdout());
        execute!(out, EnterAlternateScreen, cursor::Hide)?;
        terminal::enable_raw_mode()?;
        Ok(Self {
            out,
            size: terminal::size()?,
        })
    }

    pub fn size(&self) -> (u16, u16) {
        self.size
    }

    pub fn set_size(&mut self, size: (u16, u16)) {
        self.size = size;
    }

    pub fn clear(&mut self) -> io::Result<()> {
        queue!(self.out, terminal::Clear(terminal::ClearType::All))
    }

    pub fn text(&mut self, pos: (u16, u16), text: &str, reverse: bool) -> io::Result<()> {
        self.cursor(pos)?;
        if reverse {
            queue!(
                self.out,
                style::SetAttribute(style::Attribute::Reverse),
                style::Print(text),
                style::SetAttribute(style::Attribute::NoReverse)
            )
        } else {
            queue!(self.out, style::Print(text))
        }
    }

    pub fn cursor(&mut self, (x, y): (u16, u16)) -> io::Result<()> {
        queue!(self.out, cursor::MoveTo(x, y))
    }

    pub fn present(&mut self) -> io::Result<()> {
        self.out.flush()
    }

    pub fn draw_items(
        &mut self,
        items: &[Item],
        depth: usize,
        ctx: &mut DrawListCtx,
    ) -> io::Result<()> {
        for (idx, item) in items.iter().enumerate() {
            if ctx.current_line >= ctx.last_row {
                break;
            }

            let should_highlight = ctx.is_active_tab && Some(ctx.row) == ctx.selected_row;

            let line_label = if ctx.show_number {
                let num_width = items.len().to_string().len();
                format!("{:>width$}.", idx + 1, width = num_width)
            } else {
                let glyph = if item.children().items().is_empty() || !item.children().folded() {
                    "-"
                } else {
                    "+"
                };
                let indicator = if item.done() {
                    globals::DONE_INDICATOR
                } else {
                    globals::TODO_INDICATOR
                };
                format!("{glyph} {indicator}")
            };

            let full_line = format!("{} {}", line_label, item.title());
            let label_width = line_label.width() + 1;
            let x = ctx.col_offset.saturating_add(depth as u16);
            let max_width = ctx.max_width.saturating_sub(depth).max(1);
            let (first_line, rest_lines) =
                helpers::split_to_fit(&full_line, max_width, label_width);

            self.text((x, ctx.current_line), first_line, should_highlight)?;
            ctx.current_line += 1;

            let padding = " ".repeat(label_width);
            for line in rest_lines {
                if ctx.current_line >= ctx.last_row {
                    break;
                }
                self.text(
                    (x, ctx.current_line),
                    &format!("{}{}", padding, line),
                    should_highlight,
                )?;
                ctx.current_line += 1;
            }

            ctx.row += 1;
            if !item.children().folded() {
                self.draw_items(item.children().items(), depth + 1, ctx)?;
            }
        }
        Ok(())
    }

    pub fn reset(&mut self) -> io::Result<()> {
        self.out.flush()?;
        queue!(self.out, LeaveAlternateScreen, cursor::Show)?;
        self.out.flush()?;
        terminal::disable_raw_mode()?;
        Ok(())
    }
}

impl Drop for Renderer {
    /// Make sure to call reset_scr even if any fails happen in the main loop
    fn drop(&mut self) {
        if let Err(e) = self.reset() {
            eprintln!("Error while resetting screen: {e}");
        }
    }
}
