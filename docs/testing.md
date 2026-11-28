# Re:Type – Tests

Run the automated tests on any operating system:

```
cargo test
```

## Automated tests (version 1.1.0): 103 tests, all passing

| Area | Tests | What is covered |
|---|---|---|
| `typing` | 18 | the typing run with a fake backend: modes, abort, length limit, clipboard handling, input modes (scancode, fallback to Unicode or paste, paste blocks, surrogate pairs, clipboard restore) |
| `config` | 17 | loading, defaults, validation and limits of `settings.json`, corrupt and partial files, input-mode rules and their limits |
| `actions` | 11 | building the key actions from text and templates |
| `i18n` | 9 | language files: loading, limits, rejected control characters and changed `{...}` tokens |
| `inputmode` | 8 | wildcard title matching, rule choice, layout identifiers, key planning with fake US and Italian layouts (Shift, AltGr, Caps Lock) |
| `highlight` | 8 | shortcut and pattern marking, key order, local key names |
| `pattern` | 6 | template parser and its limits |
| `safechars` | 6 | safe-character mapping |
| `help` | 4 | Help text structure |
| `hotkey` | 4 | parsing and printing of key combinations, suggestions |
| `secure` | 3 | zeroing of the typing buffer |
| `about`, `log` | 2 + 2 | About text, log writing |
| `tests/i18n_catalogs.rs` | 2 | every built-in language has every text, Help, About and key name |
| `tests/ids.rs` | 1 | control identifiers are unique |
| `tests/licence.rs` | 2 | licence headers and third-party notices |

## Manual tests of input modes (version 1.1.0)

Test page: `re-type/tests/manual/remote-client-emulator.html` (see its README). Scripted runs with screenshots on virtual machines: Windows 11 build 26300 and Windows 10 build 19044, both with the US English layout as the local layout.

| Case | Windows 11 | Windows 10 |
|---|---|---|
| Test page, no rule (Unicode): page drops the text, FAIL | pass | not run (1) |
| Test page, scancode with the layout of the window: text arrives, PASS | pass | not run (1) |
| Test page set to the Italian layout, rule with the Italian layout forced on a US machine: accented and AltGr characters arrive | pass | not run (1) |
| Test page, characters missing from the layout: fallback to Unicode or paste as configured | pass | not run (1) |
| Test page, paste mode: text arrives, clipboard emptied afterwards, kept out of clipboard history | pass | not run (1) |
| Paste mode with "empty the clipboard" off: the previous clipboard text is restored | pass | not run (1) |
| Forced layout not left loaded after the run (layout list unchanged) | pass | not run (1) |
| Ordinary text box, Unicode (no rule): `Ciao àè€ 😀 ok` typed exactly | pass | pass |
| Ordinary text box, scancode rule: same text, characters missing from the US layout sent as Unicode | pass | pass |
| Settings, "Input modes" page: list, Add, mode change (layout disabled for paste), save to `settings.json` | pass | pass |
| Settings closed without saving: `settings.json` unchanged | pass | pass |
| Templates and Input modes lists: name or title only, switched-off entries grayed out (light and dark theme), ticking Enabled updates the row at once | pass | pass |

(1) In the Windows 10 virtual machine Microsoft Edge starts but never opens a window (also with a new profile, without GPU and when started from the shell), so the browser cases ran only on Windows 11. The keystroke path itself (scancodes, Shift, fallback) was checked on Windows 10 in the text box.

Not tested: a real web-based remote desktop client, a remote computer with a layout different from the local one over a real connection, and browsers other than Edge.

## Missing automated tests

- The whole Windows layer (`platform/windows`: clipboard, keystroke injection, global hotkeys, tray, settings window, shortcut and Help fields, target picker, start with Windows, theme) has no automated tests. It was checked by hand on Windows 11 (build 26300) with scripted screenshots; the results are not repeatable by `cargo test`.
- No end-to-end test that types into a real application.
- No tests for display scales above 100 %, elevated target windows and the UAC case, restarting Explorer (tray icon), hotkeys already taken by another program, or screen readers.
- No test of a signed build.
- No coverage measurement: the table above counts tests per module, it does not measure covered lines.
