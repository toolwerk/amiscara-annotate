//! In-memory tile cache: least recently used tiles leave first, bounded by bytes.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use super::{TileKey, WorkerDocument};
use crate::types::Tile;

/// Current fill of the tile cache.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CacheUsage {
    /// Number of cached tiles.
    pub tiles: usize,
    /// Sum of the pixel bytes of all cached tiles.
    pub bytes: usize,
}

pub(crate) struct TileCache {
    limit: usize,
    used: usize,
    tick: u64,
    entries: HashMap<TileKey, (Arc<Tile>, u64)>,
    /// Last use (tick) to key, oldest first.
    order: BTreeMap<u64, TileKey>,
    /// Closed documents: their tiles are not stored again. Ids are never reused.
    closed: HashSet<WorkerDocument>,
}

impl TileCache {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            limit,
            used: 0,
            tick: 0,
            entries: HashMap::new(),
            order: BTreeMap::new(),
            closed: HashSet::new(),
        }
    }

    fn next_tick(&mut self) -> u64 {
        self.tick += 1;
        self.tick
    }

    /// The tile for `key`, marked as just used.
    pub(crate) fn get(&mut self, key: &TileKey) -> Option<Arc<Tile>> {
        let tick = self.next_tick();
        let (tile, last) = self.entries.get_mut(key)?;
        self.order.remove(last);
        *last = tick;
        self.order.insert(tick, *key);
        Some(Arc::clone(tile))
    }

    /// Stores a tile and evicts the least recently used ones until it fits. A tile larger
    /// than the limit is not stored.
    pub(crate) fn insert(&mut self, key: TileKey, tile: Arc<Tile>) {
        let bytes = tile.rgba.len();
        if self.limit == 0 || bytes > self.limit || self.closed.contains(&key.doc) {
            return;
        }
        self.remove(&key);
        while self.used + bytes > self.limit {
            let Some((_, oldest)) = self.order.pop_first() else {
                break;
            };
            if let Some((old, _)) = self.entries.remove(&oldest) {
                self.used -= old.rgba.len();
            }
        }
        let tick = self.next_tick();
        self.used += bytes;
        self.order.insert(tick, key);
        self.entries.insert(key, (tile, tick));
    }

    fn remove(&mut self, key: &TileKey) {
        if let Some((tile, tick)) = self.entries.remove(key) {
            self.order.remove(&tick);
            self.used -= tile.rgba.len();
        }
    }

    /// Removes all tiles of a document and stores none of it from now on.
    pub(crate) fn close_document(&mut self, doc: WorkerDocument) {
        self.closed.insert(doc);
        let keys: Vec<_> = self
            .entries
            .keys()
            .filter(|k| k.doc == doc)
            .copied()
            .collect();
        for key in keys {
            self.remove(&key);
        }
    }

    /// Removes the tiles of one page of a document, at every scale. Later tiles of the
    /// page are stored again.
    pub(crate) fn forget_page(&mut self, doc: WorkerDocument, page: u32) {
        let keys: Vec<_> = self
            .entries
            .keys()
            .filter(|k| k.doc == doc && k.page == page)
            .copied()
            .collect();
        for key in keys {
            self.remove(&key);
        }
    }

    pub(crate) fn usage(&self) -> CacheUsage {
        CacheUsage {
            tiles: self.entries.len(),
            bytes: self.used,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::TileCache;
    use crate::types::Tile;
    use crate::worker::{TileKey, WorkerDocument};

    fn key(doc: u64, col: u32) -> TileKey {
        TileKey {
            doc: WorkerDocument(doc),
            page: 0,
            scale_milli: 1000,
            col,
            row: 0,
        }
    }

    fn tile(bytes: usize) -> Arc<Tile> {
        Arc::new(Tile {
            width: 1,
            height: 1,
            rgba: vec![0; bytes],
        })
    }

    #[test]
    fn evicts_least_recently_used_by_bytes() {
        let mut cache = TileCache::new(100);
        cache.insert(key(1, 0), tile(40));
        cache.insert(key(1, 1), tile(40));
        assert!(cache.get(&key(1, 0)).is_some());
        cache.insert(key(1, 2), tile(40));
        assert!(cache.get(&key(1, 1)).is_none());
        assert!(cache.get(&key(1, 0)).is_some());
        assert!(cache.get(&key(1, 2)).is_some());
        assert_eq!(cache.usage().bytes, 80);
    }

    #[test]
    fn replace_and_oversized() {
        let mut cache = TileCache::new(100);
        cache.insert(key(1, 0), tile(40));
        cache.insert(key(1, 0), tile(60));
        assert_eq!(cache.usage().bytes, 60);
        cache.insert(key(1, 1), tile(101));
        assert_eq!(cache.usage().tiles, 1);
    }

    #[test]
    fn zero_limit_disables() {
        let mut cache = TileCache::new(0);
        cache.insert(key(1, 0), tile(0));
        assert_eq!(cache.usage().tiles, 0);
    }

    #[test]
    fn close_document_keeps_others() {
        let mut cache = TileCache::new(1000);
        cache.insert(key(1, 0), tile(10));
        cache.insert(key(2, 0), tile(10));
        cache.close_document(WorkerDocument(1));
        assert!(cache.get(&key(1, 0)).is_none());
        cache.insert(key(1, 1), tile(10));
        assert!(cache.get(&key(1, 1)).is_none(), "closed document");
        assert!(cache.get(&key(2, 0)).is_some());
        assert_eq!(cache.usage().bytes, 10);
    }

    #[test]
    fn forget_page_keeps_other_pages_and_documents() {
        let mut cache = TileCache::new(1000);
        let on_page = |doc: u64, page: u32, col: u32| TileKey {
            page,
            ..key(doc, col)
        };
        cache.insert(on_page(1, 0, 0), tile(10));
        cache.insert(on_page(1, 0, 1), tile(10));
        cache.insert(on_page(1, 1, 0), tile(10));
        cache.insert(on_page(2, 0, 0), tile(10));
        cache.forget_page(WorkerDocument(1), 0);
        assert!(cache.get(&on_page(1, 0, 0)).is_none());
        assert!(cache.get(&on_page(1, 0, 1)).is_none());
        assert!(cache.get(&on_page(1, 1, 0)).is_some());
        assert!(cache.get(&on_page(2, 0, 0)).is_some());
        assert_eq!(cache.usage().bytes, 20);
        // The page is not closed: a new tile is stored again.
        cache.insert(on_page(1, 0, 0), tile(10));
        assert!(cache.get(&on_page(1, 0, 0)).is_some());
    }
}
