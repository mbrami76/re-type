// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Michele Brami

//! One typing run, independent of the operating system (REQ-FUNC-001, REQ-SAFE-001,
//! REQ-SEC-003, REQ-FUNC-009). The OS-specific parts are supplied through `Backend`.

use crate::actions::{self, Action, TextOptions};
use crate::inputmode::{Fallback, InputChoice, InputMode};
use crate::pattern::{self, Segment};
use crate::secure::SecureBuf;
use std::panic::{catch_unwind, AssertUnwindSafe};

/// What to do when the clipboard holds copied files instead of text (REQ-FUNC-008).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilesMode {
    /// Type the full paths, one per line.
    Paths,
    /// Type only the file names, one per line.
    Names,
    /// Type nothing.
    Ignore,
}

impl FilesMode {
    pub const ALL: [FilesMode; 3] = [Self::Paths, Self::Names, Self::Ignore];
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Paths => "paths",
            Self::Names => "names",
            Self::Ignore => "ignore",
        }
    }
    pub fn parse_name(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.as_str() == s)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardRead {
    /// Text was copied into the buffer.
    Text,
    /// Copied files: the buffer holds their full paths separated by line feeds.
    Files,
    /// The clipboard holds an image and no text.
    Image,
    /// The clipboard holds something else that is not text.
    Other,
    /// The clipboard is empty or its text is empty.
    NoText,
    /// The text is longer than the buffer; nothing was copied.
    TooLong,
    /// Another program holds the clipboard.
    Busy,
}

pub trait Backend {
    /// Copies the clipboard text into `buf`, up to its capacity.
    fn read_clipboard(&self, buf: &mut SecureBuf) -> ClipboardRead;
    fn send(&self, action: &Action) -> Result<(), String>;
    /// Empties the clipboard, but only if it still holds what `read_clipboard` read (nothing
    /// newer is destroyed). Returns whether it was emptied.
    fn clear_clipboard(&self) -> bool;
    fn escape_pressed(&self) -> bool;
    fn sleep_ms(&self, ms: u32);
    /// Waits until the keys of the hotkey are released, then makes sure they are not "stuck".
    fn release_modifiers(&self, hotkey_mods: u32, timeout_ms: u32);
    /// Scancode mode: true if the keyboard layout of this run can type the UTF-16 unit as real
    /// key presses (REQ-FUNC-009).
    fn can_send_as_key(&self, unit: u16) -> bool {
        let _ = unit;
        false
    }
    /// Scancode mode: types the unit as real key presses; only called after `can_send_as_key`.
    fn send_as_key(&self, unit: u16) -> Result<(), String> {
        let _ = unit;
        Err("scancode typing is not available".into())
    }
    /// Paste mode: puts `units` on the clipboard (kept out of clipboard history), presses Ctrl+V,
    /// waits `clear_after_ms` and empties the clipboard if it still holds that text.
    fn paste(&self, units: &[u16], clear_after_ms: u32) -> Result<(), String> {
        let _ = (units, clear_after_ms);
        Err("paste is not available".into())
    }
    /// Puts the text that was read back on the clipboard after a paste-mode run, when the
    /// user keeps the clipboard (option off). Returns whether it worked.
    fn restore_clipboard(&self, units: &[u16]) -> bool {
        let _ = units;
        false
    }
}

/// Longest text pasted at once, in UTF-16 units.
const PASTE_CHUNK: usize = 4096;

#[derive(Debug, Clone, Copy)]
pub struct RunOptions {
    pub text: TextOptions,
    pub initial_delay_ms: u32,
    pub char_delay_ms: u32,
    pub release_timeout_ms: u32,
    /// Longest accepted clipboard text, in UTF-16 units.
    pub max_chars: usize,
    pub files: FilesMode,
    /// Empty the clipboard after a successful run that typed it.
    pub clear_clipboard: bool,
    /// How characters are sent (REQ-FUNC-009).
    pub input: InputChoice,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// `fallbacks`: characters that the keyboard layout could not type in scancode mode.
    Completed { actions: usize, fallbacks: usize },
    Aborted { after: usize },
    NoText,
    /// The clipboard holds an image, nothing was typed.
    Image,
    /// The clipboard holds non-text content, nothing was typed.
    NotText,
    /// The clipboard holds files and typing them is switched off.
    FilesIgnored,
    TooLong { limit: usize },
    ClipboardBusy,
    Failed(String),
}

