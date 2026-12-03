//! Incremental index builder that reuses unchanged chunks and embeddings.
//!
//! Three costs dominate repeated searches: rebuilding an index that nothing
//! changed, rescanning the tree on every query to find that out, and keeping
//! every loaded index in memory forever. Each is handled by one mechanism:
//! per-index build locks so unrelated repositories do not serialize, a source
//! watcher whose generation gates rescans, and a byte-budgeted loaded cache.

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use notify::{RecursiveMode, Watcher};
use parking_lot::Mutex;

use crate::{
    cache::{load_runtime, load_snapshot, save_runtime, save_snapshot, CacheLayout},
    chunk::chunk_source,
    config::{SembleConfig, INDEX_FORMAT_VERSION},
    embedding::Embedder,
    index::extract_definitions,
    language::detect_language,
    source::discover_files,
    ContentType, Error, Result,
};

use super::{lexical_document, IndexSnapshot, IndexedFile, LoadedIndex};

/// Fallback freshness window when the platform watcher is unavailable.
const SEARCH_REFRESH_INTERVAL: Duration = Duration::from_secs(1);

pub struct IndexRepository {
    config: SembleConfig,
    embedder: Arc<dyn Embedder>,
    /// One lock per snapshot path. A build of repository A must not block a
    /// build of repository B, and two searches on the same index must not both
    /// rebuild it.
    build_locks: Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>,
    loaded: Mutex<LoadedCache>,
    /// Source-root watchers. Events only bump a generation counter; discovery
    /// stays lazy until the next search.
    watched: Mutex<HashMap<PathBuf, WatchedSource>>,
}

struct CachedIndex {
    root: PathBuf,
    index: Arc<LoadedIndex>,
    bytes: usize,
    last_used: u64,
    checked_at: Instant,
    /// Generation observed when the index was loaded. `None` means the source
    /// is unwatched and the fresh window applies instead.
    generation: Option<u64>,
}

/// Loaded indexes in least-recently-used order with a total heap budget.
struct LoadedCache {
    entries: HashMap<PathBuf, CachedIndex>,
    bytes: usize,
    tick: u64,
    budget_bytes: usize,
}

impl LoadedCache {
    fn new(budget_bytes: usize) -> Self {
        Self {
            entries: HashMap::new(),
            bytes: 0,
            tick: 0,
            budget_bytes,
        }
    }

    fn get(&mut self, path: &Path) -> Option<&mut CachedIndex> {
        self.tick = self.tick.wrapping_add(1);
        let tick = self.tick;
        let entry = self.entries.get_mut(path)?;
        entry.last_used = tick;
        Some(entry)
    }

    fn insert(&mut self, path: PathBuf, mut cached: CachedIndex) {
        if let Some(previous) = self.entries.remove(&path) {
            self.bytes = self.bytes.saturating_sub(previous.bytes);
        }
        self.tick = self.tick.wrapping_add(1);
        cached.last_used = self.tick;
        self.bytes = self.bytes.saturating_add(cached.bytes);
        let keep = path.clone();
        self.entries.insert(path, cached);
        self.evict(&keep);
    }

    /// Drops least-recently-used indexes until the budget is met.
    ///
    /// The index the caller just loaded is never evicted: a single repository
    /// larger than the budget still works, it simply owns the cache.
    fn evict(&mut self, keep: &Path) {
        while self.bytes > self.budget_bytes && self.entries.len() > 1 {
            let victim = self
                .entries
                .iter()
                .filter(|(path, _)| path.as_path() != keep)
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(path, _)| path.clone());
            let Some(victim) = victim else {
                break;
            };
            if let Some(entry) = self.entries.remove(&victim) {
                self.bytes = self.bytes.saturating_sub(entry.bytes);
            }
        }
    }

    fn remove_root(&mut self, root: &Path) {
        let before = self.entries.len();
        self.entries.retain(|_, entry| entry.root != root);
        if self.entries.len() != before {
            self.bytes = self.entries.values().map(|entry| entry.bytes).sum();
        }
    }
}

