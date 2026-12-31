//! Read-only access to the native NDI configuration file (`ndi-config.v1.json`).
//!
//! This module never opens a file for writing and never creates directories or
//! temporary files. It only reads bytes, parses them, and returns a redacted
//! display tree. The UI lives in `app.rs`; everything here is testable without
//! a window.

use std::fmt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::Value;

/// Environment variable that selects an explicit configuration file.
///
/// When set it takes priority over every platform candidate and never falls
/// back silently, so a typo in the path is reported instead of hidden.
pub const CONFIG_ENV: &str = "NCT_NDI_CONFIG";

/// File name used by the official NDI tools.
pub const CONFIG_FILE_NAME: &str = "ndi-config.v1.json";

/// Replacement text for secret-like values.
pub const REDACTED: &str = "(hidden)";

/// Key-name fragments that mark a value as secret-like.
pub const SECRET_KEY_MARKERS: [&str; 6] = [
    "passphrase",
    "password",
    "secret",
    "token",
    "credential",
    "secure",
];

/// Whether a JSON key (or registry value name) looks like it holds a secret.
///
/// Matching is a case-insensitive substring check, so `passphrase`, `Password`,
/// `api_token` and `credentials` are all covered.
pub fn is_secret_key(key: &str) -> bool {
    let lowered = key.to_ascii_lowercase();
    SECRET_KEY_MARKERS
        .iter()
        .any(|marker| lowered.contains(marker))
}

/// Why the configuration could not be displayed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadError {
    /// No candidate existed, or an explicit `NCT_NDI_CONFIG` path was missing.
    NotFound { searched: Vec<PathBuf> },
    /// The file existed but could not be read.
    Io { path: PathBuf, message: String },
    /// The file was read but is not valid JSON. It is never repaired.
    InvalidJson { path: PathBuf, message: String },
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound { searched } => {
                write!(f, "NDI configuration file not found")?;
                if !searched.is_empty() {
                    write!(f, " (searched: ")?;
                    for (index, path) in searched.iter().enumerate() {
                        if index > 0 {
                            write!(f, ", ")?;
                        }
                        write!(f, "{}", path.display())?;
                    }
                    write!(f, ")")?;
                }
                Ok(())
            }
            Self::Io { path, message } => {
                write!(f, "could not read {}: {message}", path.display())
            }
            Self::InvalidJson { path, message } => {
                write!(f, "invalid JSON in {}: {message}", path.display())
            }
        }
    }
}

impl std::error::Error for LoadError {}

/// A redacted, display-ready snapshot of one native NDI configuration file.
#[derive(Debug, Clone)]
pub struct ConfigSnapshot {
    /// The file the snapshot was read from.
    pub path: PathBuf,
    /// Parsed tree with secret-like values replaced by [`REDACTED`].
    pub root: Value,
    /// Size of the file in bytes at read time.
    pub size_bytes: usize,
    /// Last modification time reported by the filesystem, when available.
    pub modified: Option<SystemTime>,
}

impl ConfigSnapshot {
    /// Look up a dotted setting path such as `groups.send`.
    ///
    /// The native file wraps settings in a top-level `ndi` object; a flat
    /// layout is accepted as a fallback. Missing keys return `None`.
    pub fn lookup(&self, dotted: &str) -> Option<&Value> {
        lookup_in(&self.root, dotted)
    }
}

fn lookup_in<'a>(root: &'a Value, dotted: &str) -> Option<&'a Value> {
    if let Some(ndi) = root.get("ndi")
        && let Some(value) = lookup_path(ndi, dotted)
    {
        return Some(value);
    }
    lookup_path(root, dotted)
}

fn lookup_path<'a>(mut cursor: &'a Value, dotted: &str) -> Option<&'a Value> {
    for segment in dotted.split('.') {
        cursor = cursor.get(segment)?;
    }
    Some(cursor)
}