/// Runs `segments`. The typing buffer lives only inside this call and is wiped before it returns.
pub fn run<B: Backend>(b: &B, hotkey_mods: u32, segments: &[Segment], o: &RunOptions) -> Outcome {
    let capacity = if pattern::needs_clipboard(segments) { o.max_chars } else { 0 };
    let mut buf = SecureBuf::with_capacity(capacity);
    run_with_buf(b, hotkey_mods, segments, o, &mut buf)
}

pub(crate) fn run_with_buf<B: Backend>(
    b: &B,
    hotkey_mods: u32,
    segments: &[Segment],
    o: &RunOptions,
    buf: &mut SecureBuf,
) -> Outcome {
    let result = catch_unwind(AssertUnwindSafe(|| inner(b, hotkey_mods, segments, o, buf)));
    buf.clear(); // every exit path, including a panic caught above
    result.unwrap_or_else(|_| Outcome::Failed("internal error".into()))
}

/// Reduces `units[..len]`, lines of full paths, to lines of file names, in place. Empty names
/// (a path ending in a separator, such as a drive root) are dropped. Returns the new length.
pub fn names_only(units: &mut [u16], len: usize) -> usize {
    let (mut write, mut line_start) = (0usize, 0usize);
    while line_start <= len {
        let line_end = units[line_start..len].iter().position(|&u| u == 0x0A).map_or(len, |i| line_start + i);
        let name_start = units[line_start..line_end]
            .iter()
            .rposition(|&u| u == 0x5C || u == 0x2F)
            .map_or(line_start, |i| line_start + i + 1);
        if name_start < line_end {
            if write > 0 {
                units[write] = 0x0A;
                write += 1;
            }
            // regions never overlap in the wrong direction: write <= name_start always
            units.copy_within(name_start..line_end, write);
            write += line_end - name_start;
        }
        line_start = line_end + 1;
    }
    for u in &mut units[write..len] {
        *u = 0; // do not leave the longer original text behind
    }
    write
}

