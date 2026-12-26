use std::fs::File;
use std::io::{self, BufRead};
use std::path::Path;

use anyhow::Result;
// TODO: Replace this dependency with builtin logic
use unicode_width::UnicodeWidthChar;

use crate::globals;
use crate::item::Item;
use crate::list::List;

fn build_children(lines: &[(usize, bool, String)], idx: &mut usize, depth: usize) -> Vec<Item> {
    let mut items = Vec::new();
    while let Some((d, done, title)) = lines.get(*idx) {
        if *d < depth {
            break;
        }
        let item_done = *done;
        let item_title = title.clone();
        *idx += 1;
        let children = build_children(lines, idx, depth + 1);
        items.push(Item::new(item_title, List::new(children), item_done));
    }
    items
}

pub fn get_todos_dones<P>(path: P) -> Result<(List, List)>
where
    P: AsRef<Path>,
{
    let path = path.as_ref();
    if path.is_dir() {
        anyhow::bail!("Provided path is a directory: {:?}", path.display());
    }

    let _ = std::fs::remove_file(path.with_extension("tmp"));

    let Ok(file) = File::open(path) else {
        return Ok(Default::default());
    };

    let reader = io::BufReader::new(file);

    let mut last_depth = 0;
    let mut depths = vec![0];
    let mut has_root = false;
    let mut lines: Vec<(usize, bool, String)> = Vec::new();
    for line in reader.lines().map_while(Result::ok) {
        let rest = line.trim_start_matches(globals::INDENT_INDICATOR);
        let depth = line.len() - rest.len();

        let bail = || anyhow::bail!("Malformed line: {line:?}");
        if depth > last_depth {
            depths.push(depth);
        } else if depth < last_depth {
            while unsafe { *depths.last().unwrap_unchecked() } > depth {
                depths.pop();
            }
            if depths.last().copied() != Some(depth) {
                bail()?;
            }
        }
        last_depth = depth;

        if depth > 0 && !has_root {
            bail()?;
        }
        has_root |= depth == 0;
        let (done, title) = if let Some(s) = rest.strip_prefix(globals::TODO_PREFIX) {
            (false, s)
        } else if let Some(s) = rest.strip_prefix(globals::DONE_PREFIX) {
            (true, s)
        } else {
            bail()?
        };
        lines.push((depths.len() - 1, done, title.to_string()));
    }

    let mut todo_roots = Vec::new();
    let mut done_roots = Vec::new();
    let mut idx = 0;

    while idx < lines.len() {
        let (_, done, title) = &lines[idx];
        let root_done = *done;
        let root_title = title.clone();
        idx += 1;
        let children = build_children(&lines, &mut idx, 1);
        let item = Item::new(root_title, List::new(children), root_done);
        if root_done {
            done_roots.push(item);
        } else {
            todo_roots.push(item);
        }
    }

    Ok((List::new(todo_roots), List::new(done_roots)))
}

pub fn split_to_fit(
    s: &str,
    max_width: usize,
    offset: usize, // width to skip at the beginning (like line_begin + " ")
) -> (&str, Vec<&str>) {
    let mut width = 0;

    for (i, c) in s.char_indices() {
        let cw = c.width().unwrap_or(1);

        if width + cw > max_width {
            if i == 0 {
                let (first_char, remainder) = s.split_at(c.len_utf8());
                return (first_char, split_remainder(remainder, max_width, offset));
            }

            let (first_part, remainder) = s.split_at(i);
            return (first_part, split_remainder(remainder, max_width, offset));
        }

        width += cw;
    }

    (s, Vec::new())
}

fn split_remainder(s: &str, max_width: usize, offset: usize) -> Vec<&str> {
    let mut result = Vec::new();
    let mut current = s;

    while !current.is_empty() {
        let mut width = offset;
        let mut split_index = current.len();

        for (i, c) in current.char_indices() {
            let cw = c.width().unwrap_or(1);

            if width + cw > max_width {
                split_index = i;
                break;
            }

            width += cw;
        }

        let (chunk, remainder) = current.split_at(split_index);
        result.push(chunk);
        current = remainder;
    }

    result
}