/// Candidate locations for the native NDI configuration file on this OS.
///
/// * Windows: `%ProgramData%\NDI\ndi-config.v1.json`
/// * macOS: `~/.ndi/…` (NDI 6 and later), then `/Library/Application Support/NDI/…`
///   and `~/Library/Application Support/NDI/…` for older installations
/// * other Unix: `~/.ndi/…`, then `/etc/ndi/…`
pub fn platform_candidate_paths() -> Vec<PathBuf> {
    #[allow(unused_mut)]
    let mut paths = Vec::new();
    #[cfg(windows)]
    {
        let program_data = std::env::var_os("ProgramData")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
        paths.push(program_data.join("NDI").join(CONFIG_FILE_NAME));
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = home_dir() {
            paths.push(home.join(".ndi").join(CONFIG_FILE_NAME));
        }
        paths.push(PathBuf::from("/Library/Application Support/NDI").join(CONFIG_FILE_NAME));
        if let Some(home) = home_dir() {
            paths.push(
                home.join("Library/Application Support/NDI")
                    .join(CONFIG_FILE_NAME),
            );
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(home) = home_dir() {
            paths.push(home.join(".ndi").join(CONFIG_FILE_NAME));
        }
        paths.push(PathBuf::from("/etc/ndi").join(CONFIG_FILE_NAME));
    }
    paths
}

#[cfg(any(target_os = "macos", all(unix, not(target_os = "macos"))))]
fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn env_override_path() -> Option<PathBuf> {
    std::env::var_os(CONFIG_ENV)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// Pick the path to read.
///
/// An explicit environment override always wins. Otherwise the first candidate
/// that already exists as a file is used. This only checks for existence; it
/// never creates anything.
pub fn resolve_config_path(env_override: Option<&Path>, candidates: &[PathBuf]) -> Option<PathBuf> {
    if let Some(path) = env_override {
        return Some(path.to_path_buf());
    }
    candidates
        .iter()
        .find(|candidate| candidate.is_file())
        .cloned()
}

/// Load the native NDI configuration using `NCT_NDI_CONFIG` and the platform candidates.
pub fn load_config() -> Result<ConfigSnapshot, LoadError> {
    load_config_with(env_override_path().as_deref(), &platform_candidate_paths())
}

/// Same as [`load_config`], with the override and candidate list supplied by the caller.
pub fn load_config_with(
    env_override: Option<&Path>,
    candidates: &[PathBuf],
) -> Result<ConfigSnapshot, LoadError> {
    match resolve_config_path(env_override, candidates) {
        Some(path) => read_snapshot_from(&path),
        None => Err(LoadError::NotFound {
            searched: candidates.to_vec(),
        }),
    }
}

/// Read and parse one configuration file.
///
/// The file is opened read-only with `std::fs::read` and is never modified,
/// moved, renamed, repaired, or replaced. The returned tree is redacted.
pub fn read_snapshot_from(path: &Path) -> Result<ConfigSnapshot, LoadError> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(LoadError::NotFound {
                searched: vec![path.to_path_buf()],
            });
        }
        Err(error) => {
            return Err(LoadError::Io {
                path: path.to_path_buf(),
                message: error.to_string(),
            });
        }
    };
    let text = std::str::from_utf8(&bytes).map_err(|error| LoadError::InvalidJson {
        path: path.to_path_buf(),
        message: format!("the file is not valid UTF-8: {error}"),
    })?;
    // Some Windows editors save a UTF-8 BOM. Ignoring it is a parse-time
    // convenience only; the bytes on disk are never touched.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let parsed: Value = serde_json::from_str(text).map_err(|error| LoadError::InvalidJson {
        path: path.to_path_buf(),
        message: error.to_string(),
    })?;
    let modified = std::fs::metadata(path)
        .ok()
        .and_then(|metadata| metadata.modified().ok());
    Ok(ConfigSnapshot {
        path: path.to_path_buf(),
        root: redact_value(&parsed),
        size_bytes: bytes.len(),
        modified,
    })
}

