//! User-independent configuration and fixed index format parameters.

use std::path::PathBuf;

/// Current persisted snapshot format. Incompatible changes must bump this value.
pub const INDEX_FORMAT_VERSION: u32 = 7;

/// Default in-memory budget for loaded indexes.
///
/// Several repositories can be searched in one session. The cache evicts the
/// least recently used index once their estimated heap size crosses this
/// budget, so a large workspace cannot pin the process at an unbounded RSS.
pub const DEFAULT_CACHE_BUDGET_BYTES: usize = 256 * 1024 * 1024;

/// Search and persistence settings shared by every indexed repository.
#[derive(Clone, Debug)]
pub struct SembleConfig {
    pub cache_dir: PathBuf,
    pub desired_chunk_bytes: usize,
    pub max_file_bytes: u64,
    /// Estimated heap budget for loaded indexes held by one repository.
    pub cache_budget_bytes: usize,
}

impl SembleConfig {
    pub fn new(cache_dir: impl Into<PathBuf>) -> Self {
        Self {
            cache_dir: cache_dir.into(),
            desired_chunk_bytes: 750,
            max_file_bytes: 1_000_000,
            cache_budget_bytes: DEFAULT_CACHE_BUDGET_BYTES,
        }
    }
}

impl Default for SembleConfig {
    fn default() -> Self {
        // The cache belongs to the desktop data root so the storage quota and
        // the 2.0 layout own it; a 1.x home directory is never reused.
        let root = std::env::var_os("SEMBLE_CACHE_LOCATION")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| {
                dirs::data_dir().map(|dir| dir.join("dev.crbyok.desktop/storage-v1/cache/semble"))
            })
            .unwrap_or_else(|| PathBuf::from("cache/semble"));
        Self::new(root)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_cache_stays_out_of_the_1x_home_directory() {
        let cache = SembleConfig::default().cache_dir;
        assert!(
            !cache
                .components()
                .any(|part| part.as_os_str() == ".cursor-byok-v3"),
            "{}",
            cache.display()
        );
    }
}
