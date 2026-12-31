# Changelog

Version numbers follow [Semantic Versioning](https://semver.org): MAJOR.MINOR.PATCH.
- MAJOR: breaks compatibility (projects or command-line options).
- MINOR: new features and reworked ones.
- PATCH: fixes and reliability only, nothing new.

## 0.4.0 (unreleased)

### Redesigned window
- The look follows the system: accent colour, light or dark, and control shapes of macOS, Windows or Linux. View menu: same as the system, light or dark. The former "Aqua" and "Graphite" choices become "same as the system" and "dark".
- The table puts the name, value, unit and trend first. In Simple mode, fields look like plain text until hovered; only errors carry a mark.
- Clicking a row opens a panel on the right: value, trend, every reading of its registers, bits and settings. It replaces the readings window. Unlikely readings are greyed (a hint, not a verdict).
- Outside the live view, the registers after the row are read only on request ("Also read the next registers").
- The link card becomes one line of small cells, one per recent exchange; a click opens the "Link" panel.
- One toolbar per device, which shows the selection tools when two or more rows are selected.
- "Write" becomes "Read-only" / "Writing on", so the button always states the current mode.
- Simple / Expert / Custom buttons stay visible above the table; the last choice is kept for the next start. They can be hidden from the View menu, where the columns of the Custom mode are picked too. Simple is the default for new installations.
- macOS: the menus are in the menu bar at the top of the screen, with the usual Regbee and Window menus.
- Buttons and fields in the small panels ("Select", "Groups") look like buttons and fields, and an arrow marks the buttons that open a panel.
- An empty table and an empty project suggest the first steps.
- Serial adapters plugged in or removed while Regbee runs are noticed by themselves, without going through the scan. The port lists only show the USB adapters plugged in ("all ports" shows the rest).

## 0.3.0

### Device profiles
- A library of profiles shared by every project: a table and its groups, with manufacturer, model, firmware and source.
- New "Device profiles" window (Tools): search, apply, import, export, delete. Applying a profile first lists the rows it will add and skip.
- They replace the table templates. Templates saved in a project are still listed, and can be copied to the library.
- `regbee verify` also accepts a profile.

### Trends
- "Trend" column: a curve of the values read for each row (Expert and Custom modes).
- Click to enlarge: values on hover, CSV export. The last 300 points are kept, in memory only.

### Bits
- A "Bit" column replaces "Signal": tick it to show bits instead of a number, all of them or a single one (one row per function, e.g. bit 3 of a status word).
- Writing a single bit reads the register again just before, so the other bits are kept.

### Readings of a row
- The window reads up to 4 registers from the row's address, so a 16-bit row can be looked at, and switched to, 32 or 64 bits.

### Scan
- Pairs of registers that read like a 32-bit float are pointed out; adding them as one row is opt-in.
- What answers is compared with the profiles shipped with Regbee (never with your own). None is shipped yet.

### Table rows
- Several rows can be selected: check boxes, click / Shift / Cmd on a row, or by zone, address range, name, group, value 0 or read error.
- Delete the selection at once (Delete key); confirmation above 10 rows, and the deletion can be undone (Cmd / Ctrl+Z).
- Deleting a row no longer clears the values read on the other rows.
- The read-back after a write waits up to 1 s before reporting a difference: a PLC may confirm a write and apply it at its next cycle.
- Sort by clicking a column title (display only; the saved order is unchanged).
- "Group" shows one foldable band per group, rows without a group last.
- The "Write" and "×" buttons of each row are gone: with writing enabled, writable values are underlined and clicked directly; rows are deleted through the selection.
- The comparison stars and the "Compare" button are gone too: select rows, then "Compare before / after" (also in the Tools menu).
- With writing enabled, clicking a bit of a word, a single-bit value or a coil asks for confirmation and writes it.

### Fix
- Writing to slave address 0 (broadcast, serial or RTU over TCP) no longer waits for an answer and reports a failure: the frame is sent, followed by the 200 ms turnaround pause. No read-back is offered.
- The result messages of the write window are no longer cut off: they wrap onto several lines.

### Compatibility
- Projects and profiles made before open as they are. A project with single-bit rows opened in Regbee 0.2 shows them as whole words.
- CSV tables gain a `bit` column.

## 0.2.2

### Fixes
- Writes: the device's confirmation is now checked. FC05 and FC06 must echo the request, FC16 its address and quantity. Any other answer is reported as "inconsistent write confirmation" instead of a confirmed write.
- FC16: fewer than 1 or more than 123 registers is refused before anything is sent (the frame used to be malformed above 127).
- `probe --allow-write`: the test now fails ("value not written") when the value read back is not the one written. It only checked that the old value had been restored.
- Simulator: RTU over TCP now handles FC16, FC05 refuses values other than FF00 / 0000 (exception 03), and an FC16 near address 0xFFFF no longer wraps around.
- Scan: a worker thread that panics no longer makes the whole scan lose its results.

### Tests
- New unit tests for `protocol` (CRC-16/MODBUS reference vectors, frames, exceptions, write confirmation, device identification), `sim` and `verify`, and an end-to-end FC05 / FC06 / FC16 test on TCP and RTU over TCP.

### Documentation
- [Hardware test procedure](docs/hardware-tests.md), with the "tested with" table.

## 0.2.1

### Fixes
- Values with a scale or an offset no longer show binary rounding artefacts (8.7, not 8.700000000000001). This applies to the exchange table, the value expected after a write, and the decoder's table of formats.

### Documentation
- New README screenshots, in English and French, in light and dark themes.

## 0.2.0

### Install
- Installers instead of bare executables:
  - macOS: a disk image (`.dmg`) with Regbee.app, for Apple silicon and Intel.
  - Windows: an installer (`setup.exe`) with a Start menu entry and an uninstaller. It needs no administrator rights.
  - Linux: a `.deb` package and an AppImage.
  - The `.tar.gz` / `.zip` archives are still available.
- App icon in the Dock, the taskbar and the application menus.
- Windows: the app no longer opens a console window.
- Linux: the binaries are built on Ubuntu 22.04, so they also run on older distributions (glibc 2.35).
- `SHA256SUMS` also covers the installers.

### Device scan
- New "Find devices" window:
  - Network (TCP) or serial port (RTU) mode.
  - Live estimate of the number of attempts and of the duration.
  - Progress bar, and a stop button during the scan.
- Found devices are no longer added automatically: tick the ones you want, then "Add the selection".
- Optional read of each found device's table, by ranges (`0-100, 3000-3200`, hex accepted). A map shows the readable and the non-zero addresses.
- Only non-zero registers are offered for the table: no more hundreds of rows at 0.
- Serial port list:
  - It shows the name of the USB adapter (e.g. "Moxa Inc. UPort 1150").
  - Bluetooth ports, debug consoles and the duplicate `/dev/tty.*` ports of macOS are hidden ("all ports" option).

### Exchange table scan
- "Scan the device table" opens a window:
  - Refine options: address range, zones, number of reads, pause between requests, exact or fast precision.
  - Start, pause, resume or stop (what was read is kept), with a progress bar.
  - "Read again now" to see which values change.
- The found addresses are listed with a confidence clue (weak, possible, likely, strong) and its reasons:
  - the device refuses other addresses of the zone;
  - non-zero value;
  - changing value.
- A zero or stable value is shown, not hidden: it can be a constant, a stable measurement or an unused register. You tick what goes into the table.

### RS-485 / RTU
- The t3.5 silence between RTU frames is respected.
- Free byte format: 7 or 8 data bits, no / even / odd parity, 1 or 2 stop bits (e.g. 8N2).
- The USB adapter name is shown in the device list and in the status bar.

### Exchange table and tools
- "Signal" column: Analog, or digital (bits) with a bit-by-bit view.
- New hex frame decoder, with a bit grid.

### Interface
- Revisited Aqua theme, light and dark.
- Dialogs open as real separate windows, which can be moved outside the app.
- The app and the command line follow the system language (French or English), also when started from the Finder, the Dock or the Start menu.
- English punctuation in the English interface. CSV headers follow the language.
- The command-line help (`--help`) is in English.

### Fixes
- The reconnection counter no longer goes up at each "Read once".
- Comparison of readings fixed.
- "Groups" menu:
  - Clicking the name of a group or its colour closed the menu. The colour is now chosen from a palette.
  - Renaming a group no longer moves rows without a group into it.
- Addresses starting at 1: the table scan, its quick ranges, the raw readings window and the write dialog now show the same numbers as the table.
- Small dialogs no longer repaint continuously (CPU use on Windows).
- Importing a CSV file that only holds comments no longer crashes the app.
- macOS: when the system blocks the local network, the message says where to allow Regbee.
- The device toolbar wraps onto two lines in a narrow window instead of being cut off.
- The help shows the current button names.

### Compatibility
- Projects created with a 0.1.x version open in 0.2.0.
- A project saved with 0.2.0, then opened again with a 0.1.x version, can lose the new settings (Signal column, byte format).
