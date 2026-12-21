//! Single-value converter: hex ⇄ decimal on 8, 16, 32 or 64 bits, unsigned, signed or
//! IEEE 754 float, byte order ABCD / CDAB / BADC / DCBA, then scaling
//! `value = raw × scale + offset`. Used by the frame decoder and the bit view.
//!
//! Wording: the **pattern** is the byte sequence as it travels on the wire (what the frame
//! shows); the **logical** value is the same pattern put back in ABCD order (most significant
//! first). Each reordering is its own inverse, so `reorder` works both ways.

use crate::decode::ByteOrder;
use crate::prefs::{colon, tr};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NumKind {
    Unsigned,
    Signed,
    Float,
}

/// Available sizes.
pub const SIZES: [u32; 4] = [8, 16, 32, 64];

fn mask(bits: u32) -> u64 {
    if bits >= 64 { u64::MAX } else { (1u64 << bits) - 1 }
}

/// Reorders the bytes of a `bits`-bit value (pattern ⇄ logical).
pub fn reorder(v: u64, bits: u32, order: ByteOrder) -> u64 {
    let n = (bits / 8) as usize;
    let all = (v & mask(bits)).to_be_bytes();
    let mut b: Vec<u8> = all[8 - n..].to_vec();
    if n >= 2 {
        match order {
            ByteOrder::Abcd => {}
            ByteOrder::Dcba => b.reverse(),
            ByteOrder::Badc => b.chunks_mut(2).for_each(|w| w.swap(0, 1)),
            ByteOrder::Cdab => {
                let words: Vec<[u8; 2]> = b.chunks(2).map(|w| [w[0], w[1]]).collect();
                b = words.into_iter().rev().flatten().collect();
            }
        }
    }
    b.iter().fold(0u64, |acc, &x| (acc << 8) | x as u64)
}

/// Parses a hex value ("0x", spaces and "_" allowed) and checks it fits in `bits` bits.
pub fn parse_hex_value(text: &str, bits: u32) -> Result<u64, String> {
    let mut s: String = text.chars().filter(|c| !c.is_whitespace() && *c != '_').collect();
    if s.len() >= 2 && s[..2].eq_ignore_ascii_case("0x") {
        s.drain(..2);
    }
    if s.is_empty() {
        return Err(tr("entrée vide", "empty input").into());
    }
    let mut bad: Vec<char> = s.chars().filter(|c| !c.is_ascii_hexdigit()).collect();
    bad.sort();
    bad.dedup();
    if !bad.is_empty() {
        return Err(format!("{} {}", tr("caractère(s) invalide(s) :", "invalid character(s):"), bad.iter().map(|c| c.to_string()).collect::<Vec<_>>().join(" ")));
    }
    let digits = s.trim_start_matches('0');
    if digits.len() > (bits / 4) as usize {
        return Err(format!("{} {bits} bits ({} {} {})", tr("trop grand pour", "too large for"), tr("au plus", "at most"), bits / 4, tr("chiffres hexa", "hex digits")));
    }
    Ok(if digits.is_empty() { 0 } else { u64::from_str_radix(digits, 16).map_err(|e| e.to_string())? })
}

/// Decoded raw value.
#[derive(Debug, Clone, PartialEq)]
pub enum Raw {
    Int(i128),
    Float(f64),
}

impl Raw {
    pub fn as_f64(&self) -> f64 {
        match self {
            Raw::Int(i) => *i as f64,
            Raw::Float(f) => *f,
        }
    }
    pub fn to_value(&self) -> crate::decode::Value {
        match self {
            Raw::Int(i) => crate::decode::Value::Int(*i),
            Raw::Float(f) => crate::decode::Value::Num(*f),
        }
    }
}

impl std::fmt::Display for Raw {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Raw::Int(i) => write!(f, "{i}"),
            Raw::Float(x) => write!(f, "{}", fmt_num(*x)),
        }
    }
}

