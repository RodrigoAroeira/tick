use std::fs::File;
use std::io::{self, BufRead};
use std::path::Path;

use anyhow::Result;
// TODO: Replace this dependency with builtin logic
use unicode_width::UnicodeWidthChar;

use crate::globals;
use crate::item::Item;
use crate::list::List;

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

    let mut todos = List::default();
    let mut dones = List::default();
    let mut path: Vec<usize> = Vec::new();

    let mut root_done = false;
    let mut last_normalized = 0;
    for (depth, done, title) in lines {
        let item = Item::new(title, List::default(), done);

        if depth == 0 {
            let list = if done { &mut dones } else { &mut todos };
            let idx = list.items().len();
            list.items_mut().push(item);
            path = vec![idx];
            root_done = done;
            last_normalized = 0;
            continue;
        }

        if depth <= last_normalized {
            path.truncate(depth);
        }

        let mut parent = if root_done { &mut dones } else { &mut todos };
        for &i in &path {
            parent = unsafe { parent.items_mut().get_mut(i).unwrap_unchecked() }.children_mut();
        }
        let idx = parent.items().len();
        parent.items_mut().push(item);
        path.push(idx);
        last_normalized = depth
    }

    Ok((todos, dones))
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