struct WatchedSource {
    generation: Arc<AtomicU64>,
    /// `None` when the platform watcher could not be created. The repository
    /// then falls back to the periodic freshness window.
    watcher: Option<notify::RecommendedWatcher>,
}

impl WatchedSource {
    fn generation(&self) -> Option<u64> {
        self.watcher
            .as_ref()
            .map(|_| self.generation.load(Ordering::Acquire))
    }

    fn bump(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
    }
}

impl IndexRepository {
    pub fn new(config: SembleConfig, embedder: Arc<dyn Embedder>) -> Self {
        let budget = config.cache_budget_bytes;
        Self {
            config,
            embedder,
            build_locks: Mutex::new(HashMap::new()),
            loaded: Mutex::new(LoadedCache::new(budget)),
            watched: Mutex::new(HashMap::new()),
        }
    }

    /// Builds the index now, reusing unchanged files and embeddings.
    pub fn load_or_build(
        &self,
        root: &Path,
        identity: &str,
        content: &[ContentType],
    ) -> Result<Arc<LoadedIndex>> {
        self.build(root, identity, content, true)
    }

    /// Marks every loaded index of `root` stale and rescans on the next use.
    ///
    /// The watcher calls this path indirectly through the generation counter;
    /// callers that manage their own change detection can use it directly.
    pub fn invalidate(&self, root: &Path) {
        if let Some(watched) = self.watched.lock().get(root) {
            watched.bump();
        }
        self.loaded.lock().remove_root(root);
    }

    /// Returns a recently checked in-memory index, refreshing stale entries first.
    pub fn load_for_search(
        &self,
        root: &Path,
        identity: &str,
        content: &[ContentType],
    ) -> Result<Arc<LoadedIndex>> {
        let layout = self.layout(identity, content);
        let generation = self.watched_generation(root);
        if let Some(index) = self.cached(&layout.snapshot, generation) {
            return Ok(index);
        }
        self.build(root, identity, content, false)
    }

