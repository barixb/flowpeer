use burstpeer_contracts::*;
use std::{
    collections::{BTreeMap, HashMap},
    net::IpAddr,
    sync::Mutex,
};

struct CacheEntry {
    value: Presence<GeoLocation>,
    access: u64,
}
#[derive(Default)]
struct State {
    entries: HashMap<IpAddr, CacheEntry>,
    lru: BTreeMap<u64, IpAddr>,
    clock: u64,
    hits: u64,
    misses: u64,
}

/// A bounded LRU includes negative results. Replacing the provider creates a new
/// cache; a dataset revision must not silently change behind a live cache.
pub struct CachingGeoProvider<P> {
    provider: P,
    capacity: usize,
    state: Mutex<State>,
}

#[derive(Debug, Clone, Copy)]
pub struct CacheStats {
    pub entries: usize,
    pub hits: u64,
    pub misses: u64,
}

impl<P: GeoProvider> CachingGeoProvider<P> {
    pub fn new(provider: P, capacity: usize) -> Result<Self> {
        if capacity == 0 {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "Geo cache capacity must be positive",
            ));
        }
        Ok(Self {
            provider,
            capacity,
            state: Mutex::new(State::default()),
        })
    }
    pub fn stats(&self) -> Result<CacheStats> {
        let state = self
            .state
            .lock()
            .map_err(|_| AppError::new(ErrorCode::Internal, "Geo cache lock failed"))?;
        Ok(CacheStats {
            entries: state.entries.len(),
            hits: state.hits,
            misses: state.misses,
        })
    }
}

impl<P: GeoProvider> GeoProvider for CachingGeoProvider<P> {
    fn lookup(&self, address: IpAddr) -> Result<Presence<GeoLocation>> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| AppError::new(ErrorCode::Internal, "Geo cache lock failed"))?;
        if state.clock == u64::MAX {
            state.entries.clear();
            state.lru.clear();
            state.clock = 0;
        }
        state.clock += 1;
        let clock = state.clock;
        if let Some(entry) = state.entries.remove(&address) {
            state.lru.remove(&entry.access);
            let value = entry.value.clone();
            state.entries.insert(
                address,
                CacheEntry {
                    value: entry.value,
                    access: clock,
                },
            );
            state.lru.insert(clock, address);
            state.hits = state.hits.saturating_add(1);
            return Ok(value);
        }
        state.misses = state.misses.saturating_add(1);
        drop(state);
        // Provider lookup is outside the cache mutex and all transfer locks.
        let value = self.provider.lookup(address)?;
        let mut state = self
            .state
            .lock()
            .map_err(|_| AppError::new(ErrorCode::Internal, "Geo cache lock failed"))?;
        if let Some(previous) = state.entries.remove(&address) {
            state.lru.remove(&previous.access);
        }
        while state.entries.len() >= self.capacity {
            if let Some((_, oldest)) = state.lru.pop_first() {
                state.entries.remove(&oldest);
            } else {
                break;
            }
        }
        if state.clock == u64::MAX {
            state.entries.clear();
            state.lru.clear();
            state.clock = 0;
        }
        state.clock += 1;
        let clock = state.clock;
        state.entries.insert(
            address,
            CacheEntry {
                value: value.clone(),
                access: clock,
            },
        );
        state.lru.insert(clock, address);
        Ok(value)
    }
    fn dataset_revision(&self) -> &str {
        self.provider.dataset_revision()
    }
}
