# Manual test: remote client emulator

`remote-client-emulator.html` is a single self-contained page (no network, no external files) that behaves like a web-based remote desktop client. Such clients forward each keyboard event as a scancode, taken from the event's physical key code (`KeyboardEvent.code` / `keyCode`). Events that carry a character but no key code are dropped.

That is exactly what happens to keystrokes injected as Unicode characters (`SendInput` with `KEYEVENTF_UNICODE`, delivered as `VK_PACKET`): the browser sees `key` set, but `code` empty and `keyCode` 0, 229 or 231.

## How to use it

1. Open the file in Edge, Chrome or Firefox on Windows (double-click it).
2. Type the text you will send into **Expected text**, and copy the same text to the clipboard.
3. Click the dark **Remote screen** area so that it has the keyboard focus.
4. Press the Re:Type hotkey (or use *Pick target and type…* on the remote screen).
5. Read the verdict:
   - **PASS**: the remote screen shows exactly the expected text and no key event was dropped.
   - **FAIL**: characters were dropped (the log shows `DROPPED … empty code` or `keyCode 231`), or the text differs. Dropped keys that carry no character (for example the release of the hotkey's modifiers when they were pressed by a script) are counted separately and do not fail the test.

**Reset** clears the screen, counters and log.

## Options

- **Strict** (on by default): also drops events with `keyCode` 0, 229 or 231 or `key` "Unidentified", as the strictest clients do.
- **Accept paste**: when on, a paste (Ctrl+V or the context menu) is accepted and added to the screen; when off it is dropped and counted as rejected, as clients that block the clipboard do.
- **Remote keyboard layout**: *Same as this computer* shows what the local layout produces (`event.key`). *US* or *Italian* rebuild each character from the physical key only (`event.code` plus Shift, AltGr and Caps Lock), as a remote computer with that layout would. Use it to test the per-application layout override and to see a layout mismatch.

## Expected results

| Re:Type input mode | Expected verdict |
|---|---|
| Unicode (the current default) | FAIL: every character is dropped |
| Scancode | PASS for characters of the active keyboard layout (letters, digits, Shift and AltGr characters); characters outside the layout fall back to Unicode and are dropped |
| Paste, with **Accept paste** on | PASS |
| Paste, with **Accept paste** off | FAIL (paste dropped) |
| Manual typing on the keyboard | PASS |
| Scancode, layout override = remote layout (e.g. both Italian) | PASS |
| Scancode, layout override different from the emulated remote layout (e.g. override Italian, remote US; text `a@è`) | FAIL: layout mismatch, the screen shows `a[` |
| Scancode, character missing in the override layout (e.g. `è` with US) | that character falls back to the rule's fallback mode (Unicode: dropped; paste with **Accept paste** on: PASS) |

With *Same as this computer* the page shows what the local layout produces. A real remote session uses the layout of the remote computer: choose it in **Remote keyboard layout** to emulate it. Press **Reset** after changing the layout.