    fn build(
        &self,
        root: &Path,
        identity: &str,
        content: &[ContentType],
        force: bool,
    ) -> Result<Arc<LoadedIndex>> {
        let layout = self.layout(identity, content);
        // Read the generation before discovery. If a file changes while this
        // build runs, the next search sees a newer generation and rescans
        // instead of trusting an index that may have missed the change.
        let generation = self.watched_generation(root);
        if !force {
            if let Some(index) = self.cached(&layout.snapshot, generation) {
                return Ok(index);
            }
        }
        let build_lock = self.build_lock(&layout.snapshot);
        let _guard = build_lock.lock();
        if !force {
            if let Some(index) = self.cached(&layout.snapshot, generation) {
                return Ok(index);
            }
        }
        let files = discover_files(root, content, self.config.max_file_bytes)?;
        if files.is_empty() {
            return Err(Error::EmptyIndex(root.to_path_buf()));
        }
        let runtime = load_runtime(&layout.runtime)
            .ok()
            .flatten()
            .filter(|runtime| {
                runtime.metadata.source_identity == identity
                    && runtime.metadata.model_id == self.embedder.id()
                    && runtime.metadata.desired_chunk_bytes == self.config.desired_chunk_bytes
                    && runtime.metadata.content == content
                    && unchanged_loaded(&files, &runtime.metadata.files)
            });
        if let Some(runtime) = runtime {
            let loaded = Arc::new(runtime);
            self.store_loaded(root, layout.snapshot, loaded.clone(), generation);
            return Ok(loaded);
        }
        let previous = load_snapshot(&layout.snapshot)
            .ok()
            .flatten()
            .filter(|snapshot| {
                snapshot.source_identity == identity
                    && snapshot.model_id == self.embedder.id()
                    && snapshot.desired_chunk_bytes == self.config.desired_chunk_bytes
                    && snapshot.content == content
            });
        let snapshot_is_current = previous.as_ref().is_some_and(|snapshot| {
            let stamps = snapshot
                .files
                .iter()
                .map(|file| (file.path.as_str(), file.stamp))
                .collect::<HashMap<_, _>>();
            files.len() == snapshot.files.len()
                && files
                    .iter()
                    .all(|file| stamps.get(file.relative_path.as_str()) == Some(&file.stamp))
        });
        if snapshot_is_current {
            let snapshot = previous.expect("current snapshot exists");
            let loaded = Arc::new(LoadedIndex::from_snapshot(snapshot)?);
            save_runtime(&layout.runtime, &loaded)?;
            self.store_loaded(root, layout.snapshot, loaded.clone(), generation);
            return Ok(loaded);
        }
        let mut old = previous
            .map(|snapshot| {
                snapshot
                    .files
                    .into_iter()
                    .map(|file| (file.path.clone(), file))
                    .collect::<HashMap<_, _>>()
            })
            .unwrap_or_default();
        let mut indexed = Vec::new();
        for file in files {
            if let Some(cached) = old
                .remove(&file.relative_path)
                .filter(|cached| cached.stamp == file.stamp)
            {
                indexed.push(cached);
                continue;
            }
            let bytes = fs::read(&file.absolute_path)
                .map_err(|error| Error::io(&file.absolute_path, error))?;
            if bytes.iter().take(8192).any(|byte| *byte == 0) {
                continue;
            }
            let source = String::from_utf8_lossy(&bytes);
            let language = detect_language(&file.absolute_path);
            let chunks = chunk_source(
                &source,
                &file.relative_path,
                language,
                self.config.desired_chunk_bytes,
            );
            if chunks.is_empty() {
                continue;
            }
            let texts = chunks
                .iter()
                .map(|chunk| chunk.content.clone())
                .collect::<Vec<_>>();
            let vectors =
                quantize_vectors(self.embedder.encode(&texts)?, self.embedder.dimensions())?;
            let lexical_documents = chunks
                .iter()
                .map(|chunk| lexical_document(&chunk.content))
                .collect();
            indexed.push(IndexedFile {
                path: file.relative_path,
                stamp: file.stamp,
                content_type: file.content_type,
                definitions: extract_definitions(&chunks),
                lexical_documents,
                chunks,
                vectors,
            });
        }
        if indexed.is_empty() {
            return Err(Error::EmptyIndex(root.to_path_buf()));
        }
        let snapshot = IndexSnapshot {
            format_version: INDEX_FORMAT_VERSION,
            source_identity: identity.to_owned(),
            model_id: self.embedder.id().to_owned(),
            dimensions: self.embedder.dimensions(),
            desired_chunk_bytes: self.config.desired_chunk_bytes,
            content: content.to_vec(),
            files: indexed,
        };
        save_snapshot(&layout.snapshot, &snapshot)?;
        let loaded = Arc::new(LoadedIndex::from_snapshot(snapshot)?);
        save_runtime(&layout.runtime, &loaded)?;
        self.store_loaded(root, layout.snapshot, loaded.clone(), generation);
        Ok(loaded)
    }

    fn layout(&self, identity: &str, content: &[ContentType]) -> CacheLayout {
        CacheLayout::new(
            &self.config.cache_dir,
            identity,
            self.embedder.id(),
            content,
            self.config.desired_chunk_bytes,
        )
    }

    fn build_lock(&self, snapshot: &Path) -> Arc<Mutex<()>> {
        self.build_locks
            .lock()
            .entry(snapshot.to_path_buf())
            .or_insert_with(|| Arc::new(Mutex::new(())))
            .clone()
    }

    fn cached(&self, snapshot: &Path, generation: Option<u64>) -> Option<Arc<LoadedIndex>> {
        let mut loaded = self.loaded.lock();
        let entry = loaded.get(snapshot)?;
        match (generation, entry.generation) {
            (Some(current), Some(cached)) if current == cached => Some(entry.index.clone()),
            // Unwatched sources keep the old short freshness window.
            (None, _) if entry.checked_at.elapsed() < SEARCH_REFRESH_INTERVAL => {
                Some(entry.index.clone())
            }
            _ => None,
        }
    }