fn inner<B: Backend>(b: &B, mods: u32, segments: &[Segment], o: &RunOptions, buf: &mut SecureBuf) -> Outcome {
    b.release_modifiers(mods, o.release_timeout_ms);
    b.sleep_ms(o.initial_delay_ms);
    let mut kept_text = false;
    if pattern::needs_clipboard(segments) {
        match b.read_clipboard(buf) {
            ClipboardRead::Text => kept_text = true,
            ClipboardRead::Files => match o.files {
                FilesMode::Paths => {}
                FilesMode::Names => {
                    let len = buf.len();
                    let kept = names_only(buf.storage_mut(), len);
                    buf.set_len(kept);
                    if kept == 0 {
                        return Outcome::NoText;
                    }
                }
                FilesMode::Ignore => return Outcome::FilesIgnored,
            },
            ClipboardRead::Image => return Outcome::Image,
            ClipboardRead::Other => return Outcome::NotText,
            ClipboardRead::NoText => return Outcome::NoText,
            ClipboardRead::TooLong => return Outcome::TooLong { limit: o.max_chars },
            ClipboardRead::Busy => return Outcome::ClipboardBusy,
        }
    }
    let read_text = pattern::needs_clipboard(segments);
    let mode = o.input.mode;
    let uses_paste = mode == InputMode::Paste || (mode == InputMode::Scancode && o.input.fallback == Fallback::Paste);
    // text waiting to be pasted; wiped on drop like the typing buffer (REQ-SEC-003)
    let mut pending = SecureBuf::with_capacity(if uses_paste { PASTE_CHUNK } else { 0 });
    let mut pasted = false;
    let mut done = 0usize;
    let mut fallbacks = 0usize;
    // the high surrogate of a pair fell back, so its low half must too
    let mut pair_fell_back = false;
    let flush = |pending: &mut SecureBuf, pasted: &mut bool| -> Result<(), String> {
        if pending.is_empty() {
            return Ok(());
        }
        let r = b.paste(pending.as_units(), o.input.paste_clear_delay_ms);
        pending.clear();
        *pasted = true;
        r
    };
    for action in actions::build(segments, buf.as_units(), o.text) {
        if b.escape_pressed() {
            return Outcome::Aborted { after: done };
        }
        if let (Action::Unit(u), true) = (action, mode != InputMode::Unicode) {
            let low = (0xDC00..=0xDFFF).contains(&u);
            let as_key = mode == InputMode::Scancode && !(low && pair_fell_back) && b.can_send_as_key(u);
            let to_paste = mode == InputMode::Paste || (!as_key && o.input.fallback == Fallback::Paste);
            if mode == InputMode::Scancode && !as_key && !low {
                fallbacks += 1;
            }
            pair_fell_back = !as_key && (0xD800..=0xDBFF).contains(&u);
            let sent = if to_paste {
                if pending.len() + 1 >= pending.capacity() && !low {
                    if let Err(e) = flush(&mut pending, &mut pasted) {
                        return Outcome::Failed(e);
                    }
                }
                let n = pending.len();
                pending.storage_mut()[n] = u;
                pending.set_len(n + 1);
                Ok(())
            } else {
                match flush(&mut pending, &mut pasted) {
                    Err(e) => Err(e),
                    Ok(()) if as_key => b.send_as_key(u),
                    Ok(()) => b.send(&action),
                }
            };
            if let Err(e) = sent {
                return Outcome::Failed(e);
            }
            if o.char_delay_ms > 0 && !to_paste {
                b.sleep_ms(o.char_delay_ms);
            }
            done += 1;
            continue;
        }
        if let Err(e) = flush(&mut pending, &mut pasted) {
            return Outcome::Failed(e);
        }
        match action {
            Action::DelayMs(ms) => {
                // sleep in slices so Esc stays responsive
                let mut left = ms;
                while left > 0 {
                    let slice = left.min(20);
                    b.sleep_ms(slice);
                    left -= slice;
                    if b.escape_pressed() {
                        return Outcome::Aborted { after: done };
                    }
                }
            }
            a => {
                if let Err(e) = b.send(&a) {
                    return Outcome::Failed(e);
                }
                if o.char_delay_ms > 0 {
                    b.sleep_ms(o.char_delay_ms);
                }
            }
        }
        done += 1;
    }
    if let Err(e) = flush(&mut pending, &mut pasted) {
        return Outcome::Failed(e);
    }
    if pasted {
        // the paste replaced the clipboard and emptied it: give the text back if the user keeps
        // the clipboard after typing (REQ-SEC-005)
        if !o.clear_clipboard && read_text && kept_text {
            b.restore_clipboard(buf.as_units());
        }
    } else if o.clear_clipboard && read_text {
        b.clear_clipboard();
    }
    Outcome::Completed { actions: done, fallbacks }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    struct Mock {
        clip: Option<Vec<u16>>,
        sent: RefCell<Vec<Action>>,
        esc_after: Cell<Option<usize>>,
        fail_at: Option<usize>,
        panic_at: Option<usize>,
        slept: Cell<u32>,
        forced: Option<ClipboardRead>,
        cleared: Cell<u32>,
    }
    impl Mock {
        fn new(clip: Option<&str>) -> Self {
            Mock {
                clip: clip.map(|s| s.encode_utf16().collect()),
                sent: RefCell::new(vec![]),
                esc_after: Cell::new(None),
                fail_at: None,
                panic_at: None,
                slept: Cell::new(0),
                forced: None,
                cleared: Cell::new(0),
            }
        }
    }
    impl Backend for Mock {
        fn read_clipboard(&self, buf: &mut SecureBuf) -> ClipboardRead {
            match &self.clip {
                None => ClipboardRead::NoText,
                Some(c) => match buf.fill_from(c) {
                    Ok(()) => self.forced.unwrap_or(ClipboardRead::Text),
                    Err(_) => ClipboardRead::TooLong,
                },
            }
        }
        fn send(&self, a: &Action) -> Result<(), String> {
            let n = self.sent.borrow().len();
            if self.panic_at == Some(n) {
                panic!("boom");
            }
            if self.fail_at == Some(n) {
                return Err("SendInput blocked".into());
            }
            self.sent.borrow_mut().push(*a);
            Ok(())
        }
        fn clear_clipboard(&self) -> bool {
            self.cleared.set(self.cleared.get() + 1);
            true
        }
        fn escape_pressed(&self) -> bool {
            self.esc_after.get().is_some_and(|n| self.sent.borrow().len() >= n)
        }
        fn sleep_ms(&self, ms: u32) {
            self.slept.set(self.slept.get() + ms);
        }
        fn release_modifiers(&self, _: u32, _: u32) {}
    }

    fn opts() -> RunOptions {
        RunOptions {
            text: TextOptions::default(),
            initial_delay_ms: 10,
            char_delay_ms: 2,
            release_timeout_ms: 100,
            max_chars: 16,
            files: FilesMode::Paths,
            clear_clipboard: true,
            input: InputChoice::default(),
        }
    }
    fn segs(p: &str) -> Vec<Segment> {
        pattern::parse(p).unwrap()
    }
    fn run_buf(m: &Mock, p: &str, o: &RunOptions) -> (Outcome, SecureBuf) {
        let mut buf = SecureBuf::with_capacity(o.max_chars);
        let out = run_with_buf(m, 0, &segs(p), o, &mut buf);
        (out, buf)
    }

    #[test]
    fn completes_and_wipes() {
        let m = Mock::new(Some("hello"));
        let (out, buf) = run_buf(&m, "{CLIP}{TAB}", &opts());
        assert_eq!(out, Outcome::Completed { actions: 6, fallbacks: 0 });
        assert_eq!(m.sent.borrow().len(), 6);
        assert!(buf.is_wiped() && buf.is_empty());
        assert_eq!(m.slept.get(), 10 + 6 * 2);
    }

    #[test]
    fn esc_aborts_and_wipes() {
        let m = Mock::new(Some("hello"));
        m.esc_after.set(Some(2));
        let (out, buf) = run_buf(&m, "{CLIP}", &opts());
        assert_eq!(out, Outcome::Aborted { after: 2 });
        assert_eq!(m.sent.borrow().len(), 2);
        assert!(buf.is_wiped());
    }

    #[test]
    fn send_failure_wipes() {
        let mut m = Mock::new(Some("hello"));
        m.fail_at = Some(1);
        let (out, buf) = run_buf(&m, "{CLIP}", &opts());
        assert_eq!(out, Outcome::Failed("SendInput blocked".into()));
        assert!(buf.is_wiped());
    }

    #[test]
    fn panic_wipes_and_is_reported_without_content() {
        let mut m = Mock::new(Some("secret"));
        m.panic_at = Some(3);
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        let (out, buf) = run_buf(&m, "{CLIP}", &opts());
        std::panic::set_hook(prev);
        assert_eq!(out, Outcome::Failed("internal error".into()));
        assert!(buf.is_wiped());
    }

    #[test]
    fn too_long_is_refused_before_any_key() {
        let m = Mock::new(Some("this text is longer than sixteen units"));
        let (out, buf) = run_buf(&m, "{TAB}{CLIP}", &opts());
        assert_eq!(out, Outcome::TooLong { limit: 16 });
        assert!(m.sent.borrow().is_empty() && buf.is_wiped());
    }

    #[test]
    fn clipboard_is_cleared_only_after_a_successful_run_that_typed_it() {
        let m = Mock::new(Some("abc"));
        assert!(matches!(run_buf(&m, "{CLIP}", &opts()).0, Outcome::Completed { .. }));
        assert_eq!(m.cleared.get(), 1);
        // the option off: not cleared
        let m = Mock::new(Some("abc"));
        let off = RunOptions { clear_clipboard: false, ..opts() };
        run_buf(&m, "{CLIP}", &off);
        assert_eq!(m.cleared.get(), 0);
        // aborted, failed, refused, not text, ignored files and a pattern without the clipboard: not cleared
        let m = Mock::new(Some("abcdef"));
        m.esc_after.set(Some(2));
        assert!(matches!(run_buf(&m, "{CLIP}", &opts()).0, Outcome::Aborted { .. }));
        let mut m2 = Mock::new(Some("abc"));
        m2.fail_at = Some(1);
        assert!(matches!(run_buf(&m2, "{CLIP}", &opts()).0, Outcome::Failed(_)));
        let m3 = Mock::new(Some("this text is longer than sixteen units"));
        run_buf(&m3, "{CLIP}", &opts());
        let mut m4 = Mock::new(Some("abc"));
        m4.forced = Some(ClipboardRead::Image);
        run_buf(&m4, "{CLIP}", &opts());
        let mut m5 = Mock::new(Some("abc"));
        m5.forced = Some(ClipboardRead::Files);
        run_buf(&m5, "{CLIP}", &RunOptions { files: FilesMode::Ignore, ..opts() });
        let m6 = Mock::new(Some("abc"));
        run_buf(&m6, "ab{ENTER}", &opts());
        for m in [&m, &m2, &m3, &m4, &m5, &m6] {
            assert_eq!(m.cleared.get(), 0);
        }
    }

    #[test]
    fn no_text_and_pattern_without_clipboard() {
        let m = Mock::new(None);
        assert_eq!(run_buf(&m, "{CLIP}", &opts()).0, Outcome::NoText);
        let out = run(&m, 0, &segs("ab{ENTER}"), &opts());
        assert_eq!(out, Outcome::Completed { actions: 3, fallbacks: 0 });
    }

    #[test]
    fn delay_is_sliced_and_interruptible() {
        let m = Mock::new(None);
        let out = run(&m, 0, &segs("{DELAY 100}a"), &opts());
        assert_eq!(out, Outcome::Completed { actions: 2, fallbacks: 0 });
        let m2 = Mock::new(None);
        m2.esc_after.set(Some(0));
        assert_eq!(run(&m2, 0, &segs("{DELAY 100}a"), &opts()), Outcome::Aborted { after: 0 });
    }

    #[test]
    fn names_only_keeps_last_path_component() {
        let mut v: Vec<u16> = "C:\\a\\b.txt\nD:\\c\\d e.pdf\nC:\\\n/x/y.z".encode_utf16().collect();
        let len = v.len();
        let n = names_only(&mut v, len);
        assert_eq!(String::from_utf16(&v[..n]).unwrap(), "b.txt\nd e.pdf\ny.z");
        assert!(v[n..].iter().all(|&u| u == 0));
        let mut empty: Vec<u16> = "C:\\".encode_utf16().collect();
        assert_eq!(names_only(&mut empty, 3), 0);
        assert_eq!(names_only(&mut [], 0), 0);
    }

    fn files_run(mode: FilesMode, o: &mut RunOptions) -> (Outcome, Mock) {
        let mut m = Mock::new(Some("C:\\dir\\one.txt\nC:\\dir\\two.txt"));
        m.forced = Some(ClipboardRead::Files);
        o.files = mode;
        o.max_chars = 64;
        let out = run(&m, 0, &segs("{CLIP}"), o);
        (out, m)
    }

    #[test]
    fn copied_files_typed_as_paths_names_or_not_at_all() {
        let mut o = opts();
        o.text.newline = crate::actions::NewlineMode::Enter; // one Enter between the files
        let (out, m) = files_run(FilesMode::Paths, &mut o);
        assert!(matches!(out, Outcome::Completed { .. }));
        let typed = m.sent.borrow().len();
        assert_eq!(typed, "C:\\dir\\one.txt".len() + 1 + "C:\\dir\\two.txt".len());
        let (out, m) = files_run(FilesMode::Names, &mut o);
        assert!(matches!(out, Outcome::Completed { .. }));
        assert_eq!(m.sent.borrow().len(), "one.txt".len() + 1 + "two.txt".len());
        let (out, m) = files_run(FilesMode::Ignore, &mut o);
        assert_eq!(out, Outcome::FilesIgnored);
        assert!(m.sent.borrow().is_empty());
    }

    #[test]
    fn images_and_other_content_type_nothing_and_leave_no_trace() {
        for (kind, want) in [(ClipboardRead::Image, Outcome::Image), (ClipboardRead::Other, Outcome::NotText)] {
            let mut m = Mock::new(Some("x"));
            m.forced = Some(kind);
            let (out, buf) = run_buf(&m, "a{CLIP}b", &opts());
            assert_eq!(out, want);
            assert!(m.sent.borrow().is_empty() && buf.is_wiped());
        }
    }
}

