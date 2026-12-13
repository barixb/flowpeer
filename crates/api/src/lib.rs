//! Opt-in, authenticated loopback API. No socket is opened on import.
pub mod http;
use burstpeer_application::Application;
use http::{Request, json_string as quote};
use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    time::Duration,
};

pub fn session_json(app: &Application) -> Result<String, String> {
    let s = app.snapshot().map_err(|e| e.to_string())?;
    let torrents=s.torrents.iter().map(|t|format!("{{\"id\":{},\"name\":{},\"lifecycle\":{},\"activity\":{},\"total_bytes\":{},\"verified_bytes\":{},\"downloaded_bytes\":{},\"uploaded_bytes\":{},\"download_bps\":{},\"upload_bps\":{},\"rate_absence\":{},\"connected_peers\":{},\"error\":{}}}",quote(&t.id.to_string()),quote(&t.name),quote(&format!("{:?}",t.lifecycle)),quote(&format!("{:?}",t.activity)),t.total_bytes,t.verified_bytes,t.downloaded_bytes,t.uploaded_bytes,t.download_rate.value().map(u64::to_string).unwrap_or("null".into()),t.upload_rate.value().map(u64::to_string).unwrap_or("null".into()),if t.download_rate.value().is_some() && t.upload_rate.value().is_some() { "null".into() } else { quote("rate_not_observed") },t.connected_peers,t.error.as_ref().map(|e|quote(&e.to_string())).unwrap_or("null".into()))).collect::<Vec<_>>().join(",");
    let caps = s
        .capabilities
        .iter()
        .map(|c| {
            format!(
                "{{\"name\":{},\"state\":{},\"limitations\":[{}]}}",
                quote(&c.name),
                quote(&format!("{:?}", c.state)),
                c.limitations
                    .iter()
                    .map(|v| quote(v))
                    .collect::<Vec<_>>()
                    .join(",")
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    Ok(format!(
        "{{\"schema_version\":1,\"session_id\":{},\"generation\":{},\"revision\":{},\"sequence\":{},\"torrents\":[{torrents}],\"capabilities\":[{caps}],\"connected_peers\":{},\"listen_addr\":{},\"release_ready\":false}}",
        quote(&s.id.to_string()),
        s.generation,
        s.revision.0,
        s.sequence,
        s.peers.len(),
        app.listen_addr()
            .map(|a| quote(&a.to_string()))
            .unwrap_or("null".into())
    ))
}
pub fn settings_json(app: &Application) -> String {
    let values = app
        .settings
        .iter()
        .map(|(k, v)| {
            let effective = app.effective_setting(k);
            format!(
                "{}:{{\"requested\":{},\"effective\":{},\"effective_absence\":{}}}",
                quote(k),
                quote(v),
                effective
                    .as_ref()
                    .map(|v| quote(v))
                    .unwrap_or("null".into()),
                if effective.is_some() {
                    "null".into()
                } else {
                    quote("not_applied_to_transfer_engine")
                }
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{{\"revision\":{},\"values\":{{{values}}}}}",
        app.settings.revision
    )
}
pub fn dispatch(app: &mut Application, request: &Request) -> (u16, &'static str, String) {
    let path = request.target.split('?').next().unwrap_or("");
    match (request.method.as_str(), path) {
        ("GET", "/api/v1/session" | "/api/v1/torrents" | "/api/v1/capabilities") => {
            match session_json(app) {
                Ok(body) => (200, "application/json", body),
                Err(e) => (500, "application/json", error_json(&e)),
            }
        }
        ("GET", "/api/v1/settings") => (200, "application/json", settings_json(app)),
        ("GET", "/api/v2/app/version") => (
            200,
            "text/plain; charset=utf-8",
            format!("flowpeer/{}", burstpeer_application::PRODUCT_VERSION),
        ),
        ("GET", "/api/v2/transfer/info") => {
            let s = match app.snapshot() {
                Ok(s) => s,
                Err(e) => return (500, "application/json", error_json(&e.to_string())),
            };
            (
                200,
                "application/json",
                format!(
                    "{{\"dl_info_speed\":{},\"up_info_speed\":{},\"dl_info_data\":{},\"up_info_data\":{},\"connection_status\":null,\"burstpeer_absence\":\"global_connection_status_not_observed\"}}",
                    s.download_rate
                        .value()
                        .map(u64::to_string)
                        .unwrap_or("null".into()),
                    s.upload_rate
                        .value()
                        .map(u64::to_string)
                        .unwrap_or("null".into()),
                    s.downloaded_bytes,
                    s.uploaded_bytes
                ),
            )
        }
        ("POST", "/api/v1/settings") => {
            let body = match std::str::from_utf8(&request.body) {
                Ok(v) => v,
                Err(_) => return (400, "application/json", error_json("invalid_utf8")),
            };
            let Some((key, value)) = body.split_once('\t') else {
                return (
                    400,
                    "application/json",
                    error_json("expected key<TAB>value"),
                );
            };
            match app.set_setting(key, value, Some(app.settings.revision)) {
                Ok(()) => (200, "application/json", settings_json(app)),
                Err(e) => (400, "application/json", error_json(&e.to_string())),
            }
        }
        _ => (
            404,
            "application/json",
            error_json("endpoint_not_implemented: consult docs/api/README.md"),
        ),
    }
}
fn error_json(message: &str) -> String {
    format!("{{\"error\":{}}}", quote(message))
}
/// Blocks on a listener only when explicitly invoked. Returns on the first fatal I/O error.
/// Local HTTP is the only supported transport; remote/LAN binding is rejected.
pub fn serve(mut app: Application, address: SocketAddr, token: String) -> Result<(), String> {
    if !address.ip().is_loopback() || address.port() == 0 {
        return Err("API must bind an explicit loopback port".into());
    }
    if token.len() < 32 || token.len() > 512 || !token.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("Token must contain 32..=512 printable ASCII characters".into());
    }
    let listener = TcpListener::bind(address)
        .map_err(|e| format!("API listener unavailable: {}", e.kind()))?;
    for connection in listener.incoming() {
        let mut connection = connection.map_err(|_| "API accept failed")?;
        connection
            .set_read_timeout(Some(Duration::from_secs(3)))
            .map_err(|_| "API timeout configuration failed")?;
        connection
            .set_write_timeout(Some(Duration::from_secs(3)))
            .map_err(|_| "API timeout configuration failed")?;
        let reply = match read_request(&mut connection) {
            Ok(request) if http::authorized(&request, address.port(), &token) => {
                let (status, kind, body) = dispatch(&mut app, &request);
                http::response(status, kind, &body)
            }
            Ok(_) => http::response(401, "application/json", &error_json("unauthorized")),
            Err(_) => http::response(
                400,
                "application/json",
                &error_json("invalid_or_oversized_request"),
            ),
        };
        let _ = connection.write_all(&reply);
    }
    Ok(())
}
fn read_request(stream: &mut TcpStream) -> Result<Request, String> {
    let mut buffer = Vec::new();
    let mut chunk = [0; 4096];
    let mut expected = None;
    loop {
        let n = stream.read(&mut chunk).map_err(|_| "request_read_failed")?;
        if n == 0 {
            return Err("incomplete_request".into());
        }
        buffer.extend_from_slice(&chunk[..n]);
        if expected.is_none() {
            if let Some(end) = buffer.windows(4).position(|w| w == b"\r\n\r\n") {
                if end > http::MAX_HEADER_BYTES {
                    return Err("headers_too_large".into());
                }
                let head = std::str::from_utf8(&buffer[..end]).map_err(|_| "header_encoding")?;
                let mut length = 0usize;
                let mut found = false;
                for line in head.split("\r\n").skip(1) {
                    if let Some((key, value)) = line.split_once(':') {
                        if key.eq_ignore_ascii_case("content-length") {
                            if found {
                                return Err("duplicate_content_length".into());
                            }
                            found = true;
                            let value = value.trim();
                            if !value.bytes().all(|b| b.is_ascii_digit()) {
                                return Err("invalid_content_length".into());
                            }
                            length = value.parse().map_err(|_| "invalid_content_length")?;
                        }
                    }
                }
                if length > http::MAX_BODY_BYTES {
                    return Err("body_too_large".into());
                }
                expected = Some(end + 4 + length);
            } else if buffer.len() > http::MAX_HEADER_BYTES {
                return Err("headers_too_large".into());
            }
        }
        if let Some(expected) = expected {
            if buffer.len() >= expected {
                return http::parse(&buffer).map_err(str::to_owned);
            }
        }
    }
}