    fn store_loaded(
        &self,
        root: &Path,
        snapshot: PathBuf,
        index: Arc<LoadedIndex>,
        generation: Option<u64>,
    ) {
        let bytes = index.heap_bytes();
        self.loaded.lock().insert(
            snapshot,
            CachedIndex {
                root: root.to_path_buf(),
                index,
                bytes,
                last_used: 0,
                checked_at: Instant::now(),
                generation,
            },
        );
    }

    /// Current generation of `root`, installing a recursive watcher on first
    /// use. `None` means watching is unavailable and callers must fall back to
    /// the periodic window.
    fn watched_generation(&self, root: &Path) -> Option<u64> {
        let mut watched = self.watched.lock();
        if let Some(entry) = watched.get(root) {
            return entry.generation();
        }
        let generation = Arc::new(AtomicU64::new(0));
        let event_generation = generation.clone();
        let created = notify::recommended_watcher(
            move |result: std::result::Result<notify::Event, notify::Error>| {
                // A watcher error (including a queue overflow) means the event
                // stream is no longer trustworthy, so treat it as a change.
                let _ = result;
                event_generation.fetch_add(1, Ordering::AcqRel);
            },
        );
        let watcher = match created {
            Ok(mut watcher) => match watcher.watch(root, RecursiveMode::Recursive) {
                Ok(()) => Some(watcher),
                Err(_) => None,
            },
            Err(_) => None,
        };
        let entry = WatchedSource {
            generation,
            watcher,
        };
        let current = entry.generation();
        watched.insert(root.to_path_buf(), entry);
        current
    }

    pub(crate) fn encode(&self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        self.embedder.encode(texts)
    }

    #[cfg(test)]
    fn disable_watching(&self, root: &Path) {
        let mut watched = self.watched.lock();
        watched.insert(
            root.to_path_buf(),
            WatchedSource {
                generation: Arc::new(AtomicU64::new(0)),
                watcher: None,
            },
        );
    }

    #[cfg(test)]
    fn cache_bytes(&self) -> usize {
        self.loaded.lock().bytes
    }
}

fn quantize_vectors(vectors: Vec<Vec<f32>>, dimensions: usize) -> Result<Vec<i8>> {
    if vectors.iter().any(|vector| vector.len() != dimensions) {
        return Err(Error::CorruptIndex(
            "embedder returned an invalid vector shape".into(),
        ));
    }
    Ok(vectors
        .into_iter()
        .flatten()
        .map(|value| (value.clamp(-1.0, 1.0) * 127.0).round() as i8)
        .collect())
}

