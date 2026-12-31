# Regbee

**English** · [Français](README.fr.md)

An open-source **Modbus register explorer** written in Rust, for Linux, macOS and Windows. A graphical window to explore a device, a command line to automate.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/main-dark.png">
  <img alt="Regbee: main window, live view and link status" src="docs/main-light.png">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/raw-dark.png">
  <img alt="Regbee: every reading of a row's raw registers" src="docs/raw-light.png">
</picture>

## Why Regbee?

Exploring an unknown Modbus device usually means juggling an old Windows-only tool, a few half-finished scripts and a calculator to guess the byte order. Regbee puts it all in one small, free, cross-platform program:

- **Find and connect**: Modbus TCP, RTU over TCP (gateways) and serial RTU (RS-485 / USB), with a step-by-step “Add a device” wizard and network / serial scans.
- **Decode in one click**: click a row's raw value to see the same registers read every way (16/32/64-bit, signed / unsigned / float, ASCII, every byte order), then pick the right one.
- **See the link's health**: live response time (average / max), success rate over the last 20 requests, an “unstable link” alert, and the last error.
- **Reuse your work**: import / export tables as CSV, export timestamped reports (CSV, JSON, text), replay a read plan from the command line.

> ⚠ Regbee reads by default. Writing is disabled device by device and asks for explicit confirmation. **Never write on production equipment**: use a test device or the simulator. Writing (FC05 / FC06 / FC16) has not been proven on real hardware yet.

## Install

