// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Michele Brami

//! Input modes chosen per application by window title (REQ-FUNC-009), independent of the
//! operating system so that matching, validation and key planning are unit-tested everywhere.
//!
//! Some web-based remote desktop clients forward only keyboard events that carry a physical
//! key code. Characters sent as Unicode keystrokes have none, so they are dropped there. For
//! such windows the user can choose real key presses (scancodes, mapped with a chosen keyboard
//! layout) or paste.

/// How the characters of a run are sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputMode {
    /// Unicode keystrokes, independent of the keyboard layout (the default, as in 1.0).
    Unicode,
    /// Real key presses (scancodes) for every character the keyboard layout has.
    Scancode,
    /// The text is put on the clipboard and pasted with Ctrl+V.
    Paste,
}

impl InputMode {
    pub const ALL: [InputMode; 3] = [Self::Unicode, Self::Scancode, Self::Paste];
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unicode => "unicode",
            Self::Scancode => "scancode",
            Self::Paste => "paste",
        }
    }
    pub fn parse_name(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.as_str() == s)
    }
}

/// What happens, in scancode mode, to a character that the keyboard layout cannot produce.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fallback {
    Unicode,
    Paste,
}

impl Fallback {
    pub const ALL: [Fallback; 2] = [Self::Unicode, Self::Paste];
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unicode => "unicode",
            Self::Paste => "paste",
        }
    }
    pub fn parse_name(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.as_str() == s)
    }
}

/// One entry of the list of known applications.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputRule {
    pub enabled: bool,
    /// Window title pattern: `*` is any text, `?` one character, letter case is ignored.
    pub title: String,
    pub mode: InputMode,
    /// Keyboard layout of the remote computer as a Windows layout identifier (8 hex digits),
    /// or empty for the current layout of the target window. Used in scancode mode only.
    pub layout: String,
    pub fallback: Fallback,
}

impl Default for InputRule {
    fn default() -> Self {
        InputRule { enabled: true, title: String::new(), mode: InputMode::Scancode, layout: String::new(), fallback: Fallback::Unicode }
    }
}

pub const MAX_RULES: usize = 50;
pub const MAX_TITLE_CHARS: usize = 260;
pub const PASTE_CLEAR_DELAY_RANGE: (u32, u32) = (100, 5_000);

/// The mode used for one run: what the run needs to know, without the window title.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputChoice {
    pub mode: InputMode,
    pub fallback: Fallback,
    /// How long a paste is left on the clipboard before it is emptied.
    pub paste_clear_delay_ms: u32,
}

impl Default for InputChoice {
    fn default() -> Self {
        InputChoice { mode: InputMode::Unicode, fallback: Fallback::Unicode, paste_clear_delay_ms: 500 }
    }
}

/// Common keyboard layouts offered in the settings: Windows layout identifier and English name.
pub const COMMON_LAYOUTS: &[(&str, &str)] = &[
    ("00000409", "US"),
    ("00020409", "United States-International"),
    ("00000809", "United Kingdom"),
    ("00000410", "Italian"),
    ("0000040C", "French"),
    ("0000080C", "Belgian French"),
    ("00000407", "German"),
    ("00000807", "Swiss German"),
    ("0000100C", "Swiss French"),
    ("0000040A", "Spanish"),
    ("00000816", "Portuguese"),
    ("00000416", "Portuguese (Brazil ABNT)"),
    ("00000413", "Dutch"),
    ("0000041D", "Swedish"),
    ("00000406", "Danish"),
    ("00000414", "Norwegian"),
    ("0000040B", "Finnish"),
    ("00000415", "Polish (Programmers)"),
];

/// True for a Windows keyboard layout identifier: exactly 8 hexadecimal digits.
pub fn valid_layout_id(s: &str) -> bool {
    s.len() == 8 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn fold(c: char) -> char {
    // simple case folding is enough for window titles
    c.to_lowercase().next().unwrap_or(c)
}

/// Whole-title wildcard match: `*` any text (also none), `?` exactly one character, letter case
/// ignored (REQ-FUNC-009).
pub fn wildcard_match(pattern: &str, title: &str) -> bool {
    let p: Vec<char> = pattern.chars().map(fold).collect();
    let t: Vec<char> = title.chars().map(fold).collect();
    // iterative matcher with one backtrack point: linear in practice, never exponential
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star: Option<(usize, usize)> = None;
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || (p[pi] != '*' && p[pi] == t[ti])) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some((pi, ti));
            pi += 1;
        } else if let Some((sp, st)) = star {
            pi = sp + 1;
            ti = st + 1;
            star = Some((sp, st + 1));
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|c| *c == '*')
}

/// The first enabled rule whose pattern matches the title, with its index.
pub fn choose<'a>(rules: &'a [InputRule], title: &str) -> Option<(usize, &'a InputRule)> {
    rules.iter().enumerate().find(|(_, r)| r.enabled && wildcard_match(&r.title, title))
}