fn unchanged_loaded(files: &[crate::source::SourceFile], indexed: &[super::LoadedFile]) -> bool {
    if files.len() != indexed.len() {
        return false;
    }
    let stamps = indexed
        .iter()
        .map(|file| (file.path.as_str(), file.stamp))
        .collect::<HashMap<_, _>>();
    files
        .iter()
        .all(|file| stamps.get(file.relative_path.as_str()) == Some(&file.stamp))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    struct CountingEmbedder(AtomicUsize);

    impl Embedder for CountingEmbedder {
        fn id(&self) -> &str {
            "counting-v1"
        }
        fn dimensions(&self) -> usize {
            2
        }
        fn encode(&self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
            self.0.fetch_add(texts.len(), Ordering::SeqCst);
            Ok(texts
                .iter()
                .map(|text| vec![text.len() as f32, 1.0])
                .collect())
        }
    }

    #[test]
    fn unchanged_files_reuse_persisted_chunks_and_vectors() {
        let source = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        fs::write(
            source.path().join("lib.rs"),
            "pub fn one() { println!(\"one\"); }\n",
        )
        .unwrap();
        let embedder = Arc::new(CountingEmbedder(AtomicUsize::new(0)));
        let repository = IndexRepository::new(SembleConfig::new(cache.path()), embedder.clone());

        let first = repository
            .load_or_build(source.path(), "fixture", &[ContentType::Code])
            .unwrap();
        let encoded = embedder.0.load(Ordering::SeqCst);
        assert!(encoded > 0);
        let second = repository
            .load_or_build(source.path(), "fixture", &[ContentType::Code])
            .unwrap();
        assert_eq!(embedder.0.load(Ordering::SeqCst), encoded);
        assert_eq!(first.chunks.len(), second.chunks.len());

        fs::write(
            source.path().join("lib.rs"),
            "pub fn two() { println!(\"changed and longer\"); }\n",
        )
        .unwrap();
        let changed = repository
            .load_or_build(source.path(), "fixture", &[ContentType::Code])
            .unwrap();
        assert!(embedder.0.load(Ordering::SeqCst) > encoded);
        assert!(changed
            .chunks
            .iter()
            .any(|chunk| chunk.content.contains("two")));
    }

    #[test]
    fn a_new_repository_instance_loads_the_same_disk_snapshot() {
        let source = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        fs::write(source.path().join("lib.rs"), "pub fn persisted() {}\n").unwrap();
        let first_embedder = Arc::new(CountingEmbedder(AtomicUsize::new(0)));
        IndexRepository::new(SembleConfig::new(cache.path()), first_embedder)
            .load_or_build(source.path(), "fixture", &[ContentType::Code])
            .unwrap();
        let second_embedder = Arc::new(CountingEmbedder(AtomicUsize::new(0)));
        let loaded = IndexRepository::new(SembleConfig::new(cache.path()), second_embedder.clone())
            .load_or_build(source.path(), "fixture", &[ContentType::Code])
            .unwrap();
        assert_eq!(second_embedder.0.load(Ordering::SeqCst), 0);
        assert_eq!(loaded.chunks[0].file_path, "lib.rs");
    }

    #[test]
    fn a_new_repository_refreshes_changed_source_instead_of_using_stale_runtime_cache() {
        let source = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        fs::write(source.path().join("lib.rs"), "pub fn before() {}\n").unwrap();
        IndexRepository::new(
            SembleConfig::new(cache.path()),
            Arc::new(CountingEmbedder(AtomicUsize::new(0))),
        )
        .load_or_build(source.path(), "fixture", &[ContentType::Code])
        .unwrap();

        fs::write(
            source.path().join("lib.rs"),
            "pub fn after() { println!(\"changed and longer\"); }\n",
        )
        .unwrap();
        let embedder = Arc::new(CountingEmbedder(AtomicUsize::new(0)));
        let loaded = IndexRepository::new(SembleConfig::new(cache.path()), embedder.clone())
            .load_or_build(source.path(), "fixture", &[ContentType::Code])
            .unwrap();

        assert!(embedder.0.load(Ordering::SeqCst) > 0);
        assert!(loaded.chunks[0].content.contains("after"));
    }

    #[test]
    fn a_generation_change_makes_the_next_search_rescan() {
        let source = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        fs::write(source.path().join("lib.rs"), "pub fn before() {}\n").unwrap();
        let repository = IndexRepository::new(
            SembleConfig::new(cache.path()),
            Arc::new(CountingEmbedder(AtomicUsize::new(0))),
        );
        repository
            .load_or_build(source.path(), "fixture", &[ContentType::Code])
            .unwrap();
        fs::write(source.path().join("lib.rs"), "pub fn after() {}\n").unwrap();

        repository.invalidate(source.path());
        let refreshed = repository
            .load_for_search(source.path(), "fixture", &[ContentType::Code])
            .unwrap();
        assert!(refreshed.chunks[0].content.contains("after"));
    }

    #[test]
    fn an_unwatched_source_uses_the_freshness_window() {
        let source = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        fs::write(source.path().join("lib.rs"), "pub fn before() {}\n").unwrap();
        let repository = IndexRepository::new(
            SembleConfig::new(cache.path()),
            Arc::new(CountingEmbedder(AtomicUsize::new(0))),
        );
        repository
            .load_or_build(source.path(), "fixture", &[ContentType::Code])
            .unwrap();
        repository.disable_watching(source.path());
        fs::write(source.path().join("lib.rs"), "pub fn after() {}\n").unwrap();

        let cached = repository
            .load_for_search(source.path(), "fixture", &[ContentType::Code])
            .unwrap();
        assert!(cached.chunks[0].content.contains("before"));

        let mut loaded = repository.loaded.lock();
        for entry in loaded.entries.values_mut() {
            entry.checked_at = Instant::now() - SEARCH_REFRESH_INTERVAL;
        }
        drop(loaded);
        let refreshed = repository
            .load_for_search(source.path(), "fixture", &[ContentType::Code])
            .unwrap();
        assert!(refreshed.chunks[0].content.contains("after"));
    }

    #[test]
    fn unrelated_indexes_get_independent_build_locks() {
        let cache = tempfile::tempdir().unwrap();
        let repository = IndexRepository::new(
            SembleConfig::new(cache.path()),
            Arc::new(CountingEmbedder(AtomicUsize::new(0))),
        );
        let first = repository.build_lock(Path::new("one/index.bin"));
        let second = repository.build_lock(Path::new("two/index.bin"));
        assert!(!Arc::ptr_eq(&first, &second));
        assert!(Arc::ptr_eq(
            &first,
            &repository.build_lock(Path::new("one/index.bin"))
        ));
    }

    fn cached_index(content_len: usize) -> LoadedIndex {
        LoadedIndex::from_snapshot(IndexSnapshot {
            format_version: INDEX_FORMAT_VERSION,
            source_identity: "source".into(),
            model_id: "counting-v1".into(),
            dimensions: 2,
            desired_chunk_bytes: 128,
            content: vec![ContentType::Code],
            files: vec![IndexedFile {
                path: "src/lib.rs".into(),
                stamp: crate::source::FileStamp {
                    modified_ns: 1,
                    size: 4,
                },
                content_type: ContentType::Code,
                chunks: vec![crate::Chunk {
                    file_path: "src/lib.rs".into(),
                    start_line: 1,
                    end_line: 1,
                    language: None,
                    content: "x".repeat(content_len),
                }],
                definitions: Vec::new(),
                lexical_documents: vec![lexical_document("x")],
                vectors: vec![127, 0],
            }],
        })
        .unwrap()
    }

    fn cached_entry(root: &str, index: LoadedIndex) -> CachedIndex {
        CachedIndex {
            root: PathBuf::from(root),
            bytes: index.heap_bytes(),
            index: Arc::new(index),
            last_used: 0,
            checked_at: Instant::now(),
            generation: Some(0),
        }
    }

    #[test]
    fn the_loaded_cache_evicts_by_heap_budget_but_keeps_the_entry_in_use() {
        let mut cache = LoadedCache::new(1);
        cache.insert(
            PathBuf::from("first"),
            cached_entry("repo-one", cached_index(64)),
        );
        cache.insert(
            PathBuf::from("second"),
            cached_entry("repo-two", cached_index(64)),
        );

        assert_eq!(cache.entries.len(), 1);
        assert!(cache.entries.contains_key(Path::new("second")));
    }

    #[test]
    fn an_index_larger_than_the_budget_still_stays_cached() {
        let mut cache = LoadedCache::new(1);
        cache.insert(
            PathBuf::from("only"),
            cached_entry("repo", cached_index(64)),
        );
        assert_eq!(cache.entries.len(), 1);
        assert!(cache.bytes > 1);
    }

    #[test]
    fn the_cache_reports_the_estimated_index_size() {
        let source = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        fs::write(source.path().join("lib.rs"), "pub fn measured() {}\n").unwrap();
        let repository = IndexRepository::new(
            SembleConfig::new(cache.path()),
            Arc::new(CountingEmbedder(AtomicUsize::new(0))),
        );
        let index = repository
            .load_or_build(source.path(), "fixture", &[ContentType::Code])
            .unwrap();
        assert!(repository.cache_bytes() >= index.heap_bytes());
    }
}
