//! Explicit watch folder polling: bounded, stable-file admission and hash dedup.
use burstpeer_protocol_v2::hash::sha256;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs::{self, File, Metadata},
    io::Read,
    path::PathBuf,
    time::SystemTime,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WatchError {
    Configuration,
    Io(std::io::ErrorKind),
    ClockWentBackwards,
    UnsafePath,
}
#[derive(Clone, Debug)]
pub struct WatchConfig {
    pub directory: PathBuf,
    pub maximum_entries: usize,
    pub maximum_torrent_bytes: usize,
    pub maximum_poll_bytes: usize,
    pub stable_nanoseconds: u64,
    pub maximum_history: usize,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Candidate {
    pub path: PathBuf,
    pub content: Vec<u8>,
    pub digest: [u8; 32],
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Poll {
    pub candidates: Vec<Candidate>,
    pub skipped: usize,
    pub capacity_reached: bool,
}
struct Observation {
    length: u64,
    modified: SystemTime,
    stable_since: u64,
}
pub struct WatchFolder {
    config: WatchConfig,
    root: PathBuf,
    observations: BTreeMap<PathBuf, Observation>,
    accepted: BTreeSet<[u8; 32]>,
    history: VecDeque<[u8; 32]>,
    now: u64,
}

impl WatchFolder {
    pub fn new(config: WatchConfig, now_nanoseconds: u64) -> Result<Self, WatchError> {
        if !config.directory.is_absolute()
            || config.maximum_entries == 0
            || config.maximum_entries > 100_000
            || config.maximum_torrent_bytes == 0
            || config.maximum_torrent_bytes > 32 * 1024 * 1024
            || config.maximum_poll_bytes < config.maximum_torrent_bytes
            || config.maximum_history == 0
            || config.maximum_history > 100_000
        {
            return Err(WatchError::Configuration);
        }
        let metadata = fs::symlink_metadata(&config.directory)
            .map_err(|error| WatchError::Io(error.kind()))?;
        if !metadata.is_dir() || reparse(&metadata) {
            return Err(WatchError::UnsafePath);
        }
        let root = config
            .directory
            .canonicalize()
            .map_err(|error| WatchError::Io(error.kind()))?;
        Ok(Self {
            config,
            root,
            observations: BTreeMap::new(),
            accepted: BTreeSet::new(),
            history: VecDeque::new(),
            now: now_nanoseconds,
        })
    }
    /// Remember only after the application accepts addition. Rejected proposals
    /// remain eligible; no file is removed or silently migrated from qBittorrent.
    pub fn acknowledge(&mut self, digest: [u8; 32]) {
        if self.accepted.insert(digest) {
            self.history.push_back(digest);
        }
        while self.history.len() > self.config.maximum_history {
            if let Some(old) = self.history.pop_front() {
                self.accepted.remove(&old);
            }
        }
    }
    pub fn poll(&mut self, now_nanoseconds: u64) -> Result<Poll, WatchError> {
        if now_nanoseconds < self.now {
            return Err(WatchError::ClockWentBackwards);
        }
        self.now = now_nanoseconds;
        let metadata = fs::symlink_metadata(&self.config.directory)
            .map_err(|error| WatchError::Io(error.kind()))?;
        if reparse(&metadata)
            || self
                .config
                .directory
                .canonicalize()
                .map_err(|error| WatchError::Io(error.kind()))?
                != self.root
        {
            return Err(WatchError::UnsafePath);
        }
        let directory = fs::read_dir(&self.root).map_err(|error| WatchError::Io(error.kind()))?;
        let mut result = Poll {
            candidates: Vec::new(),
            skipped: 0,
            capacity_reached: false,
        };
        let mut present = BTreeSet::new();
        let mut bytes = 0usize;
        for (index, entry) in directory.enumerate() {
            if index >= self.config.maximum_entries {
                result.capacity_reached = true;
                break;
            }
            let entry = entry.map_err(|error| WatchError::Io(error.kind()))?;
            let path = entry.path();
            if path
                .extension()
                .is_none_or(|value| !value.eq_ignore_ascii_case("torrent"))
            {
                continue;
            }
            let metadata =
                fs::symlink_metadata(&path).map_err(|error| WatchError::Io(error.kind()))?;
            if !metadata.is_file()
                || reparse(&metadata)
                || metadata.len() > self.config.maximum_torrent_bytes as u64
            {
                result.skipped += 1;
                continue;
            }
            let modified = metadata
                .modified()
                .map_err(|error| WatchError::Io(error.kind()))?;
            present.insert(path.clone());
            let observation = self
                .observations
                .entry(path.clone())
                .or_insert(Observation {
                    length: metadata.len(),
                    modified,
                    stable_since: now_nanoseconds,
                });
            if observation.length != metadata.len() || observation.modified != modified {
                *observation = Observation {
                    length: metadata.len(),
                    modified,
                    stable_since: now_nanoseconds,
                };
            }
            if now_nanoseconds - observation.stable_since < self.config.stable_nanoseconds {
                continue;
            }
            if metadata.len() as usize > self.config.maximum_poll_bytes.saturating_sub(bytes) {
                result.capacity_reached = true;
                continue;
            }
            if path
                .canonicalize()
                .map_err(|error| WatchError::Io(error.kind()))?
                .parent()
                != Some(self.root.as_path())
            {
                return Err(WatchError::UnsafePath);
            }
            let mut file = File::open(&path).map_err(|error| WatchError::Io(error.kind()))?;
            let mut content = Vec::with_capacity(metadata.len() as usize);
            (&mut file)
                .take(self.config.maximum_torrent_bytes as u64 + 1)
                .read_to_end(&mut content)
                .map_err(|error| WatchError::Io(error.kind()))?;
            let after = file
                .metadata()
                .map_err(|error| WatchError::Io(error.kind()))?;
            if content.len() > self.config.maximum_torrent_bytes
                || after.len() != metadata.len()
                || after.modified().ok() != Some(modified)
                || reparse(&after)
            {
                result.skipped += 1;
                continue;
            }
            let digest = sha256(&content);
            if self.accepted.contains(&digest)
                || result
                    .candidates
                    .iter()
                    .any(|candidate| candidate.digest == digest)
            {
                continue;
            }
            bytes += content.len();
            result.candidates.push(Candidate {
                path,
                content,
                digest,
            });
        }
        // A capped scan cannot prove that unvisited files disappeared.
        if !result.capacity_reached {
            self.observations.retain(|path, _| present.contains(path));
        }
        while self.observations.len() > self.config.maximum_entries {
            self.observations.pop_first();
        }
        Ok(result)
    }
}
fn reparse(metadata: &Metadata) -> bool {
    if metadata.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stable_files_are_deduplicated_only_after_acceptance() {
        let root = std::env::temp_dir().join(format!(
            "burstpeer-watch-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        fs::write(root.join("one.torrent"), b"fixture-original").unwrap();
        fs::write(root.join("same.torrent"), b"fixture-original").unwrap();
        let config = WatchConfig {
            directory: root.clone(),
            maximum_entries: 10,
            maximum_torrent_bytes: 100,
            maximum_poll_bytes: 1000,
            stable_nanoseconds: 10,
            maximum_history: 100,
        };
        let mut watcher = WatchFolder::new(config, 0).unwrap();
        assert!(watcher.poll(0).unwrap().candidates.is_empty());
        let candidates = watcher.poll(10).unwrap().candidates;
        assert_eq!(candidates.len(), 1);
        assert_eq!(watcher.poll(10).unwrap().candidates.len(), 1);
        watcher.acknowledge(candidates[0].digest);
        assert!(watcher.poll(10).unwrap().candidates.is_empty());
        assert_eq!(watcher.poll(0), Err(WatchError::ClockWentBackwards));
        fs::remove_file(root.join("one.torrent")).unwrap();
        fs::remove_file(root.join("same.torrent")).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
