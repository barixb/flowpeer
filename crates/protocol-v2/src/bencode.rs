//! Strict canonical bencode with explicit allocation and recursion budgets.
use crate::{Error, Limits};
use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Value<'a> {
    pub kind: Kind<'a>,
    pub range: Range<usize>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind<'a> {
    Integer(i128),
    Bytes(&'a [u8]),
    List(Vec<Value<'a>>),
    Dict(Vec<(&'a [u8], Value<'a>)>),
}

impl<'a> Value<'a> {
    pub fn get(&self, key: &[u8]) -> Option<&Value<'a>> {
        match &self.kind {
            Kind::Dict(d) => d
                .binary_search_by(|(k, _)| k.cmp(&key))
                .ok()
                .map(|n| &d[n].1),
            _ => None,
        }
    }
    pub fn bytes(&self) -> Option<&'a [u8]> {
        if let Kind::Bytes(b) = self.kind {
            Some(b)
        } else {
            None
        }
    }
    pub fn integer(&self) -> Option<i128> {
        if let Kind::Integer(n) = self.kind {
            Some(n)
        } else {
            None
        }
    }
    pub fn list(&self) -> Option<&[Value<'a>]> {
        if let Kind::List(ref l) = self.kind {
            Some(l)
        } else {
            None
        }
    }
    pub fn dict(&self) -> Option<&[(&'a [u8], Value<'a>)]> {
        if let Kind::Dict(ref d) = self.kind {
            Some(d)
        } else {
            None
        }
    }
}

pub fn parse(input: &[u8], limits: Limits) -> Result<Value<'_>, Error> {
    let (value, used) = parse_prefix(input, limits)?;
    if used != input.len() {
        return Err(Error::InvalidBencode {
            offset: used,
            reason: "trailing data",
        });
    }
    Ok(value)
}

/// Useful for metadata extension messages whose bencoded header precedes payload.
pub fn parse_prefix(input: &[u8], limits: Limits) -> Result<(Value<'_>, usize), Error> {
    if input.len() > limits.max_bytes {
        return Err(Error::Limit("metadata byte size"));
    }
    let mut p = Parser {
        input,
        pos: 0,
        nodes: 0,
        limits,
    };
    let value = p.value(0)?;
    Ok((value, p.pos))
}

struct Parser<'a> {
    input: &'a [u8],
    pos: usize,
    nodes: usize,
    limits: Limits,
}
impl<'a> Parser<'a> {
    fn err(&self, s: &'static str) -> Error {
        Error::InvalidBencode {
            offset: self.pos,
            reason: s,
        }
    }
    fn value(&mut self, depth: usize) -> Result<Value<'a>, Error> {
        if depth > self.limits.max_depth {
            return Err(Error::Limit("bencode depth"));
        }
        self.nodes = self.nodes.checked_add(1).ok_or(Error::Limit("nodes"))?;
        if self.nodes > self.limits.max_nodes {
            return Err(Error::Limit("bencode nodes"));
        }
        let start = self.pos;
        let kind = match self.input.get(self.pos).copied() {
            Some(b'i') => {
                self.pos += 1;
                let begin = self.pos;
                while self.input.get(self.pos).is_some_and(|b| *b != b'e') {
                    self.pos += 1;
                }
                if self.input.get(self.pos) != Some(&b'e') {
                    return Err(self.err("unterminated integer"));
                }
                let raw = &self.input[begin..self.pos];
                if raw.is_empty()
                    || raw == b"-0"
                    || raw == b"-"
                    || raw.starts_with(b"+")
                    || (raw.len() > 1 && raw[0] == b'0')
                    || raw.starts_with(b"-0")
                    || !raw
                        .iter()
                        .enumerate()
                        .all(|(i, b)| b.is_ascii_digit() || (i == 0 && *b == b'-'))
                {
                    return Err(self.err("noncanonical integer"));
                }
                let n = std::str::from_utf8(raw)
                    .map_err(|_| self.err("integer encoding"))?
                    .parse::<i128>()
                    .map_err(|_| self.err("integer exceeds i128"))?;
                self.pos += 1;
                Kind::Integer(n)
            }
            Some(b'l') => {
                self.pos += 1;
                let mut list = Vec::new();
                while self.input.get(self.pos) != Some(&b'e') {
                    list.push(self.value(depth + 1)?);
                }
                self.pos += 1;
                Kind::List(list)
            }
            Some(b'd') => {
                self.pos += 1;
                let mut dict = Vec::new();
                let mut previous: Option<&[u8]> = None;
                while self.input.get(self.pos) != Some(&b'e') {
                    // Dictionary keys also consume node budget.
                    let key = self
                        .value(depth + 1)?
                        .bytes()
                        .ok_or_else(|| self.err("dictionary key must be bytes"))?;
                    if previous.is_some_and(|p| p >= key) {
                        return Err(self.err("keys unsorted or duplicated"));
                    }
                    previous = Some(key);
                    let value = self.value(depth + 1)?;
                    dict.push((key, value));
                }
                self.pos += 1;
                Kind::Dict(dict)
            }
            Some(b'0'..=b'9') => {
                let begin = self.pos;
                while self.input.get(self.pos).is_some_and(u8::is_ascii_digit) {
                    self.pos += 1;
                }
                if self.input.get(self.pos) != Some(&b':') {
                    return Err(self.err("byte string length separator"));
                }
                let digits = &self.input[begin..self.pos];
                if digits.len() > 1 && digits[0] == b'0' {
                    return Err(self.err("noncanonical string length"));
                }
                let len = std::str::from_utf8(digits)
                    .map_err(|_| self.err("length encoding"))?
                    .parse::<usize>()
                    .map_err(|_| self.err("string length overflow"))?;
                self.pos += 1;
                let end = self
                    .pos
                    .checked_add(len)
                    .ok_or_else(|| self.err("string length overflow"))?;
                if end > self.input.len() {
                    return Err(self.err("truncated byte string"));
                }
                let bytes = &self.input[self.pos..end];
                self.pos = end;
                Kind::Bytes(bytes)
            }
            _ => return Err(self.err("unexpected token or end of input")),
        };
        Ok(Value {
            kind,
            range: start..self.pos,
        })
    }
}

