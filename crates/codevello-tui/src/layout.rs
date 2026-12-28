//! The timeline's rows, kept between frames so that drawing one does not cost more the
//! longer the conversation gets.

use crate::style::Palette;
use ratatui::text::Line;

/// Everything besides an item itself that decides how it is laid out.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct LayoutKey {
    pub width: usize,
    pub palette: Palette,
    pub show_thinking: bool,
}

#[derive(Default)]
struct Entry {
    lines: Vec<Line<'static>>,
    /// Nothing will change these rows, so the next frame can show them again.
    settled: bool,
}

/// One entry per timeline item, in the same order.
#[derive(Default)]
pub(crate) struct LayoutCache {
    key: Option<LayoutKey>,
    entries: Vec<Entry>,
    /// Items laid out so far, for tests to tell reuse from repetition.
    #[cfg(test)]
    pub layouts: usize,
}

impl LayoutCache {
    /// Makes room for `items` entries and drops those laid out for another `key`.
    pub fn prepare(&mut self, key: LayoutKey, items: usize) {
        if self.key != Some(key) {
            self.clear();
            self.key = Some(key);
        }
        self.entries.resize_with(items, Entry::default);
    }

    pub fn is_settled(&self, index: usize) -> bool {
        self.entries.get(index).is_some_and(|entry| entry.settled)
    }

    /// Keeps the rows of the item at `index`, which [`Self::prepare`] made room for.
    pub fn store(&mut self, index: usize, lines: Vec<Line<'static>>, settled: bool) {
        self.entries[index] = Entry { lines, settled };
        #[cfg(test)]
        {
            self.layouts += 1;
        }
    }

    /// Has the item at `index` laid out again, because it changed.
    pub fn invalidate(&mut self, index: usize) {
        if let Some(entry) = self.entries.get_mut(index) {
            entry.settled = false;
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// The rows of every item, in order.
    pub fn items(&self) -> impl Iterator<Item = &[Line<'static>]> + Clone {
        self.entries.iter().map(|entry| entry.lines.as_slice())
    }
}
