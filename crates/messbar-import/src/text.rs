//! Character encoding and the text markup used in names and units.

/// UTF-8 (with or without BOM); anything else is read as Windows-1252.
pub fn decode(b: &[u8]) -> String {
    let b = b.strip_prefix(b"\xef\xbb\xbf").unwrap_or(b);
    match std::str::from_utf8(b) {
        Ok(s) => s.to_string(),
        Err(_) => b.iter().map(|&c| cp1252(c)).collect(),
    }
}

fn cp1252(b: u8) -> char {
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž',
        '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}',
        'ž', 'Ÿ',
    ];
    match b {
        0x80..=0x9f => HIGH[(b - 0x80) as usize],
        _ => b as char,
    }
}

/// Resolve `^2` (superscript), `_A` (subscript) and `&W` (Greek letter).
pub fn markup(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.trim().chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '^' => {
                // The minus sign belongs to the exponent: cm^-1.
                if it.peek() == Some(&'-') {
                    it.next();
                    out.push('⁻');
                    if it.peek() == Some(&'^') {
                        it.next();
                    }
                }
                if let Some(&n) = it.peek() {
                    if n != '^' {
                        it.next();
                        out.push(superscript(n));
                    }
                }
            }
            '_' => {}
            '&' => match it.peek().copied().and_then(greek) {
                Some(g) => {
                    it.next();
                    out.push(g);
                }
                None => out.push('&'),
            },
            _ => out.push(c),
        }
    }
    out
}

fn superscript(c: char) -> char {
    match c {
        '0' => '⁰',
        '1' => '¹',
        '2' => '²',
        '3' => '³',
        '4'..='9' => char::from_u32('⁴' as u32 + (c as u32 - '4' as u32)).unwrap_or(c),
        '/' => '⁄',
        _ => c,
    }
}

/// Letters of the Symbol font.
fn greek(c: char) -> Option<char> {
    const LATIN: &str = "abgdezhqiklmnxoprstufcywABGDEZHQIKLMNXOPRSTUFCYWjVJ";
    const GREEK: &str = "αβγδεζηθικλμνξοπρστυφχψωΑΒΓΔΕΖΗΘΙΚΛΜΝΞΟΠΡΣΤΥΦΧΨΩϕςϑ";
    let i = LATIN.chars().position(|l| l == c)?;
    GREEK.chars().nth(i)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markup_becomes_readable() {
        for (raw, want) in [
            ("m/s^2", "m/s²"),
            ("cm^-1", "cm⁻¹"),
            ("&W", "Ω"),
            ("k&W", "kΩ"),
            ("&mW", "μW"),
            ("mm_Hg", "mmHg"),
            ("U_A1", "UA1"),
            ("E_&g", "Eγ"),
            ("(mol/l)^1^^/2", "(mol/l)¹⁄2"),
            ("a & b", "a & b"),
            ("10^4", "10⁴"),
            ("x^", "x"),
        ] {
            assert_eq!(markup(raw), want, "{raw}");
        }
    }

    #[test]
    fn encodings() {
        assert_eq!(decode(b"\xef\xbb\xbf\xc2\xb0C"), "°C");
        assert_eq!(decode(b"\xb0C \x80"), "°C €");
    }
}
