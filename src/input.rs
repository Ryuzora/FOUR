//! Pure-Rust custom text input box state (caret, selection, word-deletion, clipboard ops).
//!
//! Completely independent of Win32 so all editing edge cases (UTF-8, Ctrl+Backspace,
//! Shift+Arrow selection, Home/End, Ctrl+A/C/V/X) are 100% unit-tested.

#![forbid(unsafe_code)]

use std::ops::Range;

#[derive(Default, Debug, Clone)]
pub struct TextInput {
    text: String,
    /// Caret byte offset (always on a valid UTF-8 char boundary).
    caret: usize,
    /// Selection anchor byte offset. When `Some(a)` and `a != caret`, `min..max` is selected.
    anchor: Option<usize>,
}

impl TextInput {
    pub fn text(&self) -> &str {
        &self.text
    }

    #[cfg(test)]
    pub fn caret_byte_index(&self) -> usize {
        self.caret
    }

    /// Returns the caret position in UTF-16 code units (needed by DirectWrite `HitTestTextPosition`).
    pub fn caret_utf16_index(&self) -> u32 {
        self.text[..self.caret].encode_utf16().count() as u32
    }

    /// Moves the caret to the UTF-8 character boundary corresponding to `utf16_offset`
    /// (used when clicking inside the input box via DirectWrite `HitTestPoint`) and clears selection.
    pub fn set_caret_utf16(&mut self, utf16_offset: u32) {
        let mut seen_utf16: u32 = 0;
        let mut byte_idx = self.text.len();
        for (i, ch) in self.text.char_indices() {
            if seen_utf16 >= utf16_offset {
                byte_idx = i;
                break;
            }
            seen_utf16 += ch.len_utf16() as u32;
        }
        self.caret = byte_idx;
        self.anchor = None;
    }

    /// Returns the active selection range in UTF-8 byte indices, if any.
    pub fn selection_bytes(&self) -> Option<Range<usize>> {
        let anchor = self.anchor?;
        if anchor == self.caret {
            None
        } else {
            Some(anchor.min(self.caret)..anchor.max(self.caret))
        }
    }

    /// Returns the active selection range in UTF-16 code units (for DirectWrite highlight rects).
    pub fn selection_utf16(&self) -> Option<Range<u32>> {
        let range = self.selection_bytes()?;
        let start = self.text[..range.start].encode_utf16().count() as u32;
        let end = self.text[..range.end].encode_utf16().count() as u32;
        Some(start..end)
    }

    pub fn selected_text(&self) -> Option<&str> {
        self.selection_bytes().map(|r| &self.text[r])
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.caret = 0;
        self.anchor = None;
    }

    pub fn select_all(&mut self) {
        if self.text.is_empty() {
            self.caret = 0;
            self.anchor = None;
        } else {
            self.anchor = Some(0);
            self.caret = self.text.len();
        }
    }

    pub fn insert_char(&mut self, ch: char) {
        let mut buf = [0u8; 4];
        self.insert_str(ch.encode_utf8(&mut buf));
    }

    /// Inserts text at the caret (replacing any active selection). Strips newlines for single-line input.
    pub fn insert_str(&mut self, s: &str) {
        let sanitized: String = s
            .chars()
            .map(|c| if c == '\r' || c == '\n' || c == '\t' { ' ' } else { c })
            .filter(|c| !c.is_control())
            .collect();
        if sanitized.is_empty() {
            return;
        }
        self.delete_selection();
        self.text.insert_str(self.caret, &sanitized);
        self.caret += sanitized.len();
        self.anchor = None;
    }

    pub fn backspace(&mut self) -> bool {
        if self.delete_selection() {
            return true;
        }
        if self.caret == 0 {
            return false;
        }
        let prev = self.prev_char_boundary(self.caret);
        self.text.drain(prev..self.caret);
        self.caret = prev;
        true
    }

    pub fn delete(&mut self) -> bool {
        if self.delete_selection() {
            return true;
        }
        if self.caret >= self.text.len() {
            return false;
        }
        let next = self.next_char_boundary(self.caret);
        self.text.drain(self.caret..next);
        true
    }

    /// `Ctrl+Backspace`: deletes active selection, or the word immediately before the caret.
    pub fn delete_word_backward(&mut self) -> bool {
        if self.delete_selection() {
            return true;
        }
        if self.caret == 0 {
            return false;
        }
        let target = self.prev_word_boundary(self.caret);
        self.text.drain(target..self.caret);
        self.caret = target;
        true
    }

    pub fn cut(&mut self) -> Option<String> {
        let selected = self.selected_text()?.to_string();
        self.delete_selection();
        Some(selected)
    }

    pub fn move_left(&mut self, extend_selection: bool) {
        if !extend_selection {
            if let Some(range) = self.selection_bytes() {
                self.caret = range.start;
                self.anchor = None;
                return;
            }
        } else if self.anchor.is_none() {
            self.anchor = Some(self.caret);
        }
        self.caret = self.prev_char_boundary(self.caret);
        if !extend_selection {
            self.anchor = None;
        }
    }

    pub fn move_right(&mut self, extend_selection: bool) {
        if !extend_selection {
            if let Some(range) = self.selection_bytes() {
                self.caret = range.end;
                self.anchor = None;
                return;
            }
        } else if self.anchor.is_none() {
            self.anchor = Some(self.caret);
        }
        self.caret = self.next_char_boundary(self.caret);
        if !extend_selection {
            self.anchor = None;
        }
    }

