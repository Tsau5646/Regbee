//! Decoding of hex frames and registers in various formats, with comparison to an expected value.

use crate::prefs::{quoted, tr};
use crate::protocol::crc16;
use clap::ValueEnum;
use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DataFormat {
    /// High byte of a register (unsigned)
    U8Hi,
    /// Low byte of a register (unsigned)
    U8Lo,
    I8Hi,
    I8Lo,
    U16,
    I16,
    U32,
    I32,
    U64,
    I64,
    F32,
    F64,
    Ascii,
    Hex,
}

impl DataFormat {
    pub const ALL: [DataFormat; 14] = [
        DataFormat::U8Hi, DataFormat::U8Lo, DataFormat::I8Hi, DataFormat::I8Lo,
        DataFormat::U16, DataFormat::I16, DataFormat::U32, DataFormat::I32, DataFormat::U64,
        DataFormat::I64, DataFormat::F32, DataFormat::F64, DataFormat::Ascii, DataFormat::Hex,
    ];

    pub fn label(self) -> &'static str {
        match self {
            DataFormat::U8Hi => tr("uint8 (octet fort)", "uint8 (high byte)"),
            DataFormat::U8Lo => tr("uint8 (octet faible)", "uint8 (low byte)"),
            DataFormat::I8Hi => tr("int8 (octet fort)", "int8 (high byte)"),
            DataFormat::I8Lo => tr("int8 (octet faible)", "int8 (low byte)"),
            DataFormat::U16 => "uint16",
            DataFormat::I16 => "int16",
            DataFormat::U32 => "uint32",
            DataFormat::I32 => "int32",
            DataFormat::U64 => "uint64",
            DataFormat::I64 => "int64",
            DataFormat::F32 => "float32",
            DataFormat::F64 => "float64",
            DataFormat::Ascii => tr("texte ASCII", "ASCII text"),
            DataFormat::Hex => tr("hexadécimal", "hexadecimal"),
        }
    }

    /// Number of 16-bit registers needed (None = all those given).
    pub fn regs(self) -> Option<usize> {
        match self {
            DataFormat::U8Hi | DataFormat::U8Lo | DataFormat::I8Hi | DataFormat::I8Lo | DataFormat::U16 | DataFormat::I16 => Some(1),
            DataFormat::U32 | DataFormat::I32 | DataFormat::F32 => Some(2),
            DataFormat::U64 | DataFormat::I64 | DataFormat::F64 => Some(4),
            DataFormat::Ascii | DataFormat::Hex => None,
        }
    }
}

/// Byte/word order of values spread over several registers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ByteOrder {
    /// ABCD: big-endian (Modbus standard)
    Abcd,
    /// CDAB: swapped words (very common: Schneider, Siemens, Carlo Gavazzi…)
    Cdab,
    /// BADC: swapped bytes in each word
    Badc,
    /// DCBA: fully little-endian
    Dcba,
}

impl ByteOrder {
    pub const ALL: [ByteOrder; 4] = [ByteOrder::Abcd, ByteOrder::Cdab, ByteOrder::Badc, ByteOrder::Dcba];
    pub fn label(self) -> &'static str {
        match self {
            ByteOrder::Abcd => tr("ABCD (standard)", "ABCD (standard)"),
            ByteOrder::Cdab => tr("CDAB (mots inversés)", "CDAB (swapped words)"),
            ByteOrder::Badc => tr("BADC (octets inversés)", "BADC (swapped bytes)"),
            ByteOrder::Dcba => tr("DCBA (tout inversé)", "DCBA (fully reversed)"),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Num(f64),
    Int(i128),
    Text(String),
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Num(n) if n.is_finite() && (*n == 0.0 || (n.abs() >= 1e-4 && n.abs() < 1e15)) => write!(f, "{n}"),
            Value::Num(n) => write!(f, "{n:.6e}"),
            Value::Int(n) => write!(f, "{n}"),
            Value::Text(s) => write!(f, "{s}"),
        }
    }
}

impl Value {
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::Num(n) => Some(*n),
            Value::Int(n) => Some(*n as f64),
            Value::Text(_) => None,
        }
    }
}