/// Problems of one rule, ready to show to the user. Empty means valid.
pub fn rule_errors(r: &InputRule) -> Vec<String> {
    let mut e = Vec::new();
    let n = r.title.chars().count();
    if r.title.trim().is_empty() {
        e.push("the window title pattern is empty".to_string());
    } else if r.title.chars().all(|c| c == '*' || c == '?' || c.is_whitespace()) {
        e.push("the window title pattern has only wildcards and would match every window".to_string());
    }
    if n > MAX_TITLE_CHARS {
        e.push(format!("the window title pattern is longer than {MAX_TITLE_CHARS} characters"));
    }
    if r.title.chars().any(char::is_control) {
        e.push("the window title pattern contains control characters".to_string());
    }
    if !r.layout.is_empty() && !valid_layout_id(&r.layout) {
        e.push("the keyboard layout must be 8 hexadecimal digits, such as 00000409".to_string());
    }
    e
}

// ---- key planning for scancode mode -------------------------------------------------------

/// Shift states of a key as reported by the layout (the high byte of `VkKeyScanEx`).
pub const SHIFT: u8 = 1;
pub const CTRL: u8 = 2;
pub const ALT: u8 = 4;

/// What a keyboard layout can tell about a character; supplied by the platform layer, faked in
/// tests.
pub trait Layout {
    /// `(virtual key, shift state)` for the character, or `None` if no key produces it.
    fn key_for(&self, unit: u16) -> Option<(u8, u8)>;
    /// The character that the key gives with these modifiers and the Caps Lock state, or `None`
    /// (no character, several characters, or a dead key).
    fn char_of(&self, vk: u8, state: u8, caps: bool) -> Option<u16>;
}

/// A character that can be sent as real key presses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyPlan {
    pub vk: u8,
    pub shift: bool,
    /// Ctrl+Alt, sent as Left Ctrl and Right Alt like a real AltGr key.
    pub altgr: bool,
}