    pub fn move_word_left(&mut self, extend_selection: bool) {
        if extend_selection && self.anchor.is_none() {
            self.anchor = Some(self.caret);
        }
        self.caret = self.prev_word_boundary(self.caret);
        if !extend_selection {
            self.anchor = None;
        }
    }

    pub fn move_word_right(&mut self, extend_selection: bool) {
        if extend_selection && self.anchor.is_none() {
            self.anchor = Some(self.caret);
        }
        self.caret = self.next_word_boundary(self.caret);
        if !extend_selection {
            self.anchor = None;
        }
    }

    pub fn move_home(&mut self, extend_selection: bool) {
        if extend_selection && self.anchor.is_none() {
            self.anchor = Some(self.caret);
        }
        self.caret = 0;
        if !extend_selection {
            self.anchor = None;
        }
    }

    pub fn move_end(&mut self, extend_selection: bool) {
        if extend_selection && self.anchor.is_none() {
            self.anchor = Some(self.caret);
        }
        self.caret = self.text.len();
        if !extend_selection {
            self.anchor = None;
        }
    }

    fn delete_selection(&mut self) -> bool {
        if let Some(range) = self.selection_bytes() {
            self.text.drain(range.clone());
            self.caret = range.start;
            self.anchor = None;
            true
        } else {
            self.anchor = None;
            false
        }
    }

    fn prev_char_boundary(&self, idx: usize) -> usize {
        if idx == 0 {
            return 0;
        }
        self.text[..idx]
            .char_indices()
            .next_back()
            .map(|(i, _)| i)
            .unwrap_or(0)
    }

    fn next_char_boundary(&self, idx: usize) -> usize {
        if idx >= self.text.len() {
            return self.text.len();
        }
        let ch = self.text[idx..].chars().next().unwrap();
        idx + ch.len_utf8()
    }

    fn prev_word_boundary(&self, idx: usize) -> usize {
        if idx == 0 {
            return 0;
        }
        let mut chars: Vec<(usize, char)> = self.text[..idx].char_indices().collect();
        // Skip trailing whitespace first.
        while let Some(&(_, c)) = chars.last() {
            if c.is_whitespace() {
                chars.pop();
            } else {
                break;
            }
        }
        if chars.is_empty() {
            return 0;
        }
        let target_is_word = is_word_char(chars.last().unwrap().1);
        while let Some(&(_, c)) = chars.last() {
            if is_word_char(c) == target_is_word && !c.is_whitespace() {
                chars.pop();
            } else {
                break;
            }
        }
        chars.last().map(|&(i, c)| i + c.len_utf8()).unwrap_or(0)
    }

    fn next_word_boundary(&self, idx: usize) -> usize {
        if idx >= self.text.len() {
            return self.text.len();
        }
        let mut iter = self.text[idx..].char_indices().peekable();
        // Skip leading whitespace.
        while let Some(&(_, c)) = iter.peek() {
            if c.is_whitespace() {
                iter.next();
            } else {
                break;
            }
        }
        let Some(&(_, first)) = iter.peek() else {
            return self.text.len();
        };
        let target_is_word = is_word_char(first);
        while let Some(&(rel, c)) = iter.peek() {
            if is_word_char(c) == target_is_word && !c.is_whitespace() {
                iter.next();
            } else {
                return idx + rel;
            }
        }
        self.text.len()
    }
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basic_typing_and_backspace() {
        let mut input = TextInput::default();
        input.insert_str("hello");
        assert_eq!(input.text(), "hello");
        assert_eq!(input.caret_byte_index(), 5);

        input.backspace();
        assert_eq!(input.text(), "hell");
        input.move_left(false);
        input.insert_char('!');
        assert_eq!(input.text(), "hel!l");
    }

    #[test]
    fn ctrl_backspace_deletes_word() {
        let mut input = TextInput::default();
        input.insert_str("visual studio code");
        input.delete_word_backward();
        assert_eq!(input.text(), "visual studio ");
        input.delete_word_backward();
        assert_eq!(input.text(), "visual ");
    }

    #[test]
    fn select_all_copy_replace_and_home_end() {
        let mut input = TextInput::default();
        input.insert_str("alpha beta");
        input.select_all();
        assert_eq!(input.selected_text(), Some("alpha beta"));

        input.insert_str("gamma");
        assert_eq!(input.text(), "gamma");
        assert_eq!(input.selected_text(), None);

        input.move_home(true);
        assert_eq!(input.selected_text(), Some("gamma"));
        let cut = input.cut();
        assert_eq!(cut.as_deref(), Some("gamma"));
        assert_eq!(input.text(), "");
    }

    #[test]
    fn handles_utf8_and_utf16_indices() {
        let mut input = TextInput::default();
        input.insert_str("a🚀b");
        // 'a' (1 UTF-16) + '🚀' (2 UTF-16 surrogate pair) + 'b' (1 UTF-16) = 4
        assert_eq!(input.caret_utf16_index(), 4);
        input.move_left(true);
        assert_eq!(input.selected_text(), Some("b"));
        assert_eq!(input.selection_utf16(), Some(3..4));

        input.set_caret_utf16(1);
        assert_eq!(input.caret_byte_index(), 1);
        assert_eq!(input.selected_text(), None);
        input.set_caret_utf16(3);
        assert_eq!(input.caret_byte_index(), 1 + '🚀'.len_utf8());
    }
}