/// Bounds of a `bits`-bit integer.
pub fn bounds(bits: u32, signed: bool) -> (i128, i128) {
    if signed {
        (-(1i128 << (bits - 1)), (1i128 << (bits - 1)) - 1)
    } else {
        (0, (1i128 << bits) - 1)
    }
}

/// Does the type exist in this size? (floats only exist in 32 and 64 bits)
pub fn valid(bits: u32, kind: NumKind) -> bool {
    SIZES.contains(&bits) && (kind != NumKind::Float || bits >= 32)
}

/// Raw value of a logical value (already in ABCD order).
pub fn decode_logical(logical: u64, bits: u32, kind: NumKind) -> Result<Raw, String> {
    if !valid(bits, kind) {
        return Err(tr("le flottant n'existe qu'en 32 ou 64 bits", "floats only exist in 32 or 64 bits").into());
    }
    let v = logical & mask(bits);
    Ok(match kind {
        NumKind::Unsigned => Raw::Int(v as i128),
        NumKind::Signed => {
            let x = v as i128;
            Raw::Int(if x >= 1i128 << (bits - 1) { x - (1i128 << bits) } else { x })
        }
        NumKind::Float if bits == 32 => {
            let f = f32::from_bits(v as u32);
            // shortest text giving back the same float32 (0.1, not 0.10000000149011612)
            Raw::Float(f.to_string().parse::<f64>().unwrap_or(f as f64))
        }
        NumKind::Float => Raw::Float(f64::from_bits(v)),
    })
}

/// Raw value of a pattern (bytes as on the wire).
pub fn decode_pattern(pattern: u64, bits: u32, kind: NumKind, order: ByteOrder) -> Result<Raw, String> {
    decode_logical(reorder(pattern, bits, order), bits, kind)
}

/// Shortest form, scientific notation for very large and very small values.
pub fn fmt_num(x: f64) -> String {
    crate::decode::Value::Num(x).to_string()
}

/// `raw × scale + offset` without binary artefacts (12.3, not 12.300000000000001).
pub fn scaled(raw: &Raw, coef: f64, offset: f64) -> String {
    if coef == 1.0 && offset == 0.0 {
        return raw.to_string();
    }
    scaled_num(raw.as_f64(), coef, offset)
}

/// Same as [`scaled`] for an already decoded number.
pub fn scaled_num(x: f64, coef: f64, offset: f64) -> String {
    if coef == 1.0 && offset == 0.0 {
        return fmt_num(x);
    }
    let y = x * coef + offset;
    if !y.is_finite() || y == 0.0 {
        return fmt_num(y);
    }
    // 12 significant digits are enough and hide the rounding error of the product
    let mag = y.abs().log10().floor() as i32;
    if !(-4..15).contains(&mag) {
        return fmt_num(y);
    }
    let decimals = (11 - mag).clamp(0, 15) as usize;
    let s = format!("{y:.decimals$}");
    let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s };
    if s == "-0" { "0".into() } else { s }
}

/// Result of a decimal → hex encoding.
#[derive(Debug, Clone, PartialEq)]
pub struct Encoded {
    /// Bytes as they will go on the wire.
    pub pattern: u64,
    /// Raw value actually stored (rounded for an integer, float precision for a float).
    pub stored: Raw,
    /// Can the requested value be represented exactly?
    pub exact: bool,
}

fn parse_num(text: &str) -> Result<f64, String> {
    let t: String = text.chars().filter(|c| !c.is_whitespace() && *c != '_').collect::<String>().replace(',', ".");
    if t.is_empty() {
        return Err(tr("entrée vide", "empty input").into());
    }
    match t.parse::<f64>() {
        Ok(v) if v.is_finite() => Ok(v),
        _ => Err(format!("{} {}", tr("nombre invalide :", "invalid number:"), text.trim())),
    }
}

