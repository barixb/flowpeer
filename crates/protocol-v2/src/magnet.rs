use crate::Error;
use crate::hash::hex;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Magnet {
    pub info_hash_v1: Option<[u8; 20]>,
    pub info_hash_v2: Option<[u8; 32]>,
    pub display_name: Option<String>,
    pub trackers: Vec<String>,
    pub peers: Vec<String>,
}

pub fn parse_magnet(uri: &str) -> Result<Magnet, Error> {
    if uri.len() > 64 * 1024 {
        return Err(Error::Limit("magnet size"));
    }
    let query = uri
        .strip_prefix("magnet:?")
        .ok_or(Error::Invalid("magnet scheme"))?;
    let mut result = Magnet {
        info_hash_v1: None,
        info_hash_v2: None,
        display_name: None,
        trackers: Vec::new(),
        peers: Vec::new(),
    };
    for (number, part) in query.split('&').enumerate() {
        if number >= 256 {
            return Err(Error::Limit("magnet parameter count"));
        }
        let (key, value) = part
            .split_once('=')
            .ok_or(Error::Invalid("magnet parameter"))?;
        let key = percent_decode(key)?;
        let value = percent_decode(value)?;
        match key.as_str() {
            "xt" => {
                if let Some(h) = value.strip_prefix("urn:btih:") {
                    let parsed = if h.len() == 40 {
                        decode_hex::<20>(h)?
                    } else if h.len() == 32 {
                        decode_base32_20(h)?
                    } else {
                        return Err(Error::Invalid("btih length"));
                    };
                    if result.info_hash_v1.is_some_and(|x| x != parsed) {
                        return Err(Error::Integrity("conflicting magnet v1 hashes"));
                    }
                    result.info_hash_v1 = Some(parsed);
                } else if let Some(h) = value.strip_prefix("urn:btmh:") {
                    let tagged = decode_hex::<34>(h)?;
                    if tagged[..2] != [0x12, 0x20] {
                        return Err(Error::Invalid("unsupported btmh multihash"));
                    }
                    let parsed: [u8; 32] = tagged[2..].try_into().unwrap();
                    if result.info_hash_v2.is_some_and(|x| x != parsed) {
                        return Err(Error::Integrity("conflicting magnet v2 hashes"));
                    }
                    result.info_hash_v2 = Some(parsed);
                }
            }
            "dn" => {
                if value.len() > 4096 {
                    return Err(Error::Limit("display name"));
                }
                if result.display_name.is_none() {
                    result.display_name = Some(value);
                }
            }
            "tr" => {
                if value.len() > 4096 || result.trackers.len() >= 64 {
                    return Err(Error::Limit("magnet trackers"));
                }
                if !result.trackers.contains(&value) {
                    result.trackers.push(value);
                }
            }
            "x.pe" => {
                if value.len() > 1024 || result.peers.len() >= 64 {
                    return Err(Error::Limit("magnet peers"));
                }
                if !result.peers.contains(&value) {
                    result.peers.push(value);
                }
            }
            _ => {}
        }
    }
    if result.info_hash_v1.is_none() && result.info_hash_v2.is_none() {
        return Err(Error::Missing("supported magnet xt"));
    }
    Ok(result)
}

impl Magnet {
    pub fn to_uri(&self) -> String {
        let mut fields = Vec::new();
        if let Some(h) = self.info_hash_v1 {
            fields.push(format!("xt=urn:btih:{}", hex(&h)));
        }
        if let Some(h) = self.info_hash_v2 {
            fields.push(format!("xt=urn:btmh:1220{}", hex(&h)));
        }
        if let Some(n) = &self.display_name {
            fields.push(format!("dn={}", percent_encode(n.as_bytes())));
        }
        for t in &self.trackers {
            fields.push(format!("tr={}", percent_encode(t.as_bytes())));
        }
        for p in &self.peers {
            fields.push(format!("x.pe={}", percent_encode(p.as_bytes())));
        }
        format!("magnet:?{}", fields.join("&"))
    }
}

fn percent_decode(text: &str) -> Result<String, Error> {
    let b = text.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' => {
                if i + 2 >= b.len() {
                    return Err(Error::Invalid("percent escape"));
                }
                out.push((digit(b[i + 1])? << 4) | digit(b[i + 2])?);
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    if out.iter().any(|b| *b < 32 || *b == 127) {
        return Err(Error::Invalid("control character in magnet"));
    }
    String::from_utf8(out).map_err(|_| Error::Invalid("magnet UTF-8"))
}
pub fn percent_encode(bytes: &[u8]) -> String {
    let mut out = String::new();
    for b in bytes {
        if b.is_ascii_alphanumeric() || b"-._~".contains(b) {
            out.push(*b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}
fn digit(b: u8) -> Result<u8, Error> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => Err(Error::Invalid("hex digit")),
    }
}
pub fn decode_hex<const N: usize>(text: &str) -> Result<[u8; N], Error> {
    if text.len() != N * 2 {
        return Err(Error::Invalid("hex length"));
    }
    let mut out = [0u8; N];
    for (o, c) in out.iter_mut().zip(text.as_bytes().chunks_exact(2)) {
        *o = digit(c[0])? * 16 + digit(c[1])?;
    }
    Ok(out)
}
fn decode_base32_20(text: &str) -> Result<[u8; 20], Error> {
    let mut out = [0u8; 20];
    let mut buffer = 0u32;
    let mut bits = 0;
    let mut index = 0;
    for b in text.bytes() {
        let n = match b.to_ascii_uppercase() {
            b'A'..=b'Z' => b.to_ascii_uppercase() - b'A',
            b'2'..=b'7' => b - b'2' + 26,
            _ => return Err(Error::Invalid("base32 btih")),
        };
        buffer = (buffer << 5) | (n as u32);
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out[index] = (buffer >> bits) as u8;
            index += 1;
        }
    }
    if index != 20 || bits != 0 {
        return Err(Error::Invalid("base32 length"));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hybrid_roundtrip() {
        let uri = format!(
            "magnet:?xt=urn:btih:{}&xt=urn:btmh:1220{}&dn=hello%20world&tr=https%3A%2F%2Ftracker.invalid%2Fa",
            "11".repeat(20),
            "22".repeat(32)
        );
        let m = parse_magnet(&uri).unwrap();
        assert_eq!(m.info_hash_v1, Some([0x11; 20]));
        assert_eq!(m.info_hash_v2, Some([0x22; 32]));
        assert_eq!(m, parse_magnet(&m.to_uri()).unwrap());
    }
    #[test]
    fn base32_and_conflicting_rejected() {
        let m = parse_magnet("magnet:?xt=urn:btih:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA").unwrap();
        assert_eq!(m.info_hash_v1, Some([0; 20]));
        let uri = format!(
            "magnet:?xt=urn:btih:{}&xt=urn:btih:{}",
            "00".repeat(20),
            "ff".repeat(20)
        );
        assert!(parse_magnet(&uri).is_err());
        assert!(parse_magnet("magnet:?dn=%00x").is_err());
        assert!(parse_magnet("magnet:?xt=urn:btmh:1122").is_err());
    }
}