/// Replace the value of every secret-like key with [`REDACTED`], recursively.
///
/// Unknown keys and all non-secret values are kept exactly as parsed.
pub fn redact_value(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut redacted = serde_json::Map::with_capacity(map.len());
            for (key, child) in map {
                let child = if is_secret_key(key) {
                    Value::String(REDACTED.to_string())
                } else {
                    redact_value(child)
                };
                redacted.insert(key.clone(), child);
            }
            Value::Object(redacted)
        }
        Value::Array(items) => Value::Array(items.iter().map(redact_value).collect()),
        other => other.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::fs;

    const SAMPLE: &str = r#"{
        "ndi": {
            "groups": { "send": "studio-a", "recv": "studio-b" },
            "networks": { "ips": "10.0.0.5", "discovery": "" },
            "machinename": "NDI-HOST-01",
            "adapters": { "allowed": "Ethernet" },
            "sourcefilter": { "regex": "^CAM" },
            "tcp": { "send": 5961, "recv": 5961 },
            "multicast": { "send": 0, "recv": 0 },
            "future_option": { "enabled": true, "levels": [1, 2, 3] }
        }
    }"#;

    fn fixture(json: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(CONFIG_FILE_NAME);
        fs::write(&path, json).unwrap();
        (dir, path)
    }

    fn directory_entries(dir: &Path) -> Vec<OsString> {
        let mut entries: Vec<OsString> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        entries.sort();
        entries
    }

    #[test]
    fn reading_a_snapshot_leaves_content_and_mtime_untouched() {
        let (dir, path) = fixture(SAMPLE);
        let before_bytes = fs::read(&path).unwrap();
        let before_modified = fs::metadata(&path).unwrap().modified().unwrap();

        let snapshot = read_snapshot_from(&path).unwrap();

        let after_bytes = fs::read(&path).unwrap();
        let after_modified = fs::metadata(&path).unwrap().modified().unwrap();
        assert_eq!(
            before_bytes, after_bytes,
            "reading must not change the file"
        );
        assert_eq!(
            before_modified, after_modified,
            "reading must not touch mtime"
        );
        assert_eq!(snapshot.path, path);
        assert_eq!(snapshot.size_bytes, before_bytes.len());
        assert_eq!(snapshot.modified, Some(before_modified));
        // No temporary or sidecar file is created next to the fixture.
        assert_eq!(
            directory_entries(dir.path()),
            vec![OsString::from(CONFIG_FILE_NAME)]
        );
    }

    #[test]
    fn secret_like_values_are_redacted_recursively() {
        let json = r#"{
            "ndi": {
                "groups": { "send": "studio-a", "recv": "studio-b" },
                "passphrase": "SECRET-PASSPHRASE-VALUE",
                "nested": {
                    "Password": "SECRET-PASSWORD-VALUE",
                    "api_token": "SECRET-TOKEN-VALUE",
                    "client_secret": "SECRET-SECRET-VALUE",
                    "credentials": { "user": "SECRET-CREDENTIAL-VALUE" },
                    "SecureMode": "SECRET-SECURE-VALUE"
                },
                "list": [ { "token": "SECRET-LIST-TOKEN" }, { "label": "visible" } ],
                "safeword": "still-visible"
            }
        }"#;
        let (_dir, path) = fixture(json);
        let snapshot = read_snapshot_from(&path).unwrap();

        for secret in [
            "SECRET-PASSPHRASE-VALUE",
            "SECRET-PASSWORD-VALUE",
            "SECRET-TOKEN-VALUE",
            "SECRET-SECRET-VALUE",
            "SECRET-CREDENTIAL-VALUE",
            "SECRET-SECURE-VALUE",
            "SECRET-LIST-TOKEN",
        ] {
            let serialized = serde_json::to_string(&snapshot.root).unwrap();
            assert!(!serialized.contains(secret), "leaked secret: {secret}");
        }

        let hidden = Value::String(REDACTED.to_string());
        assert_eq!(snapshot.lookup("passphrase"), Some(&hidden));
        assert_eq!(snapshot.lookup("nested.Password"), Some(&hidden));
        assert_eq!(snapshot.lookup("nested.api_token"), Some(&hidden));
        assert_eq!(snapshot.lookup("nested.client_secret"), Some(&hidden));
        assert_eq!(snapshot.lookup("nested.credentials"), Some(&hidden));
        assert_eq!(snapshot.lookup("nested.SecureMode"), Some(&hidden));
        assert_eq!(
            snapshot.root.pointer("/ndi/list/0/token"),
            Some(&hidden),
            "secrets nested in arrays are hidden too"
        );
        // Non-secret values are untouched.
        assert_eq!(
            snapshot.lookup("groups.send"),
            Some(&Value::String("studio-a".into()))
        );
        assert_eq!(
            snapshot.lookup("safeword"),
            Some(&Value::String("still-visible".into()))
        );
        assert_eq!(
            snapshot.root.pointer("/ndi/list/1/label"),
            Some(&Value::String("visible".into()))
        );
        for marker in SECRET_KEY_MARKERS {
            assert!(is_secret_key(&marker.to_ascii_uppercase()));
        }
    }

    #[test]
    fn invalid_json_is_reported_and_never_repaired() {
        let (dir, path) = fixture("{ \"ndi\": { \"groups\": ");
        let before_bytes = fs::read(&path).unwrap();
        let before_modified = fs::metadata(&path).unwrap().modified().unwrap();

        let error = read_snapshot_from(&path).unwrap_err();

        assert!(
            matches!(error, LoadError::InvalidJson { .. }),
            "unexpected: {error:?}"
        );
        assert!(error.to_string().contains("invalid JSON"));
        assert_eq!(fs::read(&path).unwrap(), before_bytes);
        assert_eq!(
            fs::metadata(&path).unwrap().modified().unwrap(),
            before_modified
        );
        assert_eq!(
            directory_entries(dir.path()),
            vec![OsString::from(CONFIG_FILE_NAME)],
            "no repaired or temporary file may appear"
        );
    }

    #[test]
    fn unknown_keys_survive_in_the_display_tree() {
        let (_dir, path) = fixture(SAMPLE);
        let snapshot = read_snapshot_from(&path).unwrap();

        assert_eq!(
            snapshot.root.pointer("/ndi/future_option/enabled"),
            Some(&Value::Bool(true))
        );
        assert_eq!(
            snapshot.root.pointer("/ndi/future_option/levels/2"),
            Some(&Value::from(3))
        );
        assert_eq!(
            snapshot.lookup("future_option.enabled"),
            Some(&Value::Bool(true))
        );
        assert_eq!(
            snapshot.lookup("groups.send"),
            Some(&Value::String("studio-a".into()))
        );
        assert_eq!(snapshot.lookup("does.not.exist"), None);
    }

    #[test]
    fn flat_roots_are_also_looked_up() {
        let (_dir, path) = fixture(r#"{ "groups": { "send": "flat-group" } }"#);
        let snapshot = read_snapshot_from(&path).unwrap();
        assert_eq!(
            snapshot.lookup("groups.send"),
            Some(&Value::String("flat-group".into()))
        );
    }

    #[test]
    fn missing_configuration_is_reported_as_not_found() {
        let dir = tempfile::tempdir().unwrap();
        let candidates = vec![
            dir.path().join("a").join(CONFIG_FILE_NAME),
            dir.path().join("b").join(CONFIG_FILE_NAME),
        ];

        assert_eq!(resolve_config_path(None, &candidates), None);
        let error = load_config_with(None, &candidates).unwrap_err();
        match error {
            LoadError::NotFound { searched } => assert_eq!(searched, candidates),
            other => panic!("unexpected error: {other:?}"),
        }
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn environment_override_wins_over_existing_candidates() {
        let dir = tempfile::tempdir().unwrap();
        let candidate = dir.path().join("candidate.json");
        let explicit = dir.path().join("explicit.json");
        fs::write(
            &candidate,
            r#"{ "ndi": { "groups": { "send": "from-candidate" } } }"#,
        )
        .unwrap();
        fs::write(
            &explicit,
            r#"{ "ndi": { "groups": { "send": "from-explicit" } } }"#,
        )
        .unwrap();

        assert_eq!(
            resolve_config_path(Some(&explicit), std::slice::from_ref(&candidate)),
            Some(explicit.clone())
        );
        let snapshot = load_config_with(Some(&explicit), std::slice::from_ref(&candidate)).unwrap();
        assert_eq!(snapshot.path, explicit);
        assert_eq!(
            snapshot.lookup("groups.send"),
            Some(&Value::String("from-explicit".into()))
        );

        // An explicit path that does not exist is an error, not a silent fallback.
        let missing = dir.path().join("missing.json");
        let error = load_config_with(Some(&missing), &[candidate]).unwrap_err();
        match error {
            LoadError::NotFound { searched } => assert_eq!(searched, vec![missing]),
            other => panic!("unexpected error: {other:?}"),
        }
    }

    #[test]
    fn the_first_existing_candidate_is_used() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("first.json");
        let second = dir.path().join("second.json");
        fs::write(&second, r#"{ "ndi": { "machinename": "second" } }"#).unwrap();
        let snapshot = load_config_with(None, &[first.clone(), second.clone()]).unwrap();
        assert_eq!(snapshot.path, second);

        fs::write(&first, r#"{ "ndi": { "machinename": "first" } }"#).unwrap();
        let snapshot = load_config_with(None, &[first.clone(), second]).unwrap();
        assert_eq!(snapshot.path, first);
        assert_eq!(
            snapshot.lookup("machinename"),
            Some(&Value::String("first".into()))
        );
    }

    #[test]
    fn platform_candidates_include_the_native_locations() {
        let candidates = platform_candidate_paths();
        assert!(!candidates.is_empty());
        #[cfg(windows)]
        {
            assert!(candidates[0].ends_with(Path::new("NDI").join(CONFIG_FILE_NAME)));
            assert!(
                candidates[0]
                    .to_string_lossy()
                    .to_ascii_lowercase()
                    .contains("ndi-config.v1.json")
            );
        }
        #[cfg(target_os = "macos")]
        {
            assert!(
                candidates
                    .iter()
                    .any(|p| p.ends_with(".ndi/ndi-config.v1.json"))
            );
            assert!(
                candidates
                    .iter()
                    .any(|p| p == Path::new("/Library/Application Support/NDI/ndi-config.v1.json"))
            );
            assert!(
                candidates
                    .iter()
                    .any(|p| p.ends_with("Library/Application Support/NDI/ndi-config.v1.json"))
            );
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            assert!(
                candidates
                    .iter()
                    .any(|p| p == Path::new("/etc/ndi/ndi-config.v1.json"))
            );
            assert!(
                candidates
                    .iter()
                    .any(|p| p.ends_with(".ndi/ndi-config.v1.json"))
            );
        }
    }
}
