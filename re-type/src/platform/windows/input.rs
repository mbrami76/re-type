// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Michele Brami

//! Keystroke injection and key state (REQ-FUNC-001, REQ-FUNC-004, REQ-UX-004, REQ-SAFE-001,
//! REQ-FUNC-009).

use crate::actions::Action;
use crate::inputmode::{self, InputMode, KeyPlan, Layout};
use crate::hotkey::{MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN, VK_ESCAPE};
use crate::secure::SecureBuf;
use crate::typing::{Backend, ClipboardRead};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, GetKeyboardLayout, GetKeyboardLayoutList, LoadKeyboardLayoutW, MapVirtualKeyExW,
    MapVirtualKeyW, SendInput, ToUnicodeEx, UnloadKeyboardLayout, VkKeyScanExW, HKL, INPUT, INPUT_0, INPUT_KEYBOARD,
    KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, KEYEVENTF_UNICODE, VK_CAPITAL, VK_CONTROL,
    VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;

/// An unassigned virtual key. Tapping it while Alt or Win is held stops the later release of
/// that key from opening a menu or the Start menu.
const VK_NEUTRAL: u16 = 0xE8;

const EXTENDED: [u16; 14] =
    [0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x28, 0x2C, 0x2D, 0x2E, 0x5B, 0x5C, 0x5D];

/// The Windows typing backend of one run.
pub struct WinBackend {
    /// Characters and keys go out as real key presses (scancode and paste modes).
    scancodes: bool,
    /// Layout that maps characters to keys in scancode mode (the target's, or the rule's).
    layout: HKL,
    /// Layout of the target window, used for Ctrl+V.
    target_layout: HKL,
    /// The rule's layout was not loaded before this run, so it is unloaded afterwards.
    unload: bool,
    /// Window that owns the clipboard while text is pasted (its thread runs a message loop).
    owner: HWND,
}

// SAFETY: the handles are plain identifiers, used from the typing thread only.
unsafe impl Send for WinBackend {}

impl WinBackend {
    /// The backend of 1.0: Unicode keystrokes only.
    pub fn unicode() -> Self {
        WinBackend {
            scancodes: false,
            layout: std::ptr::null_mut(),
            target_layout: std::ptr::null_mut(),
            unload: false,
            owner: std::ptr::null_mut(),
        }
    }

    /// The backend for `mode` typing into `target`. `layout_id` is the rule's keyboard layout
    /// (8 hex digits) or empty for the target's own layout. The local active layout is never
    /// changed. Returns the layout identifier when the rule's layout could not be loaded.
    pub fn new(mode: InputMode, target: HWND, layout_id: &str, owner: HWND) -> (Self, Option<String>) {
        let mut b = Self::unicode();
        b.owner = owner;
        b.scancodes = mode != InputMode::Unicode;
        // SAFETY: plain queries; a null or stale window gives thread 0, the caller's own layout.
        b.target_layout = unsafe { GetKeyboardLayout(GetWindowThreadProcessId(target, std::ptr::null_mut())) };
        b.layout = b.target_layout;
        let mut notice = None;
        if mode == InputMode::Scancode && inputmode::valid_layout_id(layout_id) {
            // SAFETY: the list buffer has the size passed; the layout name is NUL-terminated.
            unsafe {
                let n = GetKeyboardLayoutList(0, std::ptr::null_mut()).max(0) as usize;
                let mut before: Vec<HKL> = vec![std::ptr::null_mut(); n];
                let got = GetKeyboardLayoutList(n as i32, before.as_mut_ptr()).max(0) as usize;
                before.truncate(got);
                let name = super::tray::wide(layout_id);
                // KLF_NOTELLSHELL: not activated, the shell is not told
                let hkl = LoadKeyboardLayoutW(name.as_ptr(), 0x0080);
                if hkl.is_null() {
                    crate::log::info(&format!("input: layout {layout_id} could not be loaded, the window's layout is used"));
                    notice = Some(layout_id.to_string());
                } else {
                    b.unload = !before.contains(&hkl);
                    b.layout = hkl;
                }
            }
        }
        (b, notice)
    }

    fn caps_on() -> bool {
        // SAFETY: plain query of the toggle state.
        unsafe { GetKeyState(i32::from(VK_CAPITAL)) & 1 != 0 }
    }

    fn plan(&self, unit: u16) -> Option<(KeyPlan, u16)> {
        let p = inputmode::plan_key(&WinLayout(self.layout), unit, Self::caps_on())?;
        // SAFETY: plain lookup; MAPVK_VK_TO_VSC_EX gives 0xE0xx for extended keys.
        let scan = unsafe { MapVirtualKeyExW(u32::from(p.vk), 4, self.layout) } as u16;
        (scan & 0xFF != 0).then_some((p, scan))
    }