/// Reorders the registers into "ABCD" bytes according to the order.
fn ordered_bytes(regs: &[u16], order: ByteOrder) -> Vec<u8> {
    let mut r: Vec<u16> = regs.to_vec();
    match order {
        ByteOrder::Abcd => {}
        ByteOrder::Cdab => r.reverse(),
        ByteOrder::Badc => r.iter_mut().for_each(|w| *w = w.swap_bytes()),
        ByteOrder::Dcba => {
            r.reverse();
            r.iter_mut().for_each(|w| *w = w.swap_bytes());
        }
    }
    r.iter().flat_map(|w| w.to_be_bytes()).collect()
}

/// First `N` bytes as an array. `decode` checks the register count beforehand, so `b` is
/// long enough; missing bytes would read as 0 rather than panic.
fn head<const N: usize>(b: &[u8]) -> [u8; N] {
    std::array::from_fn(|i| b.get(i).copied().unwrap_or(0))
}

pub fn decode(regs: &[u16], fmt: DataFormat, order: ByteOrder) -> Result<Value, String> {
    if let Some(n) = fmt.regs() {
        if regs.len() < n {
            return Err(format!("{} {}, {} {}", n, tr("registre(s) requis", "register(s) required"), regs.len(), tr("fourni(s)", "provided")));
        }
    }
    let n = fmt.regs().unwrap_or(regs.len());
    let b = ordered_bytes(&regs[..n], order);
    Ok(match fmt {
        // 8 bits: the byte is read as it is on the wire (the order does not apply)
        DataFormat::U8Hi => Value::Int((regs[0] >> 8) as i128),
        DataFormat::U8Lo => Value::Int((regs[0] & 0xFF) as i128),
        DataFormat::I8Hi => Value::Int(((regs[0] >> 8) as u8 as i8) as i128),
        DataFormat::I8Lo => Value::Int((regs[0] as u8 as i8) as i128),
        DataFormat::U16 => Value::Int(u16::from_be_bytes([b[0], b[1]]) as i128),
        DataFormat::I16 => Value::Int(i16::from_be_bytes([b[0], b[1]]) as i128),
        DataFormat::U32 => Value::Int(u32::from_be_bytes(head(&b)) as i128),
        DataFormat::I32 => Value::Int(i32::from_be_bytes(head(&b)) as i128),
        DataFormat::U64 => Value::Int(u64::from_be_bytes(head(&b)) as i128),
        DataFormat::I64 => Value::Int(i64::from_be_bytes(head(&b)) as i128),
        DataFormat::F32 => {
            let x = f32::from_be_bytes(head(&b));
            // shortest float32 representation (123.456, not 123.45600128173828)
            Value::Num(x.to_string().parse::<f64>().unwrap_or(x as f64))
        }
        DataFormat::F64 => Value::Num(f64::from_be_bytes(head(&b))),
        DataFormat::Ascii => {
            // text reads in register order (high byte first), unless the order is BADC/DCBA
            let s: String = b.iter().filter(|&&c| c != 0).map(|&c| if (32..127).contains(&c) { c as char } else { '·' }).collect();
            Value::Text(s.trim().to_string())
        }
        DataFormat::Hex => Value::Text(b.iter().map(|x| format!("{x:02X}")).collect::<Vec<_>>().join(" ")),
    })
}

