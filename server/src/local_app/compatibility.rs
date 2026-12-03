//! Detects the installed Cursor version and classifies its protocol compatibility.
use std::{env, fs, path::PathBuf, sync::OnceLock};

use serde::Deserialize;

#[derive(Clone, Copy, Debug, Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CursorCompatibility {
    InRange,
    Older,
    Newer,
    Unknown,
}

#[derive(Deserialize)]
struct PackageVersion {
    version: String,
}

#[derive(Deserialize)]
struct CompatibilityFile {
    min_version: String,
    max_version: String,
    sample_version: String,
}

struct CompatibilityConfig {
    min: [u32; 3],
    max: [u32; 3],
    #[cfg(test)]
    sample_version: String,
}

const COMPATIBILITY_JSON: &str = include_str!("../../../protocols/cursor/compatibility.json");

fn config() -> &'static CompatibilityConfig {
    static CONFIG: OnceLock<CompatibilityConfig> = OnceLock::new();
    CONFIG.get_or_init(|| {
        let parsed: CompatibilityFile = serde_json::from_str(COMPATIBILITY_JSON)
            .expect("protocols/cursor/compatibility.json must be valid JSON");
        let min = version_key(&parsed.min_version)
            .expect("protocols/cursor/compatibility.json min_version must be semver");
        let max = version_key(&parsed.max_version)
            .expect("protocols/cursor/compatibility.json max_version must be semver");
        assert!(
            min <= max,
            "protocols/cursor/compatibility.json min_version must not exceed max_version"
        );
        assert!(
            version_key(&parsed.sample_version)
                .is_some_and(|sample| sample >= min && sample <= max),
            "protocols/cursor/compatibility.json sample_version must fall within [min_version, max_version]"
        );
        CompatibilityConfig {
            min,
            max,
            #[cfg(test)]
            sample_version: parsed.sample_version,
        }
    })
}

#[cfg(test)]
pub(crate) fn sample_version() -> &'static str {
    &config().sample_version
}

pub fn detect() -> (Option<String>, CursorCompatibility) {
    let Some(version) = package_paths()
        .into_iter()
        .find_map(|path| read_version(&path))
    else {
        return (None, CursorCompatibility::Unknown);
    };
    let status = classify(&version);
    (Some(version), status)
}

fn classify(version: &str) -> CursorCompatibility {
    let bounds = config();
    match version_key(version) {
        Some(key) if key < bounds.min => CursorCompatibility::Older,
        Some(key) if key > bounds.max => CursorCompatibility::Newer,
        Some(_) => CursorCompatibility::InRange,
        None => CursorCompatibility::Unknown,
    }
}

fn read_version(path: &PathBuf) -> Option<String> {
    let package: PackageVersion = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    (!package.version.is_empty()).then_some(package.version)
}

fn version_key(version: &str) -> Option<[u32; 3]> {
    let mut parts = version.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.split(['-', '+']).next()?.parse().ok()?;
    Some([major, minor, patch])
}

fn package_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    let home = dirs::home_dir();
    match env::consts::OS {
        "macos" => {
            paths.push(PathBuf::from(
                "/Applications/Cursor.app/Contents/Resources/app/package.json",
            ));
            if let Some(home) = home {
                paths
                    .push(home.join("Applications/Cursor.app/Contents/Resources/app/package.json"));
            }
        }
        "windows" => {
            if let Some(local) = env::var_os("LOCALAPPDATA") {
                paths.push(PathBuf::from(local).join("Programs/Cursor/resources/app/package.json"));
            }
            if let Some(program_files) = env::var_os("PROGRAMFILES") {
                paths.push(PathBuf::from(program_files).join("Cursor/resources/app/package.json"));
            }
        }
        "linux" => {
            paths.extend([
                PathBuf::from("/usr/share/cursor/resources/app/package.json"),
                PathBuf::from("/usr/lib/cursor/resources/app/package.json"),
                PathBuf::from("/opt/Cursor/resources/app/package.json"),
            ]);
            if let Some(home) = home {
                paths.push(home.join(".local/share/cursor/resources/app/package.json"));
            }
        }
        _ => {}
    }
    paths
}

#[cfg(test)]
mod tests {
    use super::{classify, config, sample_version, version_key, CursorCompatibility};

    #[test]
    fn parses_stable_and_insider_versions() {
        let sample = sample_version();
        let expected = version_key(sample).expect("sample_version must parse");
        assert_eq!(
            version_key(&format!("{sample}-insider+build")),
            Some(expected)
        );
        assert_eq!(version_key("unknown"), None);
    }

    #[test]
    fn compatibility_bounds_are_ordered_and_classify_versions() {
        let bounds = config();
        assert!(bounds.min <= bounds.max);
        assert!(matches!(
            classify(sample_version()),
            CursorCompatibility::InRange
        ));
        assert!(matches!(
            classify(&format!(
                "{}.{}.{}",
                bounds.min[0], bounds.min[1], bounds.min[2]
            )),
            CursorCompatibility::InRange
        ));
        assert!(matches!(
            classify(&format!(
                "{}.{}.{}",
                bounds.max[0], bounds.max[1], bounds.max[2]
            )),
            CursorCompatibility::InRange
        ));
        assert!(matches!(
            classify(&format!("{}.0.0", bounds.min[0].saturating_sub(1))),
            CursorCompatibility::Older
        ));
        assert!(matches!(
            classify(&format!(
                "{}.{}.{}",
                bounds.max[0],
                bounds.max[1],
                bounds.max[2] + 1
            )),
            CursorCompatibility::Newer
        ));
        assert!(matches!(classify("unknown"), CursorCompatibility::Unknown));
    }
}
