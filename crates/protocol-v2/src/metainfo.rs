use crate::{
    Error, Limits,
    bencode::{self, OwnedValue, Value},
    hash::{sha1, sha256},
    merkle,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TorrentFormat {
    V1,
    V2,
    Hybrid,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TorrentFile {
    /// Validated relative metadata components, without a display-only root prefix.
    pub path: Vec<String>,
    pub length: u64,
    pub padding: bool,
    pub pieces_root: Option<[u8; 32]>,
    /// V1 concatenation offset, or V2 aligned logical offset.
    pub offset: u64,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Metainfo {
    pub name: String,
    pub format: TorrentFormat,
    pub info_hash_v1: Option<[u8; 20]>,
    pub info_hash_v2: Option<[u8; 32]>,
    pub piece_length: u64,
    pub files: Vec<TorrentFile>,
    /// Payload bytes excluding explicit hybrid padding.
    pub total_length: u64,
    /// Address-space bytes including V1/hybrid padding or V2 inter-file gaps.
    pub logical_length: u64,
    pub pieces_v1: Vec<[u8; 20]>,
    pub piece_layers: BTreeMap<[u8; 32], Vec<[u8; 32]>>,
    pub private: bool,
    pub trackers: Vec<String>,
    pub tracker_tiers: Vec<Vec<String>>,
    pub web_seeds: Vec<String>,
    pub ssl_certificate: Option<Vec<u8>>,
    pub raw: Vec<u8>,
    pub info_range: Range<usize>,
}
pub type TorrentMetadata = Metainfo;

pub fn parse_torrent(bytes: &[u8]) -> Result<TorrentMetadata, Error> {
    parse_metainfo(bytes, Limits::default())
}

pub fn parse_metainfo(bytes: &[u8], limits: Limits) -> Result<Metainfo, Error> {
    let root = bencode::parse(bytes, limits)?;
    if root.dict().is_none() {
        return Err(Error::Invalid("metainfo dictionary"));
    }
    let info = field(&root, b"info", "info")?;
    if info.dict().is_none() {
        return Err(Error::Invalid("info dictionary"));
    }
    // Future metadata versions are reported before validating the remaining fields.
    let version = match info.get(b"meta version") {
        Some(v) => {
            let n = v.integer().ok_or(Error::Invalid("meta version"))?;
            if n != 2 {
                return Err(Error::UnsupportedVersion(n));
            }
            Some(n)
        }
        None => None,
    };
    let name = text(field(info, b"name", "name")?, "name")?;
    validate_path_component(&name)?;
    let piece_length = unsigned(
        field(info, b"piece length", "piece length")?,
        "piece length",
    )?;
    if piece_length == 0 || piece_length > limits.max_piece_length {
        return Err(Error::Limit("piece length"));
    }
    if version.is_some() {
        merkle::valid_piece_length(piece_length)?;
    }
    let private = match info.get(b"private") {
        None => false,
        Some(v) => match v.integer() {
            Some(0) => false,
            Some(1) => true,
            _ => return Err(Error::Invalid("private flag")),
        },
    };
    let has_v1 = info.get(b"pieces").is_some();
    let has_v2 = version.is_some();
    if !has_v1 && !has_v2 {
        return Err(Error::Missing("pieces or meta version"));
    }
    let mut pieces_v1 = Vec::new();
    let mut v1files = Vec::new();
    let mut v1len = 0u64;
    if has_v1 {
        let pieces = field(info, b"pieces", "pieces")?
            .bytes()
            .ok_or(Error::Invalid("pieces bytes"))?;
        if pieces.len() % 20 != 0 {
            return Err(Error::Invalid("v1 piece hash length"));
        }
        pieces_v1 = pieces
            .chunks_exact(20)
            .map(|p| p.try_into().unwrap())
            .collect();
        let single = info.get(b"length");
        let multi = info.get(b"files");
        if single.is_some() == multi.is_some() {
            return Err(Error::Invalid("v1 length/files exclusivity"));
        }
        if let Some(length) = single {
            let length = unsigned(length, "length")?;
            v1files.push(TorrentFile {
                path: vec![name.clone()],
                length,
                padding: false,
                pieces_root: None,
                offset: 0,
            });
            v1len = length;
        }
        if let Some(list) = multi {
            let list = list.list().ok_or(Error::Invalid("files list"))?;
            if list.is_empty() || list.len() > limits.max_files {
                return Err(Error::Limit("file count"));
            }
            for entry in list {
                if entry.dict().is_none() {
                    return Err(Error::Invalid("file dictionary"));
                }
                let length = unsigned(field(entry, b"length", "file length")?, "file length")?;
                let path = field(entry, b"path", "file path")?
                    .list()
                    .ok_or(Error::Invalid("file path list"))?
                    .iter()
                    .map(|x| text(x, "path element"))
                    .collect::<Result<Vec<_>, _>>()?;
                validate_path(&path)?;
                let attrs = attrs(entry)?;
                if attrs.contains(&b'l') {
                    return Err(Error::Invalid("symlink storage not supported"));
                }
                v1files.push(TorrentFile {
                    path,
                    length,
                    padding: attrs.contains(&b'p'),
                    pieces_root: None,
                    offset: v1len,
                });
                v1len = v1len
                    .checked_add(length)
                    .ok_or(Error::Limit("total file length"))?;
            }
        }
        if v1files.len() > limits.max_files {
            return Err(Error::Limit("file count"));
        }
        if pieces_v1.len() as u64 != v1len.div_ceil(piece_length) {
            return Err(Error::Integrity("v1 piece count"));
        }
        validate_unique_paths(&v1files)?;
    }
    let mut v2files = Vec::new();
    let mut layers: BTreeMap<[u8; 32], Vec<[u8; 32]>> = BTreeMap::new();
    let mut v2logical = 0u64;
    if has_v2 {
        let tree = field(info, b"file tree", "file tree")?;
        walk_tree(tree, &mut Vec::new(), &mut v2files, limits)?;
        if v2files.is_empty() {
            return Err(Error::Invalid("empty v2 file tree"));
        }
        validate_unique_paths(&v2files)?;
        let layerdict = field(&root, b"piece layers", "piece layers")?
            .dict()
            .ok_or(Error::Invalid("piece layers dictionary"))?;
        for (key, value) in layerdict {
            let root_hash: [u8; 32] = (*key)
                .try_into()
                .map_err(|_| Error::Invalid("piece layer key"))?;
            let hashes = value.bytes().ok_or(Error::Invalid("piece layer bytes"))?;
            if hashes.is_empty() || hashes.len() % 32 != 0 {
                return Err(Error::Invalid("piece layer hash size"));
            }
            layers.insert(
                root_hash,
                hashes
                    .chunks_exact(32)
                    .map(|x| x.try_into().unwrap())
                    .collect(),
            );
        }
        let mut used = BTreeSet::new();
        for file in &mut v2files {
            file.offset = v2logical;
            if file.length > 0 {
                v2logical = v2logical
                    .checked_add(
                        file.length
                            .div_ceil(piece_length)
                            .checked_mul(piece_length)
                            .ok_or(Error::Limit("v2 alignment"))?,
                    )
                    .ok_or(Error::Limit("v2 logical length"))?;
            }
            if file.length > piece_length {
                let root_hash = file.pieces_root.ok_or(Error::Missing("pieces root"))?;
                let hashes = layers
                    .get(&root_hash)
                    .ok_or(Error::Missing("file piece layer"))?;
                if hashes.len() as u64 != file.length.div_ceil(piece_length) {
                    return Err(Error::Integrity("piece layer count"));
                }
                // Identical files may share a root: hash each layer once, rather than
                // allowing duplicate file entries to multiply verification CPU cost.
                if used.insert(root_hash) {
                    merkle::verify_piece_layer(file.length, piece_length, hashes, root_hash)?;
                }
            }
        }
        if layers.keys().any(|k| !used.contains(k)) {
            return Err(Error::Invalid("unreferenced piece layer"));
        }
        if let Some(last) = v2files.iter().rev().find(|f| f.length > 0) {
            v2logical = last
                .offset
                .checked_add(last.length)
                .ok_or(Error::Limit("v2 logical length"))?;
        }
        if has_v1 {
            validate_hybrid(&v1files, &v2files, piece_length)?;
        }
    }
    let format = match (has_v1, has_v2) {
        (true, true) => TorrentFormat::Hybrid,
        (true, false) => TorrentFormat::V1,
        (false, true) => TorrentFormat::V2,
        _ => unreachable!(),
    };
    let mut files = if has_v1 { v1files } else { v2files.clone() };
    if has_v1 && has_v2 {
        // validate_hybrid already established identical order. Avoid a quadratic
        // path search for torrents with many files.
        for (file, v2) in files.iter_mut().filter(|f| !f.padding).zip(&v2files) {
            file.pieces_root = v2.pieces_root;
        }
    }
    let total_length = files
        .iter()
        .filter(|f| !f.padding)
        .try_fold(0u64, |sum, f| {
            sum.checked_add(f.length)
                .ok_or(Error::Limit("total payload length"))
        })?;
    let (trackers, tracker_tiers) = trackers(&root)?;
    let web_seeds = match root.get(b"url-list") {
        None => Vec::new(),
        Some(v) if v.bytes().is_some() => vec![text(v, "webseed")?],
        Some(v) => v
            .list()
            .ok_or(Error::Invalid("url-list"))?
            .iter()
            .map(|v| text(v, "webseed"))
            .collect::<Result<Vec<_>, _>>()?,
    };
    if web_seeds.len() > 256 {
        return Err(Error::Limit("webseed count"));
    }
    let ssl_certificate = info
        .get(b"ssl-cert")
        .map(|v| v.bytes().map(Vec::from).ok_or(Error::Invalid("ssl-cert")))
        .transpose()?;
    let range = info.range.clone();
    Ok(Metainfo {
        name,
        format,
        info_hash_v1: has_v1.then(|| sha1(&bytes[range.clone()])),
        info_hash_v2: has_v2.then(|| sha256(&bytes[range.clone()])),
        piece_length,
        files,
        total_length,
        logical_length: if has_v1 { v1len } else { v2logical },
        pieces_v1,
        piece_layers: layers,
        private,
        trackers,
        tracker_tiers,
        web_seeds,
        ssl_certificate,
        raw: bytes.to_vec(),
        info_range: range,
    })
}

fn field<'a, 'b>(
    v: &'a Value<'b>,
    key: &[u8],
    label: &'static str,
) -> Result<&'a Value<'b>, Error> {
    v.get(key).ok_or(Error::Missing(label))
}
fn unsigned(v: &Value<'_>, label: &'static str) -> Result<u64, Error> {
    v.integer()
        .and_then(|n| u64::try_from(n).ok())
        .ok_or(Error::Invalid(label))
}
fn text(v: &Value<'_>, label: &'static str) -> Result<String, Error> {
    let b = v.bytes().ok_or(Error::Invalid(label))?;
    if b.len() > 4096 {
        return Err(Error::Limit("text field length"));
    }
    let text = std::str::from_utf8(b).map_err(|_| Error::Invalid(label))?;
    if text.chars().any(|c| c.is_control()) {
        return Err(Error::Invalid(label));
    }
    Ok(text.to_owned())
}
fn attrs<'a>(v: &Value<'a>) -> Result<&'a [u8], Error> {
    match v.get(b"attr") {
        None => Ok(b""),
        Some(v) => v.bytes().ok_or(Error::Invalid("attr")),
    }
}
fn walk_tree(
    tree: &Value<'_>,
    path: &mut Vec<String>,
    out: &mut Vec<TorrentFile>,
    limits: Limits,
) -> Result<(), Error> {
    let entries = tree.dict().ok_or(Error::Invalid("file tree node"))?;
    if let Some(props) = tree.get(b"") {
        if path.is_empty() || entries.len() != 1 {
            return Err(Error::Invalid("file tree leaf siblings or root file"));
        }
        let length = unsigned(field(props, b"length", "v2 file length")?, "v2 file length")?;
        let root_hash = props
            .get(b"pieces root")
            .map(|v| {
                v.bytes()
                    .ok_or(Error::Invalid("pieces root"))?
                    .try_into()
                    .map_err(|_| Error::Invalid("pieces root size"))
            })
            .transpose()?;
        if length > 0 && root_hash.is_none() {
            return Err(Error::Missing("pieces root"));
        }
        if length == 0 && root_hash.is_some() {
            return Err(Error::Invalid("empty file pieces root"));
        }
        let a = attrs(props)?;
        if a.contains(&b'l') || a.contains(&b'p') {
            return Err(Error::Invalid("v2 symlink or explicit padding"));
        }
        if out.len() >= limits.max_files {
            return Err(Error::Limit("file count"));
        }
        out.push(TorrentFile {
            path: path.clone(),
            length,
            padding: false,
            pieces_root: root_hash,
            offset: 0,
        });
    } else {
        if entries.is_empty() {
            return Err(Error::Invalid("empty file tree directory"));
        }
        for (key, node) in entries {
            let name = std::str::from_utf8(key)
                .map_err(|_| Error::Invalid("file tree UTF-8 requires explicit sanitization"))?
                .to_owned();
            validate_path_component(&name)?;
            path.push(name);
            walk_tree(node, path, out, limits)?;
            path.pop();
        }
    }
    Ok(())
}

fn validate_hybrid(v1: &[TorrentFile], v2: &[TorrentFile], piece_length: u64) -> Result<(), Error> {
    let data: Vec<_> = v1.iter().filter(|f| !f.padding).collect();
    if data.len() != v2.len() {
        return Err(Error::Integrity("hybrid file count"));
    }
    for (a, b) in data.iter().zip(v2) {
        if a.path != b.path || a.length != b.length || (a.length > 0 && a.offset != b.offset) {
            return Err(Error::Integrity("hybrid path/order/alignment"));
        }
    }
    // Padding must fill an exact alignment gap. A final padding entry is harmless.
    for (i, file) in v1.iter().enumerate() {
        if file.padding {
            if file.length == 0
                || i == 0
                || v1[i - 1].padding
                || v1.get(i + 1).is_some_and(|f| f.padding)
            {
                return Err(Error::Integrity("hybrid padding placement"));
            }
            let needed = (piece_length - (file.offset % piece_length)) % piece_length;
            if needed == 0 || file.length != needed {
                return Err(Error::Integrity("hybrid padding length"));
            }
        }
    }
    Ok(())
}

fn trackers(root: &Value<'_>) -> Result<(Vec<String>, Vec<Vec<String>>), Error> {
    let mut tiers = Vec::new();
    if let Some(list) = root.get(b"announce-list") {
        for tier in list.list().ok_or(Error::Invalid("announce-list"))? {
            if tiers.len() >= 256 {
                return Err(Error::Limit("tracker tiers"));
            }
            let mut urls = Vec::new();
            for v in tier.list().ok_or(Error::Invalid("tracker tier"))? {
                if urls.len() >= 256 {
                    return Err(Error::Limit("trackers per tier"));
                }
                urls.push(text(v, "tracker URL")?);
            }
            if !urls.is_empty() {
                tiers.push(urls);
            }
        }
    }
    if tiers.is_empty() {
        if let Some(v) = root.get(b"announce") {
            tiers.push(vec![text(v, "announce")?]);
        }
    }
    let mut flat = Vec::new();
    let mut seen = BTreeSet::new();
    for t in &tiers {
        for u in t {
            if seen.insert(u.clone()) {
                flat.push(u.clone());
            }
        }
    }
    Ok((flat, tiers))
}

pub fn validate_path(path: &[String]) -> Result<(), Error> {
    if path.is_empty() || path.len() > 64 {
        return Err(Error::UnsafePath("path component count".to_owned()));
    }
    for p in path {
        validate_path_component(p)?;
    }
    Ok(())
}
pub fn validate_path_component(name: &str) -> Result<(), Error> {
    if name.is_empty()
        || name.len() > 255
        || name == "."
        || name == ".."
        || name.ends_with(['.', ' '])
        || name
            .chars()
            .any(|c| c.is_control() || r#"<>:"/\|?*"#.contains(c))
    {
        return Err(Error::UnsafePath(name.to_owned()));
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    let reserved = matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].iter().any(|p| {
        stem.strip_prefix(p)
            .is_some_and(|n| n.len() == 1 && matches!(n.as_bytes()[0], b'1'..=b'9'))
    });
    if reserved {
        return Err(Error::UnsafePath(name.to_owned()));
    }
    Ok(())
}
fn validate_unique_paths(files: &[TorrentFile]) -> Result<(), Error> {
    let mut paths = BTreeSet::new();
    for file in files.iter().filter(|f| !f.padding) {
        let p = file
            .path
            .iter()
            .map(|s| s.to_lowercase())
            .collect::<Vec<_>>();
        if !paths.insert(p) {
            return Err(Error::UnsafePath("case-colliding paths".to_owned()));
        }
    }
    // Reject file/directory conflicts regardless of the ordering in metadata.
    for p in &paths {
        for n in 1..p.len() {
            if paths.contains(&p[..n]) {
                return Err(Error::UnsafePath("file/directory path conflict".to_owned()));
            }
        }
    }
    Ok(())
}

/// Creates a canonical single-file V1, V2 or hybrid torrent from bounded bytes.
/// The caller controls input buffering; large-file streaming creation is separate.
pub fn create_single_file(
    name: &str,
    data: &[u8],
    piece_length: u64,
    format: TorrentFormat,
    tracker: Option<&str>,
    private: bool,
) -> Result<Vec<u8>, Error> {
    validate_path_component(name)?;
    if piece_length == 0 || piece_length > Limits::default().max_piece_length {
        return Err(Error::Invalid("piece length"));
    }
    let piece = usize::try_from(piece_length).map_err(|_| Error::Limit("piece length"))?;
    let mut info = BTreeMap::new();
    info.insert(
        b"name".to_vec(),
        OwnedValue::Bytes(name.as_bytes().to_vec()),
    );
    info.insert(
        b"piece length".to_vec(),
        OwnedValue::Integer(piece_length as i128),
    );
    if private {
        info.insert(b"private".to_vec(), OwnedValue::Integer(1));
    }
    let mut root = BTreeMap::new();
    if let Some(t) = tracker {
        root.insert(
            b"announce".to_vec(),
            OwnedValue::Bytes(t.as_bytes().to_vec()),
        );
    }
    if format != TorrentFormat::V2 {
        info.insert(b"length".to_vec(), OwnedValue::Integer(data.len() as i128));
        info.insert(
            b"pieces".to_vec(),
            OwnedValue::Bytes(data.chunks(piece).flat_map(sha1).collect()),
        );
    }
    if format != TorrentFormat::V1 {
        merkle::valid_piece_length(piece_length)?;
        info.insert(b"meta version".to_vec(), OwnedValue::Integer(2));
        let mut props = BTreeMap::new();
        props.insert(b"length".to_vec(), OwnedValue::Integer(data.len() as i128));
        let mut layers = BTreeMap::new();
        if let Some(h) = merkle::file_root(data)? {
            props.insert(b"pieces root".to_vec(), OwnedValue::Bytes(h.to_vec()));
            let layer = merkle::piece_layer(data, piece_length)?;
            if !layer.is_empty() {
                layers.insert(
                    h.to_vec(),
                    OwnedValue::Bytes(layer.into_iter().flatten().collect()),
                );
            }
        }
        let leaf = OwnedValue::Dict(BTreeMap::from([(Vec::new(), OwnedValue::Dict(props))]));
        info.insert(
            b"file tree".to_vec(),
            OwnedValue::Dict(BTreeMap::from([(name.as_bytes().to_vec(), leaf)])),
        );
        root.insert(b"piece layers".to_vec(), OwnedValue::Dict(layers));
    }
    root.insert(b"info".to_vec(), OwnedValue::Dict(info));
    let encoded = OwnedValue::Dict(root).encode();
    parse_torrent(&encoded)?;
    Ok(encoded)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn three_formats_and_external_hash_identity() {
        for format in [TorrentFormat::V1, TorrentFormat::V2, TorrentFormat::Hybrid] {
            let data = vec![42; 50_001];
            let raw = create_single_file(
                "fixture.bin",
                &data,
                32_768,
                format,
                Some("https://tracker.invalid/announce"),
                true,
            )
            .unwrap();
            let m = parse_torrent(&raw).unwrap();
            assert_eq!(m.format, format);
            assert_eq!(m.total_length, 50_001);
            assert_eq!(m.files[0].path, vec!["fixture.bin"]);
            assert!(m.private);
            assert_eq!(
                m.info_hash_v1,
                if format != TorrentFormat::V2 {
                    Some(sha1(&raw[m.info_range.clone()]))
                } else {
                    None
                }
            );
            assert_eq!(
                m.info_hash_v2,
                if format != TorrentFormat::V1 {
                    Some(sha256(&raw[m.info_range.clone()]))
                } else {
                    None
                }
            );
        }
    }
    #[test]
    fn empty_file_all_formats() {
        for format in [TorrentFormat::V1, TorrentFormat::V2, TorrentFormat::Hybrid] {
            let raw = create_single_file("empty", b"", 16_384, format, None, false).unwrap();
            let m = parse_torrent(&raw).unwrap();
            assert_eq!(m.total_length, 0);
            assert!(m.pieces_v1.is_empty());
            assert!(m.piece_layers.is_empty());
        }
    }
    #[test]
    fn future_version_precedes_other_fields() {
        assert_eq!(
            parse_torrent(b"d4:infod12:meta versioni3eee").unwrap_err(),
            Error::UnsupportedVersion(3)
        );
    }
    #[test]
    fn unsafe_paths_rejected() {
        for name in [
            "..", "CON", "nul.txt", "a:b", "x/evil", "trail.", "LPT1", "aux ", "CONOUT$",
        ] {
            assert!(validate_path_component(name).is_err(), "{name}");
        }
        assert!(validate_path_component("résumé.bin").is_ok());
    }
    #[test]
    fn v1_fixture_from_a00() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../research/backend-qualification/fixtures/v1.torrent");
        let bytes = std::fs::read(path).expect("required A00 fixture");
        let m = parse_torrent(&bytes).unwrap();
        assert_eq!(m.total_length, 8 * 1024 * 1024);
        assert_eq!(
            crate::hash::hex(&m.info_hash_v1.unwrap()),
            "e9a423d90b254c944f312c6ebe28443a6974ddd2"
        );
    }
    #[test]
    fn corrupted_piece_layer_and_hash_count_rejected() {
        let raw = create_single_file(
            "f",
            &vec![7; 50_000],
            16_384,
            TorrentFormat::V2,
            None,
            false,
        )
        .unwrap();
        let v = bencode::parse(&raw, Limits::default()).unwrap();
        let layer = v.get(b"piece layers").unwrap().dict().unwrap()[0]
            .1
            .range
            .clone();
        let mut corrupt = raw.clone();
        corrupt[layer.end - 1] ^= 1;
        assert!(matches!(parse_torrent(&corrupt), Err(Error::Integrity(_))));
        assert!(
            parse_torrent(b"d4:infod6:lengthi1e4:name1:x12:piece lengthi16384e6:pieces0:ee")
                .is_err()
        );
    }
    #[test]
    fn independently_generated_multifile_v2_and_hybrid() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/protocol-v2/fixtures");
        for (label, expectedv1, expectedv2) in [
            (
                "v2",
                None,
                "5aa5ed244dcc6b155737017b77be50fb6c92805a8b24b9876a1dd8bcc5ae96f5",
            ),
            (
                "hybrid",
                Some("4ae8d7a285e55a7ddc3cc434e55063bf622cf4df"),
                "76ba8ea9f45d4bc0aeac54ddab19b0dc1c32e7d7a527b1208c7343387c55aee2",
            ),
        ] {
            let raw = std::fs::read(dir.join(format!("independent-{label}.torrent"))).unwrap();
            let m = parse_torrent(&raw).unwrap();
            assert_eq!(m.total_length, 68_538);
            assert_eq!(
                m.info_hash_v1.map(|h| crate::hash::hex(&h)),
                expectedv1.map(str::to_owned)
            );
            assert_eq!(crate::hash::hex(&m.info_hash_v2.unwrap()), expectedv2);
            for file in m.files.iter().filter(|f| !f.padding && f.length > 0) {
                let data = std::fs::read(dir.join(file.path.join("/"))).unwrap();
                assert_eq!(merkle::file_root(&data).unwrap(), file.pieces_root);
            }
        }
    }
    #[test]
    fn malformed_tree_and_hybrid_mismatch_rejected() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/protocol-v2/fixtures");
        let raw = std::fs::read(dir.join("independent-hybrid.torrent")).unwrap();
        let parsed = bencode::parse(&raw, Limits::default()).unwrap();
        let length = parsed
            .get(b"info")
            .unwrap()
            .get(b"files")
            .unwrap()
            .list()
            .unwrap()[0]
            .get(b"length")
            .unwrap()
            .range
            .clone();
        let mut bad = raw.clone();
        bad[length.start + 1] = b'4';
        assert!(matches!(parse_torrent(&bad), Err(Error::Integrity(_))));
        let root_file=b"d4:infod9:file treed0:d6:lengthi0eee12:meta versioni2e4:name1:x12:piece lengthi16384ee12:piece layersdee";
        assert!(parse_torrent(root_file).is_err());
    }
}
