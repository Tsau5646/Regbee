# Testing Regbee on real hardware

*[Français](hardware-tests.fr.md)*

The automated tests (`cargo test`) run against the built-in simulator and simulated devices. They say nothing about real devices, which have their own quirks: slow answers, numbering shifted by one, silent refusals, writes accepted but ignored… This procedure checks that, one device at a time, and fills in the "tested with" table.

## Before you start

- **Test device only.** No equipment in service: a write can start a motor, open a valve or change a setpoint.
- Keep the device's **Modbus manual** at hand and choose beforehand:
  - a **holding register with no effect** (test setpoint, spare register, tag text…), first a 16-bit one, then a 32-bit value (2 registers) for FC16;
  - a **coil with no effect**, if the device has coils.
- Write down the Regbee version (`regbee --version`) and the device firmware.

## 1. Reading

```bash
regbee probe --tcp 192.168.1.20 --unit 1 --max-address 1000 -o read.json
```

For a serial link: `--serial /dev/ttyUSB0 --baud 19200 --parity even`. For RTU over TCP: `--rtu-tcp host:port`.

Check that:
- the ranges found match the manual. If everything is shifted by one, run again with `--address-base 1` and note it;
- identification (FC2B): if it fails with exception 0x01, the device does not support it, which is not an error;
- a few known values (serial number, version, a reading shown on the device) have the right format and byte order.

## 2. Writing (in the window)

In the window, add the device and create one row per chosen register, then enable **Write** at the top of the device. For each row, open the write window and tick **Reversible test**: Regbee reads the old value, writes, reads back, then restores the old value and reads it again.

| Test | Row to create | Function sent | Expected result |
|---|---|---|---|
| FC05 | zone `coil` | Write Single Coil | every step green |
| FC06 | zone `holding`, format `u16` | Write Single Register | every step green |
| FC16 | zone `holding`, format `u32` or `f32` | Write Multiple Registers | every step green, value read back identical in the right byte order |

The exchange log shows every frame. If a step fails, copy the red step and the matching frames.

Messages to look for:
- **"inconsistent write confirmation"**: the device answered, but not with the echo the standard requires (FC05 and FC06 return the request unchanged, FC16 the address and quantity). Note the frame received: this is exactly what we want to know.
- **"Read-back: … instead of …"**: the device accepted the write but holds another value (limits, rounding, register read-only in practice).
- **exception 0x01 / 0x02 / 0x03**: function not supported, address not writable, or value refused.

### Command-line alternative

`probe --allow-write` runs a reversible FC06 and FC05 test, but on the **first** holding register and the **first** coil found. Only use it if you know those two have no effect.

```bash
regbee probe --tcp 192.168.1.20 --unit 1 --max-address 100 --allow-write -o write.json
```

The test fails (`⚠ VALUE NOT WRITTEN`) if the value read back is not the one written, and (`⚠ NOT RESTORED`) if the old value did not come back.

## 3. Record the result

One row per device and per link. Result: ✅ works, ⚠️ works with a caveat (say which), ❌ does not work, — not tested.

| Device (make, model, firmware) | Link | Regbee | Read | FC05 | FC06 | FC16 | Notes |
|---|---|---|---|---|---|---|---|
| *Example: Make X, meter Y, fw 1.2* | *RTU 19200 8E1* | *0.2.2* | ✅ | — | ✅ | ⚠️ | *`--address-base 1`; FC16 refused above 2 registers* |