    /// A key event for `vk`: as a scancode of `hkl` when `scancodes` is on, otherwise as before.
    fn key(&self, vk: u16, up: bool, hkl: HKL) -> INPUT {
        if !self.scancodes {
            return vk_event(vk, up);
        }
        // SAFETY: plain lookup.
        let scan = unsafe { MapVirtualKeyExW(u32::from(vk), 4, hkl) } as u16;
        scan_event(vk, scan, up)
    }
}

impl Drop for WinBackend {
    fn drop(&mut self) {
        if self.unload {
            // SAFETY: unloads only a layout this run loaded and nobody had before.
            unsafe { UnloadKeyboardLayout(self.layout) };
        }
    }
}

/// A key event that carries the scancode (`0xE0xx` for extended keys) and the virtual key.
fn scan_event(vk: u16, scan: u16, up: bool) -> INPUT {
    let mut flags = KEYEVENTF_SCANCODE;
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    if scan & 0xFF00 == 0xE000 || EXTENDED.contains(&vk) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    key_event(vk, scan & 0xFF, flags)
}

/// What a Windows keyboard layout says about characters (REQ-FUNC-009).
struct WinLayout(HKL);

impl Layout for WinLayout {
    fn key_for(&self, unit: u16) -> Option<(u8, u8)> {
        // SAFETY: plain lookup.
        let r = unsafe { VkKeyScanExW(unit, self.0) };
        (r != -1).then_some(((r as u16 & 0xFF) as u8, ((r as u16) >> 8) as u8))
    }

    fn char_of(&self, vk: u8, state: u8, caps: bool) -> Option<u16> {
        let mut keys = [0u8; 256];
        if state & inputmode::SHIFT != 0 {
            keys[usize::from(VK_SHIFT)] = 0x80;
            keys[0xA0] = 0x80;
        }
        if state & inputmode::CTRL != 0 {
            keys[usize::from(VK_CONTROL)] = 0x80;
            keys[0xA2] = 0x80;
        }
        if state & inputmode::ALT != 0 {
            keys[usize::from(VK_MENU)] = 0x80;
            keys[0xA5] = 0x80;
        }
        if caps {
            keys[usize::from(VK_CAPITAL)] = 0x01;
        }
        let mut out = [0u16; 8];
        // SAFETY: the buffers have the sizes passed. Flag 4: the keyboard state (dead keys) is
        // not changed by the query.
        let n = unsafe {
            let scan = MapVirtualKeyExW(u32::from(vk), 0, self.0);
            ToUnicodeEx(u32::from(vk), scan, keys.as_ptr(), out.as_mut_ptr(), out.len() as i32, 4, self.0)
        };
        (n == 1).then_some(out[0])
    }
}

const CLIPBOARD_TIMEOUT_MS: u64 = 4000;

fn key_event(vk: u16, scan: u16, flags: u32) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 } },
    }
}

fn vk_event(vk: u16, up: bool) -> INPUT {
    let mut flags = if up { KEYEVENTF_KEYUP } else { 0 };
    if EXTENDED.contains(&vk) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    // SAFETY: plain lookup.
    let scan = unsafe { MapVirtualKeyW(u32::from(vk), 0) } as u16;
    key_event(vk, scan, flags)
}