/// Displayed value (text, comma accepted) → pattern to look for in the frame.
pub fn encode_text(text: &str, bits: u32, kind: NumKind, order: ByteOrder, coef: f64, offset: f64) -> Result<Encoded, String> {
    if !valid(bits, kind) {
        return Err(tr("le flottant n'existe qu'en 32 ou 64 bits", "floats only exist in 32 or 64 bits").into());
    }
    if coef == 0.0 {
        return Err(tr("le coefficient ne peut pas être 0", "the coefficient cannot be 0").into());
    }
    let clean: String = text.chars().filter(|c| !c.is_whitespace() && *c != '_').collect();
    match kind {
        NumKind::Float => {
            let q = (parse_num(text)? - offset) / coef;
            let logical = if bits == 32 {
                let x = q as f32;
                if !x.is_finite() {
                    return Err(tr("trop grand pour un float32", "too large for a float32").into());
                }
                x.to_bits() as u64
            } else {
                q.to_bits()
            };
            let stored = decode_logical(logical, bits, kind)?;
            Ok(Encoded { pattern: reorder(logical, bits, order), exact: stored.as_f64() == q, stored })
        }
        _ => {
            let signed = kind == NumKind::Signed;
            // without scaling an integer is read exactly (beyond 2^53 an f64 would lose units)
            let (n, exact) = match clean.parse::<i128>() {
                Ok(n) if coef == 1.0 && offset == 0.0 => (n, true),
                _ => {
                    let q = (parse_num(text)? - offset) / coef;
                    let r = q.round_ties_even();
                    (r as i128, (r - q).abs() <= 1e-9 * q.abs().max(1.0))
                }
            };
            let (lo, hi) = bounds(bits, signed);
            if n < lo || n > hi {
                return Err(format!("{} {n} {} {bits} bits {}{} {lo} … {hi}", tr("valeur brute", "raw value"), tr("hors plage", "out of range for"), if signed { tr("signé", "signed") } else { tr("non signé", "unsigned") }, colon()));
            }
            let logical = (n as u64) & mask(bits);
            Ok(Encoded { pattern: reorder(logical, bits, order), stored: Raw::Int(n), exact })
        }
    }
}

/// "42 F6 E9 79"
pub fn hex_grouped(v: u64, bits: u32) -> String {
    let n = (bits / 8) as usize;
    v.to_be_bytes()[8 - n..].iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" ")
}

/// "01000010 11110110 …"
pub fn bin_grouped(v: u64, bits: u32) -> String {
    let n = (bits / 8) as usize;
    v.to_be_bytes()[8 - n..].iter().map(|b| format!("{b:08b}")).collect::<Vec<_>>().join(" ")
}

/// Indexes of the bits set to 1 (bit 0 = least significant).
pub fn active_bits(v: u64, bits: u32) -> Vec<u32> {
    (0..bits).filter(|i| v >> i & 1 == 1).collect()
}

/// Pattern read from registers (bytes in wire order): the first `bits/8` bytes.
pub fn pattern_from_regs(regs: &[u16], bits: u32) -> Option<u64> {
    let bytes: Vec<u8> = regs.iter().flat_map(|r| r.to_be_bytes()).collect();
    let n = (bits / 8) as usize;
    (bytes.len() >= n).then(|| bytes[..n].iter().fold(0u64, |acc, &x| (acc << 8) | x as u64))
}

