//! UUIDs as vanilla's four-int form, to and from their text form.

pub fn uuid_text(u: [i32; 4]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    // One allocation: 32 hex digits in the 8-4-4-4-12 grouping.
    let mut out = [0u8; 36];
    let mut at = 0;
    for (i, v) in u.iter().enumerate() {
        let v = *v as u32;
        for shift in (0..8).rev() {
            // A dash goes before the digit at 8, 12, 16 and 20.
            if matches!(i * 8 + (7 - shift), 8 | 12 | 16 | 20) {
                out[at] = b'-';
                at += 1;
            }
            out[at] = HEX[((v >> (shift * 4)) & 0xf) as usize];
            at += 1;
        }
    }
    String::from_utf8(out.to_vec()).expect("hex digits and dashes are ASCII")
}
pub fn uuid_from_text(s: &str) -> Option<[i32; 4]> {
    let mut hex = [0u8; 32];
    let mut len = 0;
    for b in s.bytes() {
        if b == b'-' {
            continue;
        }
        if !b.is_ascii_hexdigit() || len >= 32 {
            return None;
        }
        hex[len] = b;
        len += 1;
    }
    if len != 32 {
        return None;
    }
    let hex = std::str::from_utf8(&hex).ok()?;
    let mut out = [0i32; 4];
    for (i, v) in out.iter_mut().enumerate() {
        *v = u32::from_str_radix(&hex[i * 8..i * 8 + 8], 16).ok()? as i32;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uuid_from_text_rejects_multibyte_and_non_hex() {
        assert_eq!(uuid_from_text("€€€€€€€€€€aa"), None);
        assert_eq!(uuid_from_text("€€€€€€€€€€aa----"), None);
        assert_eq!(uuid_from_text("+0000001-0000-0000-0000-000000000000"), None);
        assert_eq!(uuid_from_text("00000000-0000-0000-0000-00000000000g"), None);
        assert_eq!(uuid_from_text(""), None);
    }

    #[test]
    fn uuid_from_text_parses_hex_and_dashes() {
        let u = [0x01234567, -0x76543211, 0x01234567, -0x76543211];
        let text = uuid_text(u);
        assert_eq!(uuid_from_text(&text), Some(u));
        let undashed: String = text.chars().filter(|c| *c != '-').collect();
        assert_eq!(uuid_from_text(&undashed), Some(u));
    }

    #[test]
    fn uuid_text_matches_the_four_int_layout() {
        fn reference(u: [i32; 4]) -> String {
            let hex: String = u.iter().map(|v| format!("{:08x}", *v as u32)).collect();
            format!(
                "{}-{}-{}-{}-{}",
                &hex[0..8],
                &hex[8..12],
                &hex[12..16],
                &hex[16..20],
                &hex[20..32]
            )
        }
        for u in [
            [0, 1, 2, 3],
            [-1, -1, -1, -1],
            [i32::MIN, i32::MAX, 0x0abc_def0, -158327916],
            [-158327916, 1572358581, -2125825222, -487948715],
        ] {
            assert_eq!(uuid_text(u), reference(u));
        }
        assert_eq!(uuid_text([0, 1, 2, 3]), "00000000-0000-0001-0000-000200000003");
    }
}