/// Small canonical construction type. Dictionaries use BTreeMap for byte ordering.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OwnedValue {
    Integer(i128),
    Bytes(Vec<u8>),
    List(Vec<OwnedValue>),
    Dict(std::collections::BTreeMap<Vec<u8>, OwnedValue>),
}
impl OwnedValue {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.write(&mut out);
        out
    }
    fn write(&self, out: &mut Vec<u8>) {
        match self {
            Self::Integer(n) => {
                out.push(b'i');
                out.extend_from_slice(n.to_string().as_bytes());
                out.push(b'e');
            }
            Self::Bytes(b) => {
                out.extend_from_slice(b.len().to_string().as_bytes());
                out.push(b':');
                out.extend_from_slice(b);
            }
            Self::List(l) => {
                out.push(b'l');
                for v in l {
                    v.write(out);
                }
                out.push(b'e');
            }
            Self::Dict(d) => {
                out.push(b'd');
                for (k, v) in d {
                    Self::Bytes(k.clone()).write(out);
                    v.write(out);
                }
                out.push(b'e');
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn canonical_and_exact_ranges() {
        let v = parse(b"d1:ai1e1:b3:fooe", Limits::default()).unwrap();
        assert_eq!(v.get(b"a").unwrap().range, 4..7);
        assert_eq!(v.get(b"b").unwrap().bytes(), Some(&b"foo"[..]));
    }
    #[test]
    fn rejects_bad_encodings() {
        for bytes in [
            b"i-0e".as_slice(),
            b"i01e",
            b"i+2e",
            b"01:x",
            b"d1:bi1e1:ai2ee",
            b"d1:ai1e1:ai2ee",
            b"3:xx",
            b"leX",
            b"i-e",
        ] {
            assert!(parse(bytes, Limits::default()).is_err(), "{bytes:?}");
        }
    }
    #[test]
    fn enforces_depth_nodes_bytes() {
        assert!(
            parse(
                b"lllee",
                Limits {
                    max_depth: 1,
                    ..Limits::default()
                }
            )
            .is_err()
        );
        assert!(
            parse(
                b"li1ei2ee",
                Limits {
                    max_nodes: 2,
                    ..Limits::default()
                }
            )
            .is_err()
        );
        assert!(
            parse(
                b"3:foo",
                Limits {
                    max_bytes: 4,
                    ..Limits::default()
                }
            )
            .is_err()
        );
    }
}