#[cfg(test)]
mod input_mode_tests {
    use super::*;
    use std::cell::RefCell;

    /// Records every event as text: `U:x` Unicode unit, `K:x` key press, `P:text` paste,
    /// `R:text` restored clipboard, `C` cleared, `V:vk` other key.
    struct Rec {
        clip: Vec<u16>,
        keyable: &'static str,
        log: RefCell<Vec<String>>,
        esc_at: Option<usize>,
        paste_fails: bool,
    }
    fn rec(clip: &str, keyable: &'static str) -> Rec {
        Rec { clip: clip.encode_utf16().collect(), keyable, log: RefCell::new(vec![]), esc_at: None, paste_fails: false }
    }
    impl Backend for Rec {
        fn read_clipboard(&self, buf: &mut SecureBuf) -> ClipboardRead {
            buf.fill_from(&self.clip).map(|_| ClipboardRead::Text).unwrap_or(ClipboardRead::TooLong)
        }
        fn send(&self, a: &Action) -> Result<(), String> {
            let e = match *a {
                Action::Unit(u) => format!("U:{}", String::from_utf16_lossy(&[u])),
                Action::Key { vk, .. } => format!("V:{vk}"),
                Action::DelayMs(_) => return Ok(()),
            };
            self.log.borrow_mut().push(e);
            Ok(())
        }
        fn clear_clipboard(&self) -> bool {
            self.log.borrow_mut().push("C".into());
            true
        }
        fn escape_pressed(&self) -> bool {
            self.esc_at.is_some_and(|n| self.log.borrow().len() >= n)
        }
        fn sleep_ms(&self, _: u32) {}
        fn release_modifiers(&self, _: u32, _: u32) {}
        fn can_send_as_key(&self, unit: u16) -> bool {
            self.keyable.encode_utf16().any(|k| k == unit)
        }
        fn send_as_key(&self, unit: u16) -> Result<(), String> {
            self.log.borrow_mut().push(format!("K:{}", String::from_utf16_lossy(&[unit])));
            Ok(())
        }
        fn paste(&self, units: &[u16], _: u32) -> Result<(), String> {
            if self.paste_fails {
                return Err("paste failed".into());
            }
            self.log.borrow_mut().push(format!("P:{}", String::from_utf16_lossy(units)));
            Ok(())
        }
        fn restore_clipboard(&self, units: &[u16]) -> bool {
            self.log.borrow_mut().push(format!("R:{}", String::from_utf16_lossy(units)));
            true
        }
    }

