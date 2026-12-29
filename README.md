# Nano PAD 2 Controller Editor

A Rust editor for the Korg nanoPAD2 MIDI controller. Connect to the device over
MIDI, receive its scene set and global parameters, edit the 16 trigger pads and
global settings, then write the changes back to the device.

This is a direct port of the original Java Swing application, including the
window layout, labels and SysEx behaviour. The UI is built with
[xilem](https://github.com/linebender/xilem) and mirrors the Java frame:

![Image of GUI](gui.png "Main Window")

## Dependencies

A recent Rust toolchain (edition 2024). On Linux the ALSA development libraries
are required by `midir`; X11 development libraries are required by the
`winit`/`vello` stack used by xilem:

```bash
# Debian / Ubuntu
sudo apt install libasound2-dev libxkbcommon-dev libwayland-dev pkg-config
```

## Build

```bash
cargo build --release
```

The binary is produced at `target/release/nanopad2-controller`.

## Run

```bash
cargo run --release
```

On startup the editor searches for MIDI input and output ports whose names
contain `nanoPAD2`, connects to them, and automatically receives the full
scene set: each of the four scenes is selected, dumped and stored, then the
device returns to scene 1 and the global parameters are requested. When the
connection and handshaking succeed the status bar reads
`Received global data | Idle`.

- The device is reconnected automatically if it disappears (search retried
  every 3 seconds).
- SysEx jobs are queued one at a time with a 2 second response timeout;
  ACK/NAK, Write Completed/Write Error and Scene Change notifications are all
  handled, as specified in the nanoPAD2 MIDI implementation.
- To trace the raw SysEx traffic for debugging, set `NANOPAD2_SYSEX_LOG=1`.
- The editor works without a device attached, so scene sets can be created,
  edited and saved to JSON offline.

## Using the application

### Top of the window

- **Scene** (radio buttons `Scene 1` to `Scene 4`): selects the scene shown and
  edited by the rest of the window, and sends a Scene Change Request to the
  device. Scene Change messages broadcast by the device (e.g. when the physical
  scene button is pressed) update this selection automatically.
- **NanoPAD 2**: a live picture of the controller.
  - The combobox at its top (`MIDI Channel`, `Assign Type`, `Pad Behaviour`,
    `Note/CC/Prog Number 1..4`, `Gate Arp Enable`, `Touch Scale Gate Arp
    Enable`) chooses which trigger-pad parameter the 16 pad buttons display.
  - The black rectangle represents the X-Y touch surface.
  - The 2x8 grid shows all trigger pads and their selected parameter; clicking
    a pad selects it for editing and switches to the **Control** tab.

### Menus

- **File**: New, Open, Save, Save as, Load Scene Data, Save Scene Data -
  scene sets and single scenes are stored as JSON at the path entered on the
  **Browse** tab.
- **Edit**: present for parity with the Java original; its items were stubs
  there and are shown disabled here.
- **Communicate**: Receive Scene Set, Write Scene Set, Receive Scene Data,
  Write Scene Data and Send Global Data - these queue SysEx jobs against the
  connected device.
- **Help**: About (a stub in the Java original as well, shown disabled here).

### Tabs

- **Browse**: the file-path used by the File menu plus save/load buttons
  (stands in for the Java embedded file chooser).
- **Control**: edit the selected trigger pad. Pick a pad in the list (or by
  clicking it in the NanoPAD 2 panel) and set:
  - `Midi Channel` (1-16 or Global) and `Gate Arp Enable`
  - `Assign Type` (NoAssign, ControlChange, Note, ProgramChange) and
    `Touch Scale Gate Arp Enable`
  - `Pad Behaviour` (checkbox checked = Momentary, unchecked = Toggle)
  - `Note/CC/Prog number 1-4` (0-127, with note names; `---` for unset)
- **Global**: device-wide parameters in four sub-tabs, laid out like the Java
  `JTabbedPane`:
  - **Common**: global MIDI channel, velocity curve, constant velocity value,
    BPM, MIDI clock
  - **X-Y Pad**: MIDI channel, X/Y axis assign type, CC numbers, polarity,
    touch enable, touch CC number and on/off values
  - **Touch Scale**: MIDI channel, note-on velocity, Y-axis CC enable/number/
    polarity, gate speed
  - **User Scale**: scale length and the 12 note offsets
- **Preferences**: MIDI port selection and miscellaneous options. These mirror
  the Java preferences panel; port names are indicative as the Rust port
  auto-detects the device.

### Status bar

Shows the last activity or error (e.g. `Received scene 3`, `Device responded
NAK`, `Device did not respond (timeout)`) and whether the MIDI worker is busy.

## Tests

```bash
cargo test
```

Tests cover the SysEx protocol (scene/global dump round-trips against the
documented byte layout, request framing, response classification, parsing on
any global MIDI channel) and the scrollable combobox popup widget.

## Project Layout

| Module | Purpose |
| ------ | ------- |
| `src/domain.rs` | Data model: `TriggerPad`, `Scene`, `GlobalParameters`, `SceneSet` and their enums |
| `src/protocol.rs` | Korg SysEx message construction and parsing (`wmidi`) |
| `src/midi.rs` | MIDI I/O, device auto-detection and the SysEx job queue on a worker thread (`midir`) |
| `src/selector.rs` | Xilem view integration for Masonry's `Selector` (combobox) widget, with a custom scrollable popup subwindow |
| `src/ui.rs` | Declarative GUI built with `xilem`, laid out to match the Java original |
| `src/main.rs` | Wires the shared state, MIDI worker and UI together |

## Crates

- [wmidi](https://crates.io/crates/wmidi) - MIDI message parsing
- [midir](https://crates.io/crates/midir) - cross-platform MIDI I/O
- [xilem](https://crates.io/crates/xilem) - Rust GUI framework (with [masonry](https://crates.io/crates/masonry))
- [serde](https://crates.io/crates/serde) / [serde_json](https://crates.io/crates/serde_json) - JSON scene set files
