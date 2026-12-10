//! Manages per-plugin Deno worker lifecycles with automatic idle eviction.
use std::{collections::HashMap, path::Path, sync::Arc, time::Duration};

use tokio::sync::Mutex;

use super::{catalog::PluginEntry, definition::PluginDefinitionLoader, worker::PluginWorker};
use crate::storage::Store;

/// 空闲超时：无在途调用且超过该时长自动停止 Deno 子进程释放内存。
const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const REAPER_INTERVAL: Duration = Duration::from_secs(30);

#[derive(Clone)]
pub(crate) struct WorkerPool {
    workers: Arc<Mutex<HashMap<String, Arc<PluginWorker>>>>,
    #[cfg(test)]
    idle_timeout: Duration,
}

impl WorkerPool {
    pub(crate) fn new() -> Self {
        Self::with_idle_policy(DEFAULT_IDLE_TIMEOUT, REAPER_INTERVAL)
    }

    pub(crate) fn with_idle_policy(idle_timeout: Duration, check_interval: Duration) -> Self {
        let pool = Self {
            workers: Arc::new(Mutex::new(HashMap::new())),
            #[cfg(test)]
            idle_timeout,
        };
        let weak = Arc::downgrade(&pool.workers);
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                let mut ticker = tokio::time::interval(check_interval);
                ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                ticker.tick().await;
                loop {
                    ticker.tick().await;
                    let Some(workers) = weak.upgrade() else {
                        break;
                    };
                    evict_idle_workers(&workers, idle_timeout).await;
                }
            });
        }
        pool
    }

    pub(crate) async fn get_or_spawn(
        &self,
        entry: &PluginEntry,
        executable: &Path,
        loader: &PluginDefinitionLoader,
        store: &Store,
        extra_env: Vec<(&'static str, String)>,
    ) -> Arc<PluginWorker> {
        let mut workers = self.workers.lock().await;
        let worker = workers
            .entry(entry.manifest.id.clone())
            .or_insert_with(|| {
                Arc::new(PluginWorker::new(
                    entry,
                    executable.to_path_buf(),
                    loader.clone(),
                    store.clone(),
                    extra_env,
                ))
            })
            .clone();
        worker.touch_activity();
        worker
    }

    pub(crate) async fn stop_one(&self, plugin_id: &str) {
        if let Some(worker) = self.workers.lock().await.remove(plugin_id) {
            worker.stop().await;
        }
    }

    pub(crate) async fn stop_all(&self) {
        let workers: Vec<_> = self
            .workers
            .lock()
            .await
            .drain()
            .map(|(_, worker)| worker)
            .collect();
        for worker in workers {
            worker.stop().await;
        }
    }

    #[cfg(test)]
    pub(crate) async fn evict_now(&self) -> usize {
        evict_idle_workers(&self.workers, self.idle_timeout).await
    }

    #[cfg(test)]
    pub(crate) async fn len(&self) -> usize {
        self.workers.lock().await.len()
    }
}

async fn evict_idle_workers(
    workers: &Arc<Mutex<HashMap<String, Arc<PluginWorker>>>>,
    idle_timeout: Duration,
) -> usize {
    let snapshot: Vec<(String, Arc<PluginWorker>)> = workers
        .lock()
        .await
        .iter()
        .map(|(id, worker)| (id.clone(), Arc::clone(worker)))
        .collect();

    let mut expired = Vec::new();
    for (plugin_id, worker) in snapshot {
        if worker.is_idle().await && worker.idle_for() >= idle_timeout {
            expired.push((plugin_id, worker));
        }
    }

    let mut evicted = 0;
    for (plugin_id, candidate) in expired {
        // Re-check under the map lock so a freshly acquired call is never torn down.
        let removed = {
            let mut guard = workers.lock().await;
            let should_remove = guard.get(&plugin_id).is_some_and(|current| {
                Arc::ptr_eq(current, &candidate) && current.idle_for() >= idle_timeout
            });
            if should_remove {
                guard.remove(&plugin_id)
            } else {
                None
            }
        };
        if let Some(worker) = removed {
            if worker.is_idle().await {
                tracing::debug!(plugin = %plugin_id, "evicting idle plugin worker");
                worker.stop().await;
                evicted += 1;
            } else {
                workers.lock().await.entry(plugin_id).or_insert(worker);
            }
        }
    }
    evicted
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::{
        descriptor::PluginModuleDefinition,
        manifest::{PluginKind, PluginManifest, PluginPermissions, PluginSourceKind},
    };

    #[tokio::test]
    async fn evicts_idle_worker_after_timeout() {
        let temp = tempfile::tempdir().unwrap();
        let entry_file = temp.path().join("index.ts");
        std::fs::write(&entry_file, "").unwrap();
        let entry = PluginEntry {
            directory: temp.path().to_path_buf(),
            entry: entry_file,
            manifest: PluginManifest {
                id: "idle-test".into(),
                name: "Idle Test".into(),
                version: "1.0.0".into(),
                api_version: 1,
                author: None,
                icon: "icon.svg".into(),
                entry: "index.ts".into(),
                min_app_version: None,
                permissions: PluginPermissions::default(),
            },
            definition: PluginModuleDefinition {
                providers: Vec::new(),
                resources: Vec::new(),
            },
            icon: String::new(),
            kind: PluginKind::Native,
            source: PluginSourceKind::Custom,
            can_uninstall: true,
            load_error: None,
        };
        let loader = PluginDefinitionLoader::for_test(temp.path()).unwrap();
        let store = Store::connect("sqlite::memory:").await.unwrap();
        let pool = WorkerPool::with_idle_policy(Duration::from_millis(20), Duration::from_secs(60));
        let _worker = pool
            .get_or_spawn(&entry, Path::new("deno"), &loader, &store, Vec::new())
            .await;
        assert_eq!(pool.len().await, 1);
        assert_eq!(pool.evict_now().await, 0);
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert_eq!(pool.evict_now().await, 1);
        assert_eq!(pool.len().await, 0);
    }
}