    fn opts(mode: InputMode, fallback: Fallback) -> RunOptions {
        RunOptions {
            text: TextOptions::default(),
            initial_delay_ms: 0,
            char_delay_ms: 0,
            release_timeout_ms: 0,
            max_chars: 10_000,
            files: FilesMode::Paths,
            clear_clipboard: true,
            input: InputChoice { mode, fallback, paste_clear_delay_ms: 100 },
        }
    }
    fn go(m: &Rec, pattern: &str, o: &RunOptions) -> (Outcome, Vec<String>) {
        let segs = pattern::parse(pattern).unwrap();
        let mut buf = SecureBuf::with_capacity(o.max_chars);
        let out = run_with_buf(m, 0, &segs, o, &mut buf);
        assert!(buf.as_units().is_empty());
        (out, m.log.borrow().clone())
    }

    #[test]
    fn unicode_mode_is_unchanged() {
        let m = rec("ab", "ab");
        let (out, log) = go(&m, "{CLIPBOARD}", &opts(InputMode::Unicode, Fallback::Paste));
        assert_eq!(out, Outcome::Completed { actions: 2, fallbacks: 0 });
        assert_eq!(log, ["U:a", "U:b", "C"]);
    }

    #[test]
    fn scancode_mode_falls_back_to_unicode_per_character() {
        let m = rec("a\u{e8}b\u{1F600}", "ab");
        let (out, log) = go(&m, "{CLIPBOARD}", &opts(InputMode::Scancode, Fallback::Unicode));
        assert_eq!(out, Outcome::Completed { actions: 5, fallbacks: 2 });
        assert_eq!(&log[..3], ["K:a", "U:\u{e8}", "K:b"]);
        assert!(log[3].starts_with("U:") && log[4].starts_with("U:"));
        assert_eq!(log[5], "C");
    }

