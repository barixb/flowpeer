//! Bounded HTTP/1 request codec and explicit local API authorization.
use std::collections::BTreeMap;
pub const MAX_HEADER_BYTES: usize = 16 * 1024;
pub const MAX_BODY_BYTES: usize = 1024 * 1024;
#[derive(Debug)]
pub struct Request {
    pub method: String,
    pub target: String,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
}
pub fn parse(bytes: &[u8]) -> Result<Request, &'static str> {
    let split = bytes
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or("incomplete_headers")?;
    if split > MAX_HEADER_BYTES {
        return Err("headers_too_large");
    }
    let head = std::str::from_utf8(&bytes[..split]).map_err(|_| "header_encoding")?;
    let mut lines = head.split("\r\n");
    let first = lines.next().ok_or("request_line")?;
    let parts: Vec<_> = first.split(' ').collect();
    if parts.len() != 3
        || parts[2] != "HTTP/1.1"
        || !parts[1].starts_with('/')
        || parts[1].contains('#')
    {
        return Err("request_line");
    }
    if !matches!(parts[0], "GET" | "POST") {
        return Err("method_not_allowed");
    }
    let mut headers = BTreeMap::new();
    for line in lines {
        let (k, v) = line.split_once(':').ok_or("header_format")?;
        if k.is_empty() || !k.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-') {
            return Err("header_name");
        }
        let key = k.to_ascii_lowercase();
        if headers.insert(key, v.trim().to_owned()).is_some() {
            return Err("duplicate_header");
        }
    }
    if headers.contains_key("transfer-encoding") {
        return Err("transfer_encoding_not_supported");
    }
    let length = match headers.get("content-length") {
        Some(v) => {
            if v.is_empty() || !v.bytes().all(|b| b.is_ascii_digit()) {
                return Err("content_length");
            }
            v.parse::<usize>().map_err(|_| "content_length")?
        }
        None => 0,
    };
    if length > MAX_BODY_BYTES {
        return Err("body_too_large");
    }
    let body = &bytes[split + 4..];
    if body.len() != length {
        return Err("body_length");
    }
    Ok(Request {
        method: parts[0].into(),
        target: parts[1].into(),
        headers,
        body: body.to_vec(),
    })
}
pub fn authorized(request: &Request, port: u16, token: &str) -> bool {
    if token.len() < 32 {
        return false;
    }
    let host = request
        .headers
        .get("host")
        .map(String::as_str)
        .unwrap_or("");
    if ![
        format!("127.0.0.1:{port}"),
        format!("localhost:{port}"),
        format!("[::1]:{port}"),
    ]
    .iter()
    .any(|v| v == host)
    {
        return false;
    }
    // Cross-origin browser access is denied even with a token. Native callers omit Origin.
    if request.headers.contains_key("origin") || request.headers.contains_key("sec-fetch-site") {
        return false;
    }
    let expected = format!("Bearer {token}");
    let actual = request
        .headers
        .get("authorization")
        .map(String::as_bytes)
        .unwrap_or(&[]);
    let mut diff = expected.len() ^ actual.len();
    for (i, b) in expected.bytes().enumerate() {
        diff |= (b ^ actual.get(i).copied().unwrap_or(0)) as usize;
    }
    diff == 0
}
pub fn response(status: u16, content_type: &str, body: &str) -> Vec<u8> {
    let phrase = match status {
        200 => "OK",
        202 => "Accepted",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        409 => "Conflict",
        413 => "Payload Too Large",
        _ => "Internal Server Error",
    };
    format!("HTTP/1.1 {status} {phrase}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n{body}",body.len()).into_bytes()
}
pub fn json_string(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c < ' ' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_smuggling_and_browser_requests() {
        for raw in [
            "POST / HTTP/1.1\r\nContent-Length: 0\r\nContent-Length: 1\r\n\r\n",
            "POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n",
            "GET / HTTP/1.1\r\nContent-Length: +0\r\n\r\n",
        ] {
            assert!(parse(raw.as_bytes()).is_err());
        }
        let token = "a".repeat(32);
        let raw = format!(
            "GET / HTTP/1.1\r\nHost: localhost:56026\r\nAuthorization: Bearer {token}\r\nOrigin: https://evil.test\r\n\r\n"
        );
        assert!(!authorized(&parse(raw.as_bytes()).unwrap(), 56026, &token));
    }
    #[test]
    fn token_and_host_both_required() {
        let token = "a".repeat(32);
        let raw = format!(
            "GET /api/v1/session HTTP/1.1\r\nHost: 127.0.0.1:56026\r\nAuthorization: Bearer {token}\r\n\r\n"
        );
        assert!(authorized(&parse(raw.as_bytes()).unwrap(), 56026, &token));
        assert!(!authorized(&parse(raw.as_bytes()).unwrap(), 56027, &token));
        assert_eq!(json_string("a\n\"b"), "\"a\\n\\\"b\"");
    }
}