/// How to type `unit` with real key presses on `layout`, or `None` if the layout cannot produce
/// it with Shift and AltGr only. The result is checked against the layout with the current Caps
/// Lock state, so that Caps Lock and dead keys never give a wrong character (REQ-FUNC-009).
pub fn plan_key(layout: &dyn Layout, unit: u16, caps: bool) -> Option<KeyPlan> {
    if (0xD800..=0xDFFF).contains(&unit) || unit < 0x20 {
        return None; // surrogates and control characters are never mapped to keys
    }
    let (vk, state) = layout.key_for(unit)?;
    let mods = state & (CTRL | ALT);
    if state & !(SHIFT | CTRL | ALT) != 0 || (mods != 0 && mods != CTRL | ALT) {
        return None; // Ctrl or Alt alone would be a shortcut; other states are not supported
    }
    let altgr = mods == CTRL | ALT;
    // Caps Lock can invert Shift for some keys: try the reported state, then the other Shift
    for shift in [state & SHIFT != 0, state & SHIFT == 0] {
        let s = if shift { SHIFT } else { 0 } | mods;
        if layout.char_of(vk, s, caps) == Some(unit) {
            return Some(KeyPlan { vk, shift, altgr });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(title: &str, mode: InputMode, enabled: bool) -> InputRule {
        InputRule { enabled, title: title.into(), mode, ..InputRule::default() }
    }

    #[test]
    fn wildcards() {
        assert!(wildcard_match("*Remote*", "My remote desktop - Edge"));
        assert!(wildcard_match("abc", "ABC"));
        assert!(!wildcard_match("abc", "abcd"));
        assert!(wildcard_match("a?c", "abc"));
        assert!(!wildcard_match("a?c", "ac"));
        assert!(wildcard_match("*", ""));
        assert!(!wildcard_match("?", ""));
        assert!(wildcard_match("*a*b*c*", "xxaxxbxxcxx"));
        assert!(!wildcard_match("*a*b*c*", "xxaxxcxxbxx"));
        assert!(wildcard_match("È*", "èlite"));
        assert!(wildcard_match("*desk", "remote desk"));
        let long: String = "a".repeat(5000);
        assert!(!wildcard_match("*a*a*a*b", &long));
    }

    #[test]
    fn first_enabled_match_wins() {
        let rules = vec![
            rule("*console*", InputMode::Paste, false),
            rule("*console*", InputMode::Scancode, true),
            rule("*", InputMode::Paste, true),
        ];
        assert_eq!(choose(&rules, "Web console").map(|(i, r)| (i, r.mode)), Some((1, InputMode::Scancode)));
        assert_eq!(choose(&rules, "Notepad").map(|(i, _)| i), Some(2));
        assert!(choose(&rules[..2], "Notepad").is_none());
        assert!(choose(&[], "anything").is_none());
    }

    #[test]
    fn rule_validation() {
        assert!(rule_errors(&rule("*desk*", InputMode::Scancode, true)).is_empty());
        assert!(!rule_errors(&rule("", InputMode::Scancode, true)).is_empty());
        assert!(!rule_errors(&rule("* ?", InputMode::Scancode, true)).is_empty());
        assert!(!rule_errors(&rule(&"x".repeat(261), InputMode::Scancode, true)).is_empty());
        assert!(!rule_errors(&rule("a\u{7}b", InputMode::Scancode, true)).is_empty());
        let mut r = rule("x", InputMode::Scancode, true);
        r.layout = "0409".into();
        assert!(!rule_errors(&r).is_empty());
        r.layout = "0000040c".into();
        assert!(rule_errors(&r).is_empty());
        assert!(COMMON_LAYOUTS.iter().all(|(id, _)| valid_layout_id(id)));
    }

    #[test]
    fn names_round_trip() {
        for m in InputMode::ALL {
            assert_eq!(InputMode::parse_name(m.as_str()), Some(m));
        }
        for f in Fallback::ALL {
            assert_eq!(Fallback::parse_name(f.as_str()), Some(f));
        }
        assert_eq!(InputMode::parse_name("Scancode"), None);
    }

    /// A tiny fake layout: (unit, vk, state) entries; Caps Lock inverts Shift on letters; one dead key.
    struct Fake {
        keys: Vec<(char, u8, u8)>,
        dead: Option<(u8, u8)>,
    }
    impl Layout for Fake {
        fn key_for(&self, unit: u16) -> Option<(u8, u8)> {
            self.keys.iter().find(|(c, _, _)| *c as u32 == u32::from(unit)).map(|(_, vk, s)| (*vk, *s))
        }
        fn char_of(&self, vk: u8, state: u8, caps: bool) -> Option<u16> {
            if self.dead == Some((vk, state)) {
                return None;
            }
            let letter = vk.is_ascii_uppercase();
            let state = if caps && letter { state ^ SHIFT } else { state };
            self.keys.iter().find(|(_, v, s)| *v == vk && *s == state).map(|(c, _, _)| *c as u16)
        }
    }

    fn us() -> Fake {
        Fake { keys: vec![('a', b'A', 0), ('A', b'A', SHIFT), ('@', b'2', SHIFT), ('2', b'2', 0), ('[', 0xDB, 0)], dead: None }
    }
    fn it() -> Fake {
        Fake {
            keys: vec![('a', b'A', 0), ('A', b'A', SHIFT), ('@', 0xC0, CTRL | ALT), ('è', 0xBA, 0), ('[', 0xBA, CTRL | ALT), ('2', b'2', 0), ('^', 0xDD, SHIFT)],
            dead: None,
        }
    }

    #[test]
    fn plans_letters_shift_and_altgr() {
        assert_eq!(plan_key(&us(), 'a' as u16, false), Some(KeyPlan { vk: b'A', shift: false, altgr: false }));
        assert_eq!(plan_key(&us(), 'A' as u16, false), Some(KeyPlan { vk: b'A', shift: true, altgr: false }));
        assert_eq!(plan_key(&us(), '@' as u16, false), Some(KeyPlan { vk: b'2', shift: true, altgr: false }));
        assert_eq!(plan_key(&it(), '@' as u16, false), Some(KeyPlan { vk: 0xC0, shift: false, altgr: true }));
    }

    #[test]
    fn the_same_text_gives_different_keys_per_layout() {
        let at_us = plan_key(&us(), '@' as u16, false).unwrap();
        let at_it = plan_key(&it(), '@' as u16, false).unwrap();
        assert_ne!(at_us, at_it);
        assert_eq!(plan_key(&us(), 'è' as u16, false), None);
        assert!(plan_key(&it(), 'è' as u16, false).is_some());
    }

    #[test]
    fn caps_lock_is_compensated() {
        assert_eq!(plan_key(&us(), 'a' as u16, true), Some(KeyPlan { vk: b'A', shift: true, altgr: false }));
        assert_eq!(plan_key(&us(), 'A' as u16, true), Some(KeyPlan { vk: b'A', shift: false, altgr: false }));
        assert_eq!(plan_key(&us(), '@' as u16, true), Some(KeyPlan { vk: b'2', shift: true, altgr: false }));
    }

    #[test]
    fn dead_keys_surrogates_controls_and_shortcut_states_fall_back() {
        let mut l = it();
        l.dead = Some((0xDD, SHIFT));
        assert_eq!(plan_key(&l, '^' as u16, false), None);
        assert_eq!(plan_key(&us(), 0xD83D, false), None);
        assert_eq!(plan_key(&us(), 0xDE00, false), None);
        assert_eq!(plan_key(&us(), 0x0A, false), None);
        let ctrl_only = Fake { keys: vec![('x', b'X', CTRL)], dead: None };
        assert_eq!(plan_key(&ctrl_only, 'x' as u16, false), None);
        let odd = Fake { keys: vec![('y', b'Y', 8)], dead: None };
        assert_eq!(plan_key(&odd, 'y' as u16, false), None);
        assert_eq!(plan_key(&us(), 'z' as u16, false), None);
    }
}
