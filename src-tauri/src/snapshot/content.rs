//! Loading entry bytes, with a byte-budgeted LRU cache for Git blobs.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use tokio::sync::Mutex;

use super::{Content, ReadLimits, UnavailableReason};
use crate::error::AppResult;
use crate::git::{ObjectContent, ObjectId, ObjectKind, ObjectReader};

/// Result of loading an entry's bytes.
#[derive(Debug, Clone)]
pub enum Loaded {
    Bytes(Arc<[u8]>),
    Unavailable(UnavailableReason),
}

/// Shared, immutable blob bytes keyed by object ID.
pub struct ContentStore {
    reader: Arc<ObjectReader>,
    limits: ReadLimits,
    cache: Mutex<ByteLru>,
}

impl ContentStore {
    pub fn new(reader: Arc<ObjectReader>, limits: ReadLimits, cache_budget: u64) -> Self {
        Self {
            reader,
            limits,
            cache: Mutex::new(ByteLru::new(cache_budget)),
        }
    }

    pub fn reader(&self) -> &Arc<ObjectReader> {
        &self.reader
    }

    /// Returns the bytes of `content`, reading blobs from the object database.
    pub async fn load(&self, content: &Content) -> AppResult<Loaded> {
        match content {
            Content::Captured { bytes, .. } => Ok(Loaded::Bytes(Arc::clone(bytes))),
            Content::Hashed { .. } => Ok(Loaded::Unavailable(UnavailableReason::TooLarge)),
            Content::Gitlink { .. } => Ok(Loaded::Unavailable(UnavailableReason::NotARegularFile)),
            Content::Unavailable { reason, .. } => Ok(Loaded::Unavailable(*reason)),
            Content::Blob { id, .. } => self.load_blob(id).await,
        }
    }

    pub async fn load_blob(&self, id: &ObjectId) -> AppResult<Loaded> {
        if let Some(bytes) = self.cache.lock().await.get(id) {
            return Ok(Loaded::Bytes(bytes));
        }
        match self.reader.read(id, self.limits.max_file_bytes).await? {
            ObjectContent::Found {
                kind: ObjectKind::Blob,
                bytes,
            } => {
                let bytes: Arc<[u8]> = bytes.into();
                self.cache
                    .lock()
                    .await
                    .insert(id.clone(), Arc::clone(&bytes));
                Ok(Loaded::Bytes(bytes))
            }
            ObjectContent::Found { .. } => {
                Ok(Loaded::Unavailable(UnavailableReason::NotARegularFile))
            }
            ObjectContent::TooLarge { .. } => Ok(Loaded::Unavailable(UnavailableReason::TooLarge)),
            ObjectContent::Missing => Ok(Loaded::Unavailable(UnavailableReason::MissingObject)),
        }
    }

    /// Drops every cached blob (active snapshots keep their own references).
    pub async fn clear(&self) {
        self.cache.lock().await.clear();
    }
}

/// Least-recently-used map bounded by total byte size.
struct ByteLru {
    budget: u64,
    used: u64,
    tick: u64,
    entries: HashMap<ObjectId, (Arc<[u8]>, u64)>,
    order: BTreeMap<u64, ObjectId>,
}

impl ByteLru {
    fn new(budget: u64) -> Self {
        Self {
            budget,
            used: 0,
            tick: 0,
            entries: HashMap::new(),
            order: BTreeMap::new(),
        }
    }

    fn get(&mut self, id: &ObjectId) -> Option<Arc<[u8]>> {
        let tick = self.next_tick();
        let (bytes, last) = self.entries.get_mut(id)?;
        self.order.remove(last);
        *last = tick;
        self.order.insert(tick, id.clone());
        Some(Arc::clone(bytes))
    }

    fn insert(&mut self, id: ObjectId, bytes: Arc<[u8]>) {
        let size = bytes.len() as u64;
        if size > self.budget {
            return;
        }
        if let Some((old, last)) = self.entries.remove(&id) {
            self.order.remove(&last);
            self.used -= old.len() as u64;
        }
        while self.used + size > self.budget {
            let Some((_, oldest)) = self.order.pop_first() else {
                break;
            };
            if let Some((evicted, _)) = self.entries.remove(&oldest) {
                self.used -= evicted.len() as u64;
            }
        }
        let tick = self.next_tick();
        self.order.insert(tick, id.clone());
        self.entries.insert(id, (bytes, tick));
        self.used += size;
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.used = 0;
    }

    fn next_tick(&mut self) -> u64 {
        self.tick += 1;
        self.tick
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u8) -> ObjectId {
        ObjectId::parse(&format!("{n:040x}")).unwrap()
    }

    #[test]
    fn evicts_least_recently_used_within_budget() {
        let mut lru = ByteLru::new(10);
        lru.insert(id(1), Arc::from(&b"aaaa"[..]));
        lru.insert(id(2), Arc::from(&b"bbbb"[..]));
        assert!(lru.get(&id(1)).is_some()); // 1 becomes most recent
        lru.insert(id(3), Arc::from(&b"cccc"[..])); // evicts 2
        assert!(lru.get(&id(2)).is_none());
        assert!(lru.get(&id(1)).is_some());
        assert!(lru.get(&id(3)).is_some());
        assert!(lru.used <= 10);
    }

    #[test]
    fn ignores_entries_larger_than_budget() {
        let mut lru = ByteLru::new(3);
        lru.insert(id(1), Arc::from(&b"toolarge"[..]));
        assert!(lru.get(&id(1)).is_none());
        assert_eq!(lru.used, 0);
    }
}