    #[test]
    fn scancode_mode_pastes_consecutive_fallbacks_in_one_block() {
        let m = rec("a\u{e8}\u{e9}b\u{1F600}", "ab");
        let (out, log) = go(&m, "{CLIPBOARD}", &opts(InputMode::Scancode, Fallback::Paste));
        assert_eq!(out, Outcome::Completed { actions: 6, fallbacks: 3 });
        assert_eq!(log, ["K:a", "P:\u{e8}\u{e9}", "K:b", "P:\u{1F600}"]);
    }

    #[test]
    fn paste_mode_pastes_text_parts_and_keeps_template_keys() {
        let m = rec("xy", "");
        let (out, log) = go(&m, "id-{CLIPBOARD}{TAB}ok", &opts(InputMode::Paste, Fallback::Unicode));
        assert!(matches!(out, Outcome::Completed { fallbacks: 0, .. }));
        assert_eq!(log, ["P:id-xy", "V:9", "P:ok"]);
    }

    #[test]
    fn paste_mode_gives_the_text_back_when_the_clipboard_is_kept() {
        let m = rec("xy", "");
        let o = RunOptions { clear_clipboard: false, ..opts(InputMode::Paste, Fallback::Unicode) };
        let (_, log) = go(&m, "{CLIPBOARD}", &o);
        assert_eq!(log, ["P:xy", "R:xy"]);
    }

