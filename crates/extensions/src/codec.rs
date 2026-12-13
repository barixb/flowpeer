//! Bounded, flat JSON-object codec for the versioned extension protocol.
//! Nested values are deliberately unsupported in protocol version 1.
use std::collections::BTreeMap;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Scalar {
    String(String),
    Unsigned(u64),
    Boolean(bool),
    Null,
}

pub fn quote(value: &str) -> String {
    let mut out = String::from("\"");
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if ch < ' ' => out.push_str(&format!("\\u{:04x}", ch as u32)),
            ch => out.push(ch),
        }
    }
    out.push('"');
    out
}

pub fn parse_object(
    input: &str,
    max_bytes: usize,
    max_fields: usize,
) -> Result<BTreeMap<String, Scalar>, &'static str> {
    if input.len() > max_bytes {
        return Err("message_too_large");
    }
    let mut cursor = Cursor { input, at: 0 };
    cursor.whitespace();
    cursor.expect(b'{')?;
    let mut fields = BTreeMap::new();
    cursor.whitespace();
    if cursor.peek() == Some(b'}') {
        cursor.at += 1;
    } else {
        loop {
            if fields.len() >= max_fields {
                return Err("too_many_fields");
            }
            cursor.whitespace();
            let key = cursor.string()?;
            cursor.whitespace();
            cursor.expect(b':')?;
            cursor.whitespace();
            let value = match cursor.peek() {
                Some(b'"') => Scalar::String(cursor.string()?),
                Some(b'0'..=b'9') => {
                    let start = cursor.at;
                    while cursor.peek().is_some_and(|byte| byte.is_ascii_digit()) {
                        cursor.at += 1;
                    }
                    let text = &input[start..cursor.at];
                    if text.len() > 1 && text.starts_with('0') {
                        return Err("invalid_number");
                    }
                    Scalar::Unsigned(text.parse().map_err(|_| "integer_overflow")?)
                }
                Some(b't') => {
                    cursor.literal("true")?;
                    Scalar::Boolean(true)
                }
                Some(b'f') => {
                    cursor.literal("false")?;
                    Scalar::Boolean(false)
                }
                Some(b'n') => {
                    cursor.literal("null")?;
                    Scalar::Null
                }
                _ => return Err("unsupported_value"),
            };
            if fields.insert(key, value).is_some() {
                return Err("duplicate_field");
            }
            cursor.whitespace();
            match cursor.peek() {
                Some(b',') => cursor.at += 1,
                Some(b'}') => {
                    cursor.at += 1;
                    break;
                }
                _ => return Err("object_separator"),
            }
        }
    }
    cursor.whitespace();
    if cursor.at != input.len() {
        return Err("trailing_data");
    }
    Ok(fields)
}

struct Cursor<'a> {
    input: &'a str,
    at: usize,
}
impl Cursor<'_> {
    fn peek(&self) -> Option<u8> {
        self.input.as_bytes().get(self.at).copied()
    }
    fn whitespace(&mut self) {
        while self
            .peek()
            .is_some_and(|ch| matches!(ch, b' ' | b'\n' | b'\r' | b'\t'))
        {
            self.at += 1;
        }
    }
    fn expect(&mut self, value: u8) -> Result<(), &'static str> {
        if self.peek() != Some(value) {
            return Err("unexpected_token");
        }
        self.at += 1;
        Ok(())
    }
    fn literal(&mut self, value: &str) -> Result<(), &'static str> {
        if !self.input[self.at..].starts_with(value) {
            return Err("invalid_literal");
        }
        self.at += value.len();
        Ok(())
    }
    fn hex4(&mut self) -> Result<u16, &'static str> {
        let bytes = self
            .input
            .as_bytes()
            .get(self.at..self.at + 4)
            .ok_or("short_unicode_escape")?;
        let mut value = 0u16;
        for byte in bytes {
            value = value.checked_mul(16).ok_or("invalid_hex")?
                + match byte {
                    b'0'..=b'9' => u16::from(byte - b'0'),
                    b'a'..=b'f' => u16::from(byte - b'a' + 10),
                    b'A'..=b'F' => u16::from(byte - b'A' + 10),
                    _ => return Err("invalid_hex"),
                };
        }
        self.at += 4;
        Ok(value)
    }
    fn string(&mut self) -> Result<String, &'static str> {
        self.expect(b'"')?;
        let mut out = String::new();
        loop {
            let ch = self.input[self.at..]
                .chars()
                .next()
                .ok_or("unterminated_string")?;
            self.at += ch.len_utf8();
            match ch {
                '"' => return Ok(out),
                '\\' => {
                    let escape = self.peek().ok_or("unterminated_escape")?;
                    self.at += 1;
                    match escape {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{8}'),
                        b'f' => out.push('\u{c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let high = self.hex4()?;
                            let code = if (0xd800..=0xdbff).contains(&high) {
                                self.expect(b'\\')?;
                                self.expect(b'u')?;
                                let low = self.hex4()?;
                                if !(0xdc00..=0xdfff).contains(&low) {
                                    return Err("invalid_surrogate");
                                }
                                0x10000 + ((u32::from(high) - 0xd800) << 10) + u32::from(low)
                                    - 0xdc00
                            } else {
                                u32::from(high)
                            };
                            out.push(char::from_u32(code).ok_or("invalid_unicode_scalar")?);
                        }
                        _ => return Err("invalid_escape"),
                    }
                }
                ch if ch < ' ' => return Err("control_character"),
                ch => out.push(ch),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn strings_roundtrip_unicode_and_delimiters() {
        let text = "città|\"\\\n🦀";
        let parsed = parse_object(&format!("{{\"text\":{}}}", quote(text)), 1024, 4).unwrap();
        assert_eq!(parsed["text"], Scalar::String(text.into()));
        assert_eq!(
            parse_object("{\"x\":\"\\ud83e\\udd80\"}", 100, 4).unwrap()["x"],
            Scalar::String("🦀".into())
        );
    }
    #[test]
    fn malformed_duplicate_and_nested_values_are_rejected() {
        for input in [
            "{\"x\":1,\"x\":2}",
            "{\"x\":01}",
            "{\"x\":{}}",
            "{\"x\":\"\\ud800\"}",
            "{}x",
            "{\"x\":1,}",
        ] {
            assert!(parse_object(input, 100, 4).is_err(), "{input}");
        }
        assert!(parse_object("{\"a\":1}", 4, 4).is_err());
        assert!(parse_object("{\"a\":1,\"b\":2}", 100, 1).is_err());
    }
}