/// Inverse of `ordered_bytes`: "ABCD" bytes → registers as sent on the wire.
fn regs_from_bytes(b: &[u8], order: ByteOrder) -> Vec<u16> {
    let mut r: Vec<u16> = b.chunks(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
    match order {
        ByteOrder::Abcd => {}
        ByteOrder::Cdab => r.reverse(),
        ByteOrder::Badc => r.iter_mut().for_each(|w| *w = w.swap_bytes()),
        ByteOrder::Dcba => {
            r.iter_mut().for_each(|w| *w = w.swap_bytes());
            r.reverse();
        }
    }
    r
}

/// Encodes a raw value (scale and offset already removed) into registers.
/// Integers must be whole and in the format's range; 8-bit formats leave the other byte at 00.
pub fn encode(raw: f64, fmt: DataFormat, order: ByteOrder) -> Result<Vec<u16>, String> {
    if !raw.is_finite() {
        return Err(tr("valeur non finie", "value is not finite").into());
    }
    let int = |lo: i128, hi: i128| -> Result<i128, String> {
        if raw.fract() != 0.0 {
            return Err(format!("{raw} {}", tr("n'est pas un entier", "is not an integer")));
        }
        let v = raw as i128;
        if v < lo || v > hi {
            return Err(format!("{} {v}, {} {} {lo} {} {hi}", tr("hors plage :", "out of range:"), tr("alors que", "while"), fmt.label(), tr("accepte", "accepts")));
        }
        Ok(v)
    };
    Ok(match fmt {
        DataFormat::U8Hi => vec![(int(0, 255)? as u16) << 8],
        DataFormat::U8Lo => vec![int(0, 255)? as u16],
        DataFormat::I8Hi => vec![((int(-128, 127)? as i8 as u8) as u16) << 8],
        DataFormat::I8Lo => vec![(int(-128, 127)? as i8 as u8) as u16],
        DataFormat::U16 => regs_from_bytes(&(int(0, u16::MAX as i128)? as u16).to_be_bytes(), order),
        DataFormat::I16 => regs_from_bytes(&(int(i16::MIN as i128, i16::MAX as i128)? as i16).to_be_bytes(), order),
        DataFormat::U32 => regs_from_bytes(&(int(0, u32::MAX as i128)? as u32).to_be_bytes(), order),
        DataFormat::I32 => regs_from_bytes(&(int(i32::MIN as i128, i32::MAX as i128)? as i32).to_be_bytes(), order),
        DataFormat::U64 => regs_from_bytes(&(int(0, u64::MAX as i128)? as u64).to_be_bytes(), order),
        DataFormat::I64 => regs_from_bytes(&(int(i64::MIN as i128, i64::MAX as i128)? as i64).to_be_bytes(), order),
        DataFormat::F32 => {
            let x = raw as f32;
            if !x.is_finite() {
                return Err(tr("trop grand pour un float32", "too large for a float32").into());
            }
            regs_from_bytes(&x.to_be_bytes(), order)
        }
        DataFormat::F64 => regs_from_bytes(&raw.to_be_bytes(), order),
        DataFormat::Ascii | DataFormat::Hex => return Err(tr("écriture non prise en charge pour le texte et l'hexadécimal", "writing is not supported for text and hexadecimal").into()),
    })
}

/// Result of the comparison with the expected value.
#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    Ok,
    Mismatch(String),
    BadExpected(String),
}

impl Verdict {
    /// Readable message (empty when OK).
    pub fn message(&self) -> String {
        match self {
            Verdict::Ok => String::new(),
            Verdict::Mismatch(s) | Verdict::BadExpected(s) => s.clone(),
        }
    }
    pub fn is_ok(&self) -> bool {
        matches!(self, Verdict::Ok)
    }
}

/// `scale`/`offset`: final value = raw × scale + offset (numeric formats only).
pub fn compare(value: &Value, expected: &str, tolerance: f64, scale: f64, offset: f64) -> Verdict {
    let expected = expected.trim();
    match value {
        Value::Text(s) => {
            let norm = |x: &str| x.replace([' ', ','], "").trim_start_matches("0x").to_uppercase();
            if norm(s) == norm(expected) || s.trim() == expected {
                Verdict::Ok
            } else {
                Verdict::Mismatch(format!("{} {}, {} {}", tr("lu", "read"), quoted(&s), tr("attendu", "expected"), quoted(expected)))
            }
        }
        v => {
            let Some(raw) = v.as_f64() else {
                return Verdict::BadExpected(tr("valeur non numérique", "non-numeric value").into());
            };
            let got = raw * scale + offset;
            let exp: f64 = match expected.replace(',', ".").parse() {
                Ok(x) => x,
                Err(_) => return Verdict::BadExpected(format!("{} {}", quoted(expected), tr("n'est pas un nombre", "is not a number"))),
            };
            if (got - exp).abs() <= tolerance.abs() {
                Verdict::Ok
            } else {
                Verdict::Mismatch(format!("{} {}, {} {exp} ({} {})", tr("lu", "read"), Value::Num(got), tr("attendu", "expected"), tr("écart", "difference"), Value::Num((got - exp).abs())))
            }
        }
    }
}

// ----------------------------------------------------------------- hex frames

/// Accepts "01 03 00 0A", "0x01,0x03", "0103000A"…
pub fn parse_hex(s: &str) -> Result<Vec<u8>, String> {
    let cleaned: String = s
        .replace("0x", "")
        .replace("0X", "")
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, ',' | ';' | ':' | '-'))
        .collect();
    if cleaned.len() % 2 != 0 {
        return Err(tr("nombre impair de chiffres hexadécimaux", "odd number of hexadecimal digits").into());
    }
    (0..cleaned.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&cleaned[i..i + 2], 16).map_err(|_| format!("{} {}", tr("caractère invalide près de", "invalid character near"), quoted(&cleaned[i..i + 2]))))
        .collect()
}