    #[test]
    fn long_paste_is_split_without_breaking_a_surrogate_pair() {
        let mut text = "a".repeat(PASTE_CHUNK - 2);
        text.push('\u{1F600}');
        text.push_str("bc");
        let m = rec(&text, "");
        let (_, log) = go(&m, "{CLIPBOARD}", &opts(InputMode::Paste, Fallback::Unicode));
        let parts: Vec<&String> = log.iter().filter(|e| e.starts_with("P:")).collect();
        assert_eq!(parts.len(), 2);
        assert!(parts.iter().all(|p| !p.contains('\u{FFFD}')));
        let joined: String = parts.iter().map(|p| &p[2..]).collect();
        assert_eq!(joined, text);
    }

    #[test]
    fn paste_failure_and_abort_wipe_everything() {
        let mut m = rec("xy", "");
        m.paste_fails = true;
        let (out, _) = go(&m, "{CLIPBOARD}", &opts(InputMode::Paste, Fallback::Unicode));
        assert_eq!(out, Outcome::Failed("paste failed".into()));
        let mut m = rec("abcd", "abcd");
        m.esc_at = Some(2);
        let (out, log) = go(&m, "{CLIPBOARD}", &opts(InputMode::Scancode, Fallback::Unicode));
        assert_eq!(out, Outcome::Aborted { after: 2 });
        assert_eq!(log, ["K:a", "K:b"]);
    }
}
