# Regbee

**English** · [Français](README.fr.md)

An open-source **Modbus** register explorer written in Rust, for Linux, macOS and Windows. A graphical window to explore a device, a command line to automate.

- **Find** devices: Modbus TCP, RTU over TCP (gateways), serial RTU (RS-485 / USB).
- **Explore** their tables: read the 4 zones (coils, discrete inputs, input registers, holding registers), decode in every format and byte order, identification (FC 0x2B/0x0E).
- **Compare, log, export**: before / after comparison, frame log, CSV / JSON / text reports.
- **Write** (optional, locked by default): FC05 / FC06 / FC16, with read-back and a reversible test.
- **Bilingual** interface (French / English) and built-in help (`F1`).

> ⚠ Regbee reads by default. Writing is disabled device by device and asks for explicit confirmation. **Never write on production equipment**: use a test device or the simulator.

## Install

Executables are published with every release (see *Releases*). To build from source (stable Rust):

```bash
cargo build --release                    # command line: target/release/regbee
cargo build --release --features gui     # + window: target/release/regbee-gui
```

Linux: the window needs `libxkbcommon-x11` and a graphics driver (OpenGL / Vulkan). macOS: the first time you run an unsigned binary, right-click › Open.

## Practise without hardware

```bash
./target/release/regbee sim              # simulated device on 127.0.0.1:5020, unit 1
./target/release/regbee-gui              # then “➕ Add”: 127.0.0.1, port 5020
```

## The window

| Feature | Where |
|---|---|
| Device list with status lights (online / offline / found) | left side; **Scan** (network or serial) or **Add** |
| Exchange table: manual rows, CSV import, device read-out, templates | **➕ Add rows** |
| Single read or live view | **Read once** (`⌘R`) · **Live view** (`⌘L`) |
| Validated settings + link diagnostics | **Configuration & status** panel |
| Formats: 8–64-bit integers, float32/64, ASCII, hex; 4 byte orders; scale / offset | Type, Size, Order, Scale columns |
| Coloured groups, drag-and-drop rows, Simple / Expert / Custom modes | **Groups** menu, ⠿ handle, mode bar |
| Before / after comparison | ☆ then **📌 Compare** |
| Protected writing (unlock word “Regbee”) | ✎ or **🔒 Write** |
| Frame log | `⌘J` |
| CSV / JSON / text report | `⌘E` |
| Hex frame decoder | **Tools** menu |
| Full help with search | `F1` |

Projects (devices + tables) are autosaved and can be exported as JSON (File › Save project as…).

CSV import format (separator `;` `,` or tab, header optional): `name;zone;address;type;order;scale;offset;expected;tolerance` (French column names are accepted too). Modicon addresses (40001 = holding 0, 30001 = input 0, 10001 = discrete 0) are converted.

## Command line

```bash
regbee scan net 192.168.1.0/24                                  # network discovery
regbee scan net 192.168.1.10-50 --units 1-247 --framing rtu-over-tcp
regbee ports                                                    # serial ports
regbee scan serial --ports /dev/ttyUSB0 --bauds 9600,19200 --units 1-10
regbee probe --tcp 192.168.1.20 --unit 1 --max-address 2000 -o report.json
regbee probe --serial /dev/ttyUSB0 --baud 19200 --parity even --unit 5 --format csv -o table.csv
regbee decode "00 01 00 00 00 07 11 03 04 42 F6 E9 79"          # decode a frame
regbee decode "42 F6 E9 79" --format f32 --order abcd --expect 123.456 --tolerance 0.001
regbee verify plan.json --tcp 192.168.1.20 --unit 1             # exit code 1 on mismatch
```

`--address-base 1`: “manual-style” numbering (the first register is no. 1). If values look shifted by one, try the other choice. The command-line messages are in French for now.

## Safety

- Scanning and exploring are **read-only**. On the command line, writing only exists behind `--allow-write` (the value is restored afterwards).
- Only scan networks you are authorised to scan. On an old PLC, use `--delay-ms`.
- In the window, every exchange (writes included) shows up in the log.

## Contributing

Issues and pull requests are welcome. `cargo test --release` must pass; CI also builds the window on all three systems.

## Licence

GPL-3.0-or-later: see [LICENSE](LICENSE).