#[derive(Debug, Clone, PartialEq)]
pub enum Payload {
    Registers(Vec<u16>),
    Bits(Vec<bool>),
    Exception(u8),
    Request { fc: u8, address: u16, quantity: u16 },
    Other(Vec<u8>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    /// How the frame was interpreted.
    pub kind: &'static str,
    pub unit: Option<u8>,
    pub function: Option<u8>,
    pub crc_ok: Option<bool>,
    pub payload: Payload,
}

fn parse_pdu(pdu: &[u8]) -> Result<(u8, Payload), String> {
    let fc = *pdu.first().ok_or(tr("PDU vide", "empty PDU"))?;
    if fc & 0x80 != 0 {
        return Ok((fc & 0x7F, Payload::Exception(*pdu.get(1).unwrap_or(&0))));
    }
    match fc {
        1..=4 if pdu.len() == 5 => Ok((fc, Payload::Request { fc, address: u16::from_be_bytes([pdu[1], pdu[2]]), quantity: u16::from_be_bytes([pdu[3], pdu[4]]) })),
        1 | 2 => {
            let n = *pdu.get(1).ok_or(tr("octet de comptage manquant", "byte count missing"))? as usize;
            let data = pdu.get(2..2 + n).ok_or_else(|| format!("{} {}, {} {}", n, tr("octets annoncés", "bytes announced"), pdu.len().saturating_sub(2), tr("présents", "present")))?;
            Ok((fc, Payload::Bits(data.iter().flat_map(|b| (0..8).map(move |i| b >> i & 1 == 1)).collect())))
        }
        3 | 4 => {
            let n = *pdu.get(1).ok_or(tr("octet de comptage manquant", "byte count missing"))? as usize;
            if n % 2 != 0 {
                return Err(format!("{} ({n})", tr("nombre d'octets impair pour des registres", "odd byte count for registers")));
            }
            let data = pdu.get(2..2 + n).ok_or_else(|| format!("{} {}, {} {}", n, tr("octets annoncés", "bytes announced"), pdu.len().saturating_sub(2), tr("présents", "present")))?;
            Ok((fc, Payload::Registers(data.chunks(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect())))
        }
        _ => Ok((fc, Payload::Other(pdu[1..].to_vec()))),
    }
}

/// Parses a raw frame: Modbus TCP (MBAP), RTU (with CRC), bare PDU, or plain data bytes.
pub fn parse_frame(b: &[u8]) -> Result<Frame, String> {
    if b.len() < 2 {
        return Err(tr("trame trop courte", "frame too short").into());
    }
    // Modbus TCP: id(2) proto(2)=0 length(2) unit(1) PDU
    if b.len() >= 9 && b[2] == 0 && b[3] == 0 && u16::from_be_bytes([b[4], b[5]]) as usize == b.len() - 6 {
        let (fc, payload) = parse_pdu(&b[7..])?;
        return Ok(Frame { kind: "Modbus TCP (MBAP)", unit: Some(b[6]), function: Some(fc), crc_ok: None, payload });
    }
    // RTU: address PDU CRC(2, low byte first)
    if b.len() >= 5 {
        let n = b.len();
        let crc_ok = crc16(&b[..n - 2]).to_le_bytes() == [b[n - 2], b[n - 1]];
        if crc_ok {
            let (fc, payload) = parse_pdu(&b[1..n - 2])?;
            return Ok(Frame { kind: tr("RTU (CRC valide)", "RTU (valid CRC)"), unit: Some(b[0]), function: Some(fc), crc_ok: Some(true), payload });
        }
    }
    // Bare PDU: function code 01–04 and a consistent byte count
    if matches!(b[0], 1..=4) && b.len() >= 3 && b[1] as usize == b.len() - 2 {
        let (fc, payload) = parse_pdu(b)?;
        return Ok(Frame { kind: tr("PDU seul (sans en-tête)", "PDU only (no header)"), unit: None, function: Some(fc), crc_ok: None, payload });
    }
    // Data bytes: read as registers
    if b.len() % 2 == 0 {
        return Ok(Frame { kind: tr("octets de données bruts (lus comme registres)", "raw data bytes (read as registers)"), unit: None, function: None, crc_ok: None, payload: Payload::Registers(b.chunks(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect()) });
    }
    Err(tr("format de trame non reconnu (ni MBAP, ni RTU avec CRC valide, ni PDU) et longueur impaire", "unrecognised frame format (neither MBAP, nor RTU with a valid CRC, nor PDU) and odd length").into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eight_bit_formats() {
        let r = [0x80FFu16];
        assert_eq!(decode(&r, DataFormat::U8Hi, ByteOrder::Abcd).unwrap(), Value::Int(128));
        assert_eq!(decode(&r, DataFormat::I8Hi, ByteOrder::Abcd).unwrap(), Value::Int(-128));
        assert_eq!(decode(&r, DataFormat::U8Lo, ByteOrder::Abcd).unwrap(), Value::Int(255));
        assert_eq!(decode(&r, DataFormat::I8Lo, ByteOrder::Abcd).unwrap(), Value::Int(-1));
    }

    #[test]
    fn float_orders() {
        // 123.456f32 = 0x42F6E979
        let (a, b) = (0x42F6, 0xE979);
        let v = |regs: &[u16], o| decode(regs, DataFormat::F32, o).unwrap().as_f64().unwrap();
        assert!((v(&[a, b], ByteOrder::Abcd) - 123.456).abs() < 1e-3);
        assert!((v(&[b, a], ByteOrder::Cdab) - 123.456).abs() < 1e-3);
        assert!((v(&[a.swap_bytes(), b.swap_bytes()], ByteOrder::Badc) - 123.456).abs() < 1e-3);
        assert!((v(&[b.swap_bytes(), a.swap_bytes()], ByteOrder::Dcba) - 123.456).abs() < 1e-3);
    }

    #[test]
    fn ints_and_text() {
        assert_eq!(decode(&[0xFFFF], DataFormat::I16, ByteOrder::Abcd).unwrap(), Value::Int(-1));
        assert_eq!(decode(&[0x0001, 0x0000], DataFormat::U32, ByteOrder::Abcd).unwrap(), Value::Int(65536));
        assert_eq!(decode(&[0x0001, 0x0000], DataFormat::U32, ByteOrder::Cdab).unwrap(), Value::Int(1));
        assert_eq!(decode(&[0x4142, 0x4300], DataFormat::Ascii, ByteOrder::Abcd).unwrap(), Value::Text("ABC".into()));
        assert!(decode(&[1], DataFormat::U32, ByteOrder::Abcd).is_err());
    }

    #[test]
    fn compare_values() {
        assert!(compare(&Value::Num(123.4561), "123,456", 0.001, 1.0, 0.0).is_ok());
        assert!(!compare(&Value::Num(123.5), "123.456", 0.001, 1.0, 0.0).is_ok());
        assert!(compare(&Value::Int(2305), "230.5", 1e-9, 0.1, 0.0).is_ok());
        assert!(matches!(compare(&Value::Int(1), "abc", 0.0, 1.0, 0.0), Verdict::BadExpected(_)));
        assert!(compare(&Value::Text("00 FF".into()), "0x00ff", 0.0, 1.0, 0.0).is_ok());
    }

    #[test]
    fn frames() {
        assert_eq!(parse_hex("0x01, 03 00:0A").unwrap(), vec![1, 3, 0, 10]);
        assert!(parse_hex("123").is_err());
        // TCP: FC03 response, 2 registers 0x42F6 0xE979
        let tcp = parse_hex("00 01 00 00 00 07 11 03 04 42 F6 E9 79").unwrap();
        let f = parse_frame(&tcp).unwrap();
        assert_eq!((f.unit, f.function), (Some(0x11), Some(3)));
        assert_eq!(f.payload, Payload::Registers(vec![0x42F6, 0xE979]));
        // RTU with a computed CRC
        let mut rtu = vec![0x11, 0x03, 0x04, 0x42, 0xF6, 0xE9, 0x79];
        rtu.extend(crc16(&rtu).to_le_bytes());
        let f = parse_frame(&rtu).unwrap();
        assert_eq!((f.crc_ok, f.payload.clone()), (Some(true), Payload::Registers(vec![0x42F6, 0xE979])));
        // Corrupted CRC: falls back to something else, never "valid CRC"
        let mut bad = rtu.clone();
        *bad.last_mut().unwrap() ^= 1;
        assert_ne!(parse_frame(&bad).map(|f| f.crc_ok).unwrap_or(None), Some(true));
        // exception
        let mut exc = vec![0x01, 0x83, 0x02];
        exc.extend(crc16(&exc).to_le_bytes());
        assert_eq!(parse_frame(&exc).unwrap().payload, Payload::Exception(2));
    }
}