fn send_all(events: &[INPUT]) -> Result<(), String> {
    // SAFETY: `events` is a valid array of INPUT structures of the size passed.
    let sent = unsafe { SendInput(events.len() as u32, events.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
    if sent as usize == events.len() {
        Ok(())
    } else {
        Err("Windows refused the keystrokes. The target window may be running as administrator.".into())
    }
}

fn is_down(vk: u16) -> bool {
    // SAFETY: plain query.
    unsafe { GetAsyncKeyState(i32::from(vk)) as u16 & 0x8000 != 0 }
}

const MOD_KEYS: [(u32, u16); 4] =
    [(MOD_CONTROL, VK_CONTROL), (MOD_ALT, VK_MENU), (MOD_SHIFT, VK_SHIFT), (MOD_WIN, VK_LWIN)];

impl Backend for WinBackend {
    /// The read runs on its own thread with a time limit: a program that renders its clipboard
    /// data on demand can block indefinitely, and that must not hang Re:Type (REQ-FUNC-008).
    /// A late result is wiped when the abandoned thread drops its buffer (REQ-SEC-003).
    fn read_clipboard(&self, buf: &mut SecureBuf) -> ClipboardRead {
        let capacity = buf.capacity();
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new().name("clipboard".into()).spawn(move || {
            let mut tmp = SecureBuf::with_capacity(capacity);
            let result = super::clipboard::read(&mut tmp);
            let _ = tx.send((result, tmp)); // if nobody waits any more, `tmp` is dropped (wiped) here
        });
        if spawned.is_err() {
            return ClipboardRead::Busy;
        }
        match rx.recv_timeout(Duration::from_millis(CLIPBOARD_TIMEOUT_MS)) {
            Ok((result, tmp)) => {
                super::clipboard::remember_read();
                if matches!(result, ClipboardRead::Text | ClipboardRead::Files) && buf.fill_from(tmp.as_units()).is_err() {
                    return ClipboardRead::TooLong;
                }
                result
            }
            Err(_) => ClipboardRead::Busy,
        }
    }

    fn send(&self, action: &Action) -> Result<(), String> {
        match *action {
            Action::Unit(u) => send_all(&[
                key_event(0, u, KEYEVENTF_UNICODE),
                key_event(0, u, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP),
            ]),
            Action::Key { mods, vk } => {
                let held: Vec<u16> = MOD_KEYS.iter().filter(|(f, _)| mods & f != 0).map(|(_, k)| *k).collect();
                let l = self.target_layout;
                let mut ev: Vec<INPUT> = held.iter().map(|k| self.key(*k, false, l)).collect();
                ev.push(self.key(vk as u16, false, l));
                ev.push(self.key(vk as u16, true, l));
                ev.extend(held.iter().rev().map(|k| self.key(*k, true, l)));
                send_all(&ev)
            }
            Action::DelayMs(ms) => {
                self.sleep_ms(ms);
                Ok(())
            }
        }
    }

    fn clear_clipboard(&self) -> bool {
        super::clipboard::clear_if_unchanged()
    }

    fn escape_pressed(&self) -> bool {
        is_down(VK_ESCAPE as u16)
    }

    fn sleep_ms(&self, ms: u32) {
        if ms > 0 {
            std::thread::sleep(Duration::from_millis(u64::from(ms)));
        }
    }

    fn can_send_as_key(&self, unit: u16) -> bool {
        self.scancodes && self.plan(unit).is_some()
    }

    /// Shift and AltGr are pressed around the key and always released in the same call, so a
    /// modifier can never stay down (REQ-FUNC-009).
    fn send_as_key(&self, unit: u16) -> Result<(), String> {
        let Some((p, scan)) = self.plan(unit) else { return Err("internal error: no key for the character".into()) };
        let mut mods: Vec<(u16, u16)> = Vec::new();
        if p.altgr {
            mods.push((0xA2, 0x1D)); // Left Ctrl
            mods.push((0xA5, 0xE038)); // Right Alt
        }
        if p.shift {
            mods.push((0xA0, 0x2A)); // Left Shift
        }
        let mut ev: Vec<INPUT> = mods.iter().map(|(vk, sc)| scan_event(*vk, *sc, false)).collect();
        ev.push(scan_event(u16::from(p.vk), scan, false));
        ev.push(scan_event(u16::from(p.vk), scan, true));
        ev.extend(mods.iter().rev().map(|(vk, sc)| scan_event(*vk, *sc, true)));
        send_all(&ev)
    }

    fn paste(&self, units: &[u16], clear_after_ms: u32) -> Result<(), String> {
        let seq = super::clipboard::put_text(self.owner, units)?;
        let l = self.target_layout;
        let ev = [self.key(VK_CONTROL, false, l), self.key(0x56, false, l), self.key(0x56, true, l), self.key(VK_CONTROL, true, l)];
        let sent = send_all(&ev);
        // the target reads the clipboard when it handles Ctrl+V: give it time, then empty it
        self.sleep_ms(clear_after_ms);
        if !super::clipboard::clear_if_still(seq) {
            crate::log::info("paste: clipboard not cleared, it changed meanwhile");
        }
        sent
    }

    fn restore_clipboard(&self, units: &[u16]) -> bool {
        super::clipboard::put_text(self.owner, units).is_ok()
    }

    fn release_modifiers(&self, hotkey_mods: u32, timeout_ms: u32) {
        if hotkey_mods & (MOD_ALT | MOD_WIN) != 0 {
            let _ = send_all(&[key_event(VK_NEUTRAL, 0, 0), key_event(VK_NEUTRAL, 0, KEYEVENTF_KEYUP)]);
        }
        let keys = [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN];
        let end = Instant::now() + Duration::from_millis(u64::from(timeout_ms));
        while Instant::now() < end {
            if !keys.iter().any(|k| is_down(*k)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        // the user is still holding them: release them logically so typing is not turned into shortcuts
        let stuck: Vec<INPUT> = keys.iter().filter(|k| is_down(**k)).map(|k| vk_event(*k, true)).collect();
        if !stuck.is_empty() {
            let _ = send_all(&stuck);
        }
    }
}
