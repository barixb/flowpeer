//! Optional Python search compatibility. Core torrent operations do not depend
//! on Python. A separate process and a Windows job are NOT a security sandbox.
pub mod codec;
#[cfg(windows)]
mod windows_process;

use codec::Scalar;
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ExtensionError {
    Disabled,
    PermissionDenied,
    InvalidConfiguration(&'static str),
    UnsupportedPlatform,
    SpawnFailed(std::io::ErrorKind),
    IsolationFailed,
    Io(std::io::ErrorKind),
    Timeout,
    Cancelled,
    OutputLimit,
    Protocol(&'static str),
    PluginFailed,
}
impl std::fmt::Display for ExtensionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for ExtensionError {}

#[derive(Clone, Default)]
pub struct Cancellation(Arc<AtomicBool>);
impl Cancellation {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }
    pub fn cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

#[derive(Clone, Debug)]
pub struct PythonConfig {
    pub enabled: bool,
    pub interpreter: PathBuf,
    pub plugin: PathBuf,
    /// Explicit local approval of unrestricted user-code execution. The job
    /// supplies lifecycle/resource limits, not file or network permissions.
    pub user_code_approved: bool,
    pub timeout: Duration,
    pub maximum_output_bytes: usize,
    pub maximum_results: usize,
    pub maximum_process_memory_bytes: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SearchRequest {
    pub id: String,
    pub query: String,
    pub category: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SearchResult {
    pub url: String,
    pub name: String,
    pub size_bytes: Option<u64>,
    pub reported_seeds: Option<u64>,
    pub reported_leechers: Option<u64>,
    pub engine_url: String,
    pub description_url: Option<String>,
    pub published_unix_seconds: Option<u64>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SearchResponse {
    pub plugin_name: String,
    pub supported_categories: Vec<String>,
    pub results: Vec<SearchResult>,
    pub stderr_bytes: usize,
}

fn validate(config: &PythonConfig, request: &SearchRequest) -> Result<String, ExtensionError> {
    if !config.enabled {
        return Err(ExtensionError::Disabled);
    }
    if !config.user_code_approved {
        return Err(ExtensionError::PermissionDenied);
    }
    if !config.interpreter.is_absolute()
        || !config.plugin.is_absolute()
        || config.plugin.extension().is_none_or(|value| value != "py")
    {
        return Err(ExtensionError::InvalidConfiguration(
            "explicit interpreter and .py plugin paths required",
        ));
    }
    if request.id.is_empty()
        || request.id.len() > 64
        || !request
            .id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return Err(ExtensionError::InvalidConfiguration("request ID"));
    }
    if request.query.len() > 512
        || request.category.len() > 32
        || !request
            .category
            .bytes()
            .all(|byte| byte.is_ascii_lowercase())
    {
        return Err(ExtensionError::InvalidConfiguration("query or category"));
    }
    if config.timeout.is_zero()
        || config.timeout > Duration::from_secs(300)
        || config.maximum_output_bytes == 0
        || config.maximum_output_bytes > 16 * 1024 * 1024
        || config.maximum_results == 0
        || config.maximum_results > 10_000
        || config.maximum_process_memory_bytes < 64 * 1024 * 1024
    {
        return Err(ExtensionError::InvalidConfiguration("resource limits"));
    }
    let input = format!(
        "{{\"v\":1,\"kind\":\"search\",\"id\":{},\"query\":{},\"category\":{}}}\n",
        codec::quote(&request.id),
        codec::quote(&request.query),
        codec::quote(&request.category)
    );
    if input.len() > 4096 {
        return Err(ExtensionError::InvalidConfiguration(
            "request message too large",
        ));
    }
    Ok(input)
}

pub fn search_python(
    config: &PythonConfig,
    request: &SearchRequest,
    cancellation: &Cancellation,
) -> Result<SearchResponse, ExtensionError> {
    let input = validate(config, request)?;
    if cancellation.cancelled() {
        return Err(ExtensionError::Cancelled);
    }
    #[cfg(windows)]
    {
        let (output, stderr_bytes) = windows_process::run(config, &input, cancellation)?;
        decode_response(&output, stderr_bytes, request, config.maximum_results)
    }
    #[cfg(not(windows))]
    {
        let _ = input;
        Err(ExtensionError::UnsupportedPlatform)
    }
}

fn text(fields: &BTreeMap<String, Scalar>, key: &str) -> Result<String, ExtensionError> {
    match fields.get(key) {
        Some(Scalar::String(value)) => Ok(value.clone()),
        _ => Err(ExtensionError::Protocol("missing text field")),
    }
}
fn optional_number(
    fields: &BTreeMap<String, Scalar>,
    key: &str,
) -> Result<Option<u64>, ExtensionError> {
    let value = text(fields, key)?;
    if value == "-1" || value.is_empty() {
        return Ok(None);
    }
    value
        .parse()
        .map(Some)
        .map_err(|_| ExtensionError::Protocol("invalid reported counter"))
}
fn allowed_url(value: &str, allow_magnet: bool) -> bool {
    !value.chars().any(|ch| ch.is_control())
        && (value.starts_with("https://")
            || value.starts_with("http://")
            || (allow_magnet && value.starts_with("magnet:?")))
}
pub fn decode_response(
    bytes: &[u8],
    stderr_bytes: usize,
    request: &SearchRequest,
    maximum_results: usize,
) -> Result<SearchResponse, ExtensionError> {
    let output =
        std::str::from_utf8(bytes).map_err(|_| ExtensionError::Protocol("UTF-8 required"))?;
    let mut response = SearchResponse {
        plugin_name: String::new(),
        supported_categories: Vec::new(),
        results: Vec::new(),
        stderr_bytes,
    };
    let mut hello = false;
    let mut done = false;
    for line in output.lines() {
        if done {
            return Err(ExtensionError::Protocol("data after terminal message"));
        }
        let fields = if line.starts_with('{') {
            codec::parse_object(line, 16 * 1024, 16).map_err(ExtensionError::Protocol)?
        } else if hello {
            legacy_result(line, request)?
        } else {
            return Err(ExtensionError::Protocol("handshake required"));
        };
        if fields.get("v") != Some(&Scalar::Unsigned(1)) || text(&fields, "id")? != request.id {
            return Err(ExtensionError::Protocol("version or request ID mismatch"));
        }
        match text(&fields, "kind")?.as_str() {
            "hello" if !hello => {
                if text(&fields, "capabilities")? != "search" {
                    return Err(ExtensionError::Protocol("unsupported capabilities"));
                }
                response.plugin_name = text(&fields, "plugin")?;
                response.supported_categories = text(&fields, "categories")?
                    .split(',')
                    .map(str::to_owned)
                    .collect();
                hello = true;
            }
            "result" if hello => {
                if response.results.len() >= maximum_results {
                    return Err(ExtensionError::OutputLimit);
                }
                let url = text(&fields, "link")?;
                let engine_url = text(&fields, "engine_url")?;
                let description = text(&fields, "desc_link")?;
                if !allowed_url(&url, true)
                    || !allowed_url(&engine_url, false)
                    || (description != "-1"
                        && !description.is_empty()
                        && !allowed_url(&description, false))
                {
                    return Err(ExtensionError::Protocol("unsupported URL"));
                }
                response.results.push(SearchResult {
                    url,
                    name: text(&fields, "name")?,
                    size_bytes: optional_number(&fields, "size")?,
                    reported_seeds: optional_number(&fields, "seeds")?,
                    reported_leechers: optional_number(&fields, "leech")?,
                    engine_url,
                    description_url: if description == "-1" || description.is_empty() {
                        None
                    } else {
                        Some(description)
                    },
                    published_unix_seconds: optional_number(&fields, "pub_date")?,
                });
            }
            "done" if hello => done = true,
            _ => return Err(ExtensionError::Protocol("unexpected message")),
        }
    }
    if !hello || !done {
        return Err(ExtensionError::Protocol("missing handshake or completion"));
    }
    Ok(response)
}

fn legacy_result(
    line: &str,
    request: &SearchRequest,
) -> Result<BTreeMap<String, Scalar>, ExtensionError> {
    if line.len() > 16 * 1024 {
        return Err(ExtensionError::OutputLimit);
    }
    let columns: Vec<_> = line.split('|').collect();
    if columns.len() != 7 && columns.len() != 8 {
        return Err(ExtensionError::Protocol("legacy search result columns"));
    }
    let names = [
        "link",
        "name",
        "size",
        "seeds",
        "leech",
        "engine_url",
        "desc_link",
        "pub_date",
    ];
    let mut fields = BTreeMap::new();
    fields.insert("v".into(), Scalar::Unsigned(1));
    fields.insert("kind".into(), Scalar::String("result".into()));
    fields.insert("id".into(), Scalar::String(request.id.clone()));
    for (index, key) in names.into_iter().enumerate() {
        let value = columns.get(index).copied().unwrap_or("-1");
        let value = if key == "name" {
            percent_decode(value)?
        } else {
            value.to_owned()
        };
        fields.insert(key.into(), Scalar::String(value));
    }
    Ok(fields)
}
fn percent_decode(input: &str) -> Result<String, ExtensionError> {
    let mut out = Vec::new();
    let bytes = input.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let pair = bytes
                .get(at + 1..at + 3)
                .ok_or(ExtensionError::Protocol("percent encoding"))?;
            let text = std::str::from_utf8(pair)
                .map_err(|_| ExtensionError::Protocol("percent encoding"))?;
            out.push(
                u8::from_str_radix(text, 16)
                    .map_err(|_| ExtensionError::Protocol("percent encoding"))?,
            );
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(out).map_err(|_| ExtensionError::Protocol("result name UTF-8"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn disabled_or_unapproved_plugins_never_spawn() {
        let mut config = PythonConfig {
            enabled: false,
            interpreter: "C:\\not-run.exe".into(),
            plugin: "C:\\not-run.py".into(),
            user_code_approved: false,
            timeout: Duration::from_secs(1),
            maximum_output_bytes: 4096,
            maximum_results: 10,
            maximum_process_memory_bytes: 128 * 1024 * 1024,
        };
        let request = SearchRequest {
            id: "1".into(),
            query: "test".into(),
            category: "all".into(),
        };
        assert_eq!(
            search_python(&config, &request, &Cancellation::default()),
            Err(ExtensionError::Disabled)
        );
        config.enabled = true;
        assert_eq!(
            search_python(&config, &request, &Cancellation::default()),
            Err(ExtensionError::PermissionDenied)
        );
    }
    #[test]
    fn response_requires_matching_request_and_terminal_message() {
        let request = SearchRequest {
            id: "r1".into(),
            query: "query".into(),
            category: "all".into(),
        };
        let hello = "{\"v\":1,\"id\":\"r1\",\"kind\":\"hello\",\"plugin\":\"Fixture\",\"categories\":\"all\",\"capabilities\":\"search\"}\n";
        assert!(decode_response(hello.as_bytes(), 0, &request, 10).is_err());
        let complete = format!("{hello}{{\"v\":1,\"id\":\"r1\",\"kind\":\"done\"}}\n");
        assert_eq!(
            decode_response(complete.as_bytes(), 0, &request, 10)
                .unwrap()
                .plugin_name,
            "Fixture"
        );
        assert!(decode_response(complete.replace("r1", "r2").as_bytes(), 0, &request, 10).is_err());
    }

    #[test]
    fn documented_legacy_output_supports_percent_encoded_delimiters() {
        let request = SearchRequest {
            id: "legacy".into(),
            query: "test".into(),
            category: "all".into(),
        };
        let output = "{\"v\":1,\"id\":\"legacy\",\"kind\":\"hello\",\"plugin\":\"Fixture\",\"categories\":\"all\",\"capabilities\":\"search\"}\nmagnet:?xt=urn:btih:0000000000000000000000000000000000000000|test%7C%C3%A0|123|5|-1|https://example.test|-1\n{\"v\":1,\"id\":\"legacy\",\"kind\":\"done\"}\n";
        let response = decode_response(output.as_bytes(), 0, &request, 10).unwrap();
        assert_eq!(response.results[0].name, "test|à");
        assert_eq!(response.results[0].published_unix_seconds, None);
        assert!(
            decode_response(
                output.replace("magnet:?", "file://").as_bytes(),
                0,
                &request,
                10
            )
            .is_err()
        );
    }

    #[cfg(windows)]
    fn configured_fixture(code: &str) -> (PythonConfig, PathBuf) {
        let interpreter = std::env::var_os("BURSTPEER_TEST_PYTHON")
            .expect("Set BURSTPEER_TEST_PYTHON to an explicit Python executable");
        let folder = std::env::temp_dir().join(format!(
            "burstpeer-plugin-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&folder).unwrap();
        let plugin = folder.join("fixture_search.py");
        std::fs::write(&plugin, code).unwrap();
        (
            PythonConfig {
                enabled: true,
                interpreter: interpreter.into(),
                plugin,
                user_code_approved: true,
                timeout: Duration::from_secs(5),
                maximum_output_bytes: 64 * 1024,
                maximum_results: 10,
                maximum_process_memory_bytes: 256 * 1024 * 1024,
            },
            folder,
        )
    }
    #[cfg(windows)]
    fn remove_fixture(folder: PathBuf) {
        std::fs::remove_file(folder.join("fixture_search.py")).unwrap();
        // -I does not imply -B; suppress bytecode in the bridge runner instead.
        std::fs::remove_dir(folder).unwrap();
    }
    #[test]
    #[cfg(windows)]
    #[ignore = "Optional interpreter: set BURSTPEER_TEST_PYTHON and run --ignored"]
    fn real_python_fixture_reports_results_without_a_window() {
        let (config, folder) = configured_fixture(
            "from novaprinter import prettyPrinter\nclass fixture_search:\n name='Original fixture'\n supported_categories={'all':'0'}\n def search(self, query, category):\n  assert query=='hello+world'\n  prettyPrinter({'name':'test|à','link':'magnet:?xt=urn:btih:0000000000000000000000000000000000000000','size':123,'seeds':'5','leech':'-1','engine_url':'https://example.test'})\n",
        );
        let request = SearchRequest {
            id: "fixture1".into(),
            query: "hello world".into(),
            category: "all".into(),
        };
        let result = search_python(&config, &request, &Cancellation::default());
        remove_fixture(folder);
        let response = result.unwrap();
        assert_eq!(response.plugin_name, "Original fixture");
        assert_eq!(response.results[0].name, "test|à");
        assert_eq!(response.results[0].reported_seeds, Some(5));
        assert_eq!(response.results[0].reported_leechers, None);
    }
    #[test]
    #[cfg(windows)]
    #[ignore = "Optional interpreter: set BURSTPEER_TEST_PYTHON and run --ignored"]
    fn real_python_timeout_cancellation_and_output_limits_kill_owned_process() {
        let (mut config, folder) = configured_fixture(
            "import time\nclass fixture_search:\n name='Sleep fixture'\n supported_categories={'all':'0'}\n def search(self, query, category): time.sleep(20)\n",
        );
        let request = SearchRequest {
            id: "fixture2".into(),
            query: "test".into(),
            category: "all".into(),
        };
        config.timeout = Duration::from_millis(150);
        let started = std::time::Instant::now();
        assert_eq!(
            search_python(&config, &request, &Cancellation::default()),
            Err(ExtensionError::Timeout)
        );
        assert!(started.elapsed() < Duration::from_secs(5));
        config.timeout = Duration::from_secs(5);
        let cancellation = Cancellation::default();
        let clone = cancellation.clone();
        let join = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            clone.cancel();
        });
        assert_eq!(
            search_python(&config, &request, &cancellation),
            Err(ExtensionError::Cancelled)
        );
        join.join().unwrap();
        std::fs::write(&config.plugin, "class fixture_search:\n name='Flood fixture'\n supported_categories={'all':'0'}\n def search(self, query, category): print('x'*100000)\n").unwrap();
        config.maximum_output_bytes = 4096;
        assert_eq!(
            search_python(&config, &request, &Cancellation::default()),
            Err(ExtensionError::OutputLimit)
        );
        remove_fixture(folder);
    }
}