/// Pattern → registers (8 bits: the byte sits in the high half of a register).
pub fn regs_from_pattern(pattern: u64, bits: u32) -> Vec<u16> {
    if bits == 8 {
        return vec![((pattern & 0xFF) as u16) << 8];
    }
    let n = (bits / 8) as usize;
    pattern.to_be_bytes()[8 - n..].chunks(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect()
}

/// Size and kind of an integer table format; `None` for float, text, hex.
pub fn int_layout(f: crate::decode::DataFormat) -> Option<(u32, NumKind)> {
    use crate::decode::DataFormat::*;
    Some(match f {
        U8Hi | U8Lo => (8, NumKind::Unsigned),
        I8Hi | I8Lo => (8, NumKind::Signed),
        U16 => (16, NumKind::Unsigned),
        I16 => (16, NumKind::Signed),
        U32 => (32, NumKind::Unsigned),
        I32 => (32, NumKind::Signed),
        U64 => (64, NumKind::Unsigned),
        I64 => (64, NumKind::Signed),
        _ => return None,
    })
}

/// Logical value (bits in number order) of a table row, decoded as the table does.
pub fn logical_from_regs(regs: &[u16], f: crate::decode::DataFormat, order: ByteOrder) -> Option<u64> {
    use crate::decode::DataFormat::*;
    let (bits, _) = int_layout(f)?;
    let first = *regs.first()? as u64;
    Some(match f {
        U8Hi | I8Hi => first >> 8,
        U8Lo | I8Lo => first & 0xFF,
        _ => reorder(pattern_from_regs(regs, bits)?, bits, order),
    })
}

/// Range of the type, for information.
pub fn range_text(bits: u32, kind: NumKind) -> String {
    match kind {
        NumKind::Float if bits == 32 => tr("Float IEEE 754 simple précision : ±3,4e38, ~7 chiffres significatifs", "IEEE 754 single precision float: ±3.4e38, ~7 significant digits").into(),
        NumKind::Float => tr("Float IEEE 754 double précision : ±1,8e308, ~16 chiffres significatifs", "IEEE 754 double precision float: ±1.8e308, ~16 significant digits").into(),
        _ => {
            let (lo, hi) = bounds(bits, kind == NumKind::Signed);
            format!("{} {lo} … {hi}", tr("Plage brute :", "Raw range:"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ByteOrder::*;

    #[test]
    fn reorder_is_involutive_and_matches_names() {
        let v = 0x1122_3344u64;
        assert_eq!(reorder(v, 32, Abcd), 0x1122_3344);
        assert_eq!(reorder(v, 32, Dcba), 0x4433_2211);
        assert_eq!(reorder(v, 32, Badc), 0x2211_4433);
        assert_eq!(reorder(v, 32, Cdab), 0x3344_1122);
        assert_eq!(reorder(0x1122_3344_5566_7788, 64, Cdab), 0x7788_5566_3344_1122);
        assert_eq!(reorder(0xAB, 8, Dcba), 0xAB, "8 bits: nothing to reorder");
        for o in ByteOrder::ALL {
            for bits in [16, 32, 64] {
                assert_eq!(reorder(reorder(0x0123_4567_89AB_CDEF & mask(bits), bits, o), bits, o), 0x0123_4567_89AB_CDEF & mask(bits));
            }
        }
    }

    #[test]
    fn same_result_as_register_decoder() {
        // 123.456f32 = 42F6E979: the converter and the register decoder must agree
        for o in ByteOrder::ALL {
            let pattern = reorder(0x42F6_E979, 32, o);
            let regs = regs_from_pattern(pattern, 32);
            let a = decode_pattern(pattern, 32, NumKind::Float, o).unwrap().as_f64();
            let b = crate::decode::decode(&regs, crate::decode::DataFormat::F32, o).unwrap().as_f64().unwrap();
            assert_eq!(a, b);
            assert_eq!(a, 123.456);
        }
    }

    #[test]
    fn hex_parsing() {
        assert_eq!(parse_hex_value("0x00ff", 16), Ok(0xFF));
        assert_eq!(parse_hex_value("42 F6_E9 79", 32), Ok(0x42F6_E979));
        assert_eq!(parse_hex_value("0000 1234", 16), Ok(0x1234), "leading zeros ignored");
        assert!(parse_hex_value("1 0000", 16).is_err(), "17 bits do not fit in 16");
        assert!(parse_hex_value("12G4", 16).is_err());
        assert!(parse_hex_value("", 16).is_err());
    }

    #[test]
    fn signed_and_scaling() {
        assert_eq!(decode_pattern(0xFFFF, 16, NumKind::Signed, Abcd), Ok(Raw::Int(-1)));
        assert_eq!(decode_pattern(0xFFFF, 16, NumKind::Unsigned, Abcd), Ok(Raw::Int(65535)));
        assert_eq!(scaled(&Raw::Int(123), 0.1, 0.0), "12.3");
        assert_eq!(scaled(&Raw::Int(-5), 0.1, 2.0), "1.5");
        assert_eq!(scaled(&Raw::Int(65535), 1.0, 0.0), "65535");
        assert_eq!(scaled_num(87.0, 0.1, 0.0), "8.7");
        assert_eq!(scaled_num(1450.0, 1.0, 0.0), "1450");
        assert!(decode_pattern(0, 16, NumKind::Float, Abcd).is_err());
    }

    #[test]
    fn encode_roundtrips() {
        let e = encode_text("12,3", 16, NumKind::Unsigned, Abcd, 0.1, 0.0).unwrap();
        assert_eq!((e.pattern, e.exact), (123, true));
        let e = encode_text("12.34", 16, NumKind::Unsigned, Abcd, 0.1, 0.0).unwrap();
        assert!(!e.exact, "12.34 is not a multiple of 0.1");
        let e = encode_text("-1", 16, NumKind::Signed, Badc, 1.0, 0.0).unwrap();
        assert_eq!(e.pattern, 0xFFFF);
        assert!(encode_text("70000", 16, NumKind::Unsigned, Abcd, 1.0, 0.0).is_err());
        let e = encode_text("123.456", 32, NumKind::Float, Cdab, 1.0, 0.0).unwrap();
        assert_eq!(e.pattern, 0xE979_42F6);
        assert!(e.exact, "123.456 read back as float32 keeps the same shortest form");
        let e = encode_text("18446744073709551615", 64, NumKind::Unsigned, Abcd, 1.0, 0.0).unwrap();
        assert_eq!(e.pattern, u64::MAX, "large integer without loss");
        for o in ByteOrder::ALL {
            for (t, k, b) in [("-12345", NumKind::Signed, 32), ("4000000000", NumKind::Unsigned, 32), ("-2.5", NumKind::Float, 64)] {
                let e = encode_text(t, b, k, o, 1.0, 0.0).unwrap();
                assert_eq!(decode_pattern(e.pattern, b, k, o).unwrap().to_string(), t);
            }
        }
    }

    #[test]
    fn table_rows_logical_value_matches_decoder() {
        use crate::decode::{decode, DataFormat};
        let regs = [0x0581u16, 0x1234, 0xABCD, 0x0001];
        for f in [DataFormat::U8Hi, DataFormat::I8Lo, DataFormat::U16, DataFormat::I16, DataFormat::U32, DataFormat::I32, DataFormat::U64, DataFormat::I64] {
            for o in ByteOrder::ALL {
                let (bits, kind) = int_layout(f).unwrap();
                let l = logical_from_regs(&regs, f, o).unwrap();
                let a = decode_logical(l, bits, kind).unwrap().to_value();
                assert_eq!(a, decode(&regs, f, o).unwrap(), "{f:?} {o:?}");
            }
        }
        assert_eq!(logical_from_regs(&regs, DataFormat::F32, ByteOrder::Abcd), None);
    }

    #[test]
    fn bits_helpers() {
        assert_eq!(active_bits(0b1010_0001, 16), vec![0, 5, 7]);
        assert_eq!(hex_grouped(0x42F6, 16), "42 F6");
        assert_eq!(bin_grouped(0x0105, 16), "00000001 00000101");
        assert_eq!(pattern_from_regs(&[0x1234, 0x5678], 32), Some(0x1234_5678));
        assert_eq!(pattern_from_regs(&[0x1234], 32), None);
        assert_eq!(pattern_from_regs(&[0xAB12], 8), Some(0xAB));
    }
}