Download the file for your system from the [Releases page](https://github.com/Tsau5646/Regbee/releases):

| System | File | How |
|---|---|---|
| **macOS** 11 or later, Apple silicon and Intel | `Regbee-…-macos-universal.dmg` | Open it and drag **Regbee** onto **Applications**. |
| **Windows** 10 / 11, 64-bit | `Regbee-…-windows-x64-setup.exe` | Run it: Start menu entry, optional desktop icon, uninstall from Settings › Apps. No administrator rights needed. |
| **Linux** Debian, Ubuntu, Mint… | `regbee_…_amd64.deb` | `sudo apt install ./regbee_…_amd64.deb`: Regbee appears in the applications menu. |
| **Linux** other distributions | `Regbee-…-x86_64.AppImage` | Make it executable (`chmod +x Regbee-*.AppImage`), then open it. |

The `.tar.gz` / `.zip` archives still hold the bare executables, `regbee-gui` (window) and `regbee` (command line), with nothing to install.

### First launch

Regbee is not signed with a paid Apple or Microsoft certificate yet, so the system asks for a confirmation once:

- **macOS**: macOS first says it cannot verify Regbee. Close that message, open **System Settings › Privacy & Security**, scroll down to **Security** and click **Open Anyway** next to Regbee, then confirm. (Up to macOS 14, right-click Regbee › Open also works.) In a terminal, `xattr -dr com.apple.quarantine /Applications/Regbee.app` does the same.
  The first time Regbee reaches a device on your network, macOS asks to allow **local network** access: click **Allow**, otherwise TCP devices stay out of reach (to change it later: System Settings › Privacy & Security › Local Network).
- **Windows**: SmartScreen shows “Windows protected your PC”: click **More info** › **Run anyway**.
- **Linux**: for a serial port (USB RS-485 adapter), add yourself to the `dialout` group (`sudo usermod -aG dialout $USER`, then log out and back in). The window needs a graphics driver (Vulkan or OpenGL), present on any desktop.

### Command-line tool

The `regbee` command-line tool comes with the app:

- **macOS**: `/Applications/Regbee.app/Contents/MacOS/regbee`. To type just `regbee`: `sudo mkdir -p /usr/local/bin && sudo ln -s /Applications/Regbee.app/Contents/MacOS/regbee /usr/local/bin/regbee`.
- **Windows**: `regbee.exe`, in the installation folder (`%LOCALAPPDATA%\Programs\Regbee` by default).
- **Linux** (.deb): `regbee` is already in the `PATH`.

**macOS with [Homebrew](https://brew.sh)**, another way (no warning at first launch: Homebrew builds Regbee on your machine, which takes a few minutes):

```bash
brew tap Tsau5646/regbee
brew install Tsau5646/regbee/regbee
```

### From source

With stable Rust:

```bash
cargo build --release                    # command line: target/release/regbee
cargo build --release --features gui     # + window: target/release/regbee-gui
```

### For IT teams

Regbee is free software (GPL-3.0-or-later). Its executables are **not signed with a commercial certificate yet** (on macOS, only an ad-hoc signature). If your workstations only run approved software:

- Every release ships a `SHA256SUMS` file with the hashes of the executables, installers and archives. Compute the hash of a file with `shasum -a 256 <file>` (macOS/Linux) or `Get-FileHash <file>` (Windows PowerShell) and compare it with the matching line.
- You can also review the source and build it yourself (`cargo build --release --features gui`, stable Rust), then sign the result with your own internal certificate.
- No telemetry and no update check: Regbee only talks to the devices and serial ports you point it at. Exploring is read-only (see [Safety](#safety)).

## Practise without hardware

```bash
regbee sim              # simulated device on 127.0.0.1:5020, unit 1
```

Then, in the Regbee window: **+ Add**, Modbus TCP, `127.0.0.1`, port `5020`. (Where to find `regbee`: see [Command-line tool](#command-line-tool).)

## The window

| Feature | Where |
|---|---|
| Device cards with status lights (online / offline / found) | left side; **+ Add** (3-step wizard), **Scan** (network or serial) |
| Exchange table: manual rows, CSV import, device read-out, device profiles | **+ Add rows** |
| Single read or live view | **Read once** (`⌘R`) · **Live view** (`⌘L`) |
| Trends: a curve per row, enlarged view and CSV export (last 300 points) | **Trend** column, click to enlarge |
| Device profiles: a library shared by all projects, import / export | **Tools** › Device profiles |
| Validated settings + link status (quality over the last 20 requests) | line under the device name, which opens the **Link** panel |
| Every reading of the raw registers (16/32/64-bit, all byte orders, ASCII), reading up to 4 registers from the row | click a row: panel on the right |
| Bits instead of a number: all of them, or one bit per row | **Bit** column |
| Scan of a device's table, with float suggestions | **+ Add rows** › Scan the device table |
| Formats: 8–64-bit integers, float32/64, ASCII, hex; 4 byte orders (`ABCD` `CDAB` `BADC` `DCBA`); scale / offset | Type, Size, Order, Scale columns |
| Coloured groups, drag-and-drop rows, Simple / Expert / Custom modes | **Groups** menu, ⠿ handle, buttons above the table (can be hidden: **View** menu) |
| Before / after comparison | select rows, then **Compare before / after** |
| Protected writing (unlock word “Regbee”) | **Read-only**, at the top of the device |
| Frame log | `⌘J` |
| CSV / JSON / text report, timestamped (UTC) | `⌘E` |
| Hex frame decoder | **Tools** menu |
| System look (accent colour, light / dark), or fixed light / dark | **View** menu |
| Full help with search | `F1` |

Projects (devices + tables) are autosaved and can be exported as JSON (File › Save project as…).

CSV import format (separator `;` `,` or tab, header optional): `name;zone;address;type;order;scale;offset` (French column names are accepted too; old `expected` / `tolerance` columns are ignored). Modicon addresses (40001 = holding 0, 30001 = input 0, 10001 = discrete 0) are converted.

## Command line

Pick the scenario that matches what you need.

**1 · Discover an unknown bus**

```bash
regbee scan net 192.168.1.0/24                                  # network discovery
regbee scan net 192.168.1.10-50 --units 1-247 --framing rtu-over-tcp
regbee ports                                                    # serial ports
regbee scan serial --ports /dev/ttyUSB0 --bauds 9600,19200 --units 1-10
```

**2 · Map a device's table and export it**

```bash
regbee probe --tcp 192.168.1.20 --unit 1 --max-address 2000 -o report.json
regbee probe --serial /dev/ttyUSB0 --baud 19200 --parity even --unit 5 --format csv -o table.csv
```

**3 · Decode a frame captured on site**

```bash
regbee decode "00 01 00 00 00 07 11 03 04 42 F6 E9 79"          # decode a frame
regbee decode "42 F6 E9 79" --format f32 --order abcd --expect 123.456 --tolerance 0.001   # exit code 1 if it differs
```

**4 · Replay a read plan (smoke test / CI)**

`plan.json` lists the registers to read. `verify` reads them all and exits with code 1 if any read fails:

```json
{
  "checks": [
    { "name": "Current", "zone": "holding", "address": 4, "format": "u16", "scale": 0.2, "unit": "A" },
    { "name": "Energy",  "zone": "holding", "address": 6, "format": "u32", "order": "abcd" }
  ]
}
```

```bash
regbee verify plan.json --tcp 192.168.1.20 --unit 1
```

`verify` also accepts a device profile exported from the window, in place of the plan.

`--address-base 1`: “manual-style” numbering (the first register is no. 1). If values look shifted by one, try the other choice. The command-line messages follow the system language (English or French).

## Safety

- Scanning and exploring are **read-only**. On the command line, writing only exists behind `--allow-write` (the value is restored afterwards).
- Only scan networks you are authorised to scan. On an old PLC, use `--delay-ms`.
- In the window, every exchange (writes included) shows up in the log.

## Roadmap

- Ready-made device profiles (energy meters, drives, HVAC controllers), checked on real hardware.
- Signed / notarised macOS and Windows binaries.

## Contributing

Issues and pull requests are welcome. `cargo test --release` must pass; CI also builds the window on all three systems.

Tried Regbee on a real device? [docs/hardware-tests.md](docs/hardware-tests.md) gives a short read and write test procedure, and the table to report the result.

## Licence

GPL-3.0-or-later: see [LICENSE](LICENSE).
