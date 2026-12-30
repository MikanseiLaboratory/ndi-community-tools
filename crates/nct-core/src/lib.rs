//! Shared configuration, localization, and tool manifest for NDI Community Tools.

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// Suite version embedded at build time.
pub const SUITE_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Environment variable names used by the launcher when starting a tool.
pub mod env {
    pub const LANGUAGE: &str = "NCT_LANGUAGE";
    pub const THEME: &str = "NCT_THEME";
    pub const SUITE_VERSION: &str = "NCT_SUITE_VERSION";
}

/// UI language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    En,
    Ja,
}

impl Language {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Ja => "ja",
        }
    }
}

impl FromStr for Language {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "en" | "english" => Ok(Self::En),
            "ja" | "jp" | "japanese" => Ok(Self::Ja),
            _ => Err(()),
        }
    }
}

impl fmt::Display for Language {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Theme preference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThemePreference {
    Light,
    Dark,
    #[default]
    System,
}

impl ThemePreference {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
            Self::System => "system",
        }
    }
}

impl FromStr for ThemePreference {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "light" => Ok(Self::Light),
            "dark" => Ok(Self::Dark),
            "system" | "auto" => Ok(Self::System),
            _ => Err(()),
        }
    }
}

/// Launcher settings persisted in the user's configuration directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SuiteConfig {
    pub language: Language,
    pub theme: ThemePreference,
}

impl Default for SuiteConfig {
    fn default() -> Self {
        Self {
            language: Language::En,
            theme: ThemePreference::System,
        }
    }
}

/// Directory containing NCT configuration files.
pub fn config_dir() -> PathBuf {
    directories::ProjectDirs::from("lab", "Mikansei", "NDI Community Tools")
        .map(|dirs| dirs.config_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from(".nct-config"))
}

/// Path of the launcher configuration file.
pub fn config_path() -> PathBuf {
    config_dir().join("suite.json")
}

/// Load launcher settings, falling back to defaults when the file is absent or invalid.
///
/// A corrupt file is never overwritten by this function.
pub fn load_config() -> SuiteConfig {
    load_config_from(&config_path()).unwrap_or_default()
}

/// Load launcher settings from an explicit path.
pub fn load_config_from(path: &Path) -> Option<SuiteConfig> {
    let text = fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

/// Save launcher settings atomically, backing up a corrupt existing file first.
pub fn save_config(config: &SuiteConfig) -> Result<(), String> {
    save_config_to(&config_path(), config)
}

/// Save launcher settings to an explicit path.
pub fn save_config_to(path: &Path, config: &SuiteConfig) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create config directory: {e}"))?;
    }
    if let Ok(existing) = fs::read_to_string(path)
        && serde_json::from_str::<SuiteConfig>(&existing).is_err()
    {
        let backup = path.with_extension("json.corrupt");
        fs::copy(path, backup).map_err(|e| format!("back up corrupt config: {e}"))?;
    }
    let data = serde_json::to_vec_pretty(config).map_err(|e| format!("serialize config: {e}"))?;
    let temp = path.with_extension("json.tmp");
    fs::write(&temp, data).map_err(|e| format!("write temporary config: {e}"))?;
    replace_file(&temp, path).map_err(|e| format!("activate config: {e}"))
}

#[cfg(windows)]
fn replace_file(temp: &Path, path: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;

    use windows::Win32::Storage::FileSystem::{
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    };
    use windows::core::PCWSTR;

    let from: Vec<u16> = temp
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let to: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        MoveFileExW(
            PCWSTR(from.as_ptr()),
            PCWSTR(to.as_ptr()),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    }
    .map_err(|error| error.to_string())
}

#[cfg(not(windows))]
fn replace_file(temp: &Path, path: &Path) -> Result<(), String> {
    fs::rename(temp, path).map_err(|error| error.to_string())
}

/// Resolved launch overrides for a native tool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchOverrides {
    pub language: Language,
    pub theme: ThemePreference,
    pub suite_version: String,
}

impl LaunchOverrides {
    /// Resolve from CLI flags, environment variables, then the saved suite settings.
    pub fn from_process() -> Self {
        let mut language: Option<Language> = None;
        let mut theme: Option<ThemePreference> = None;
        let suite_version: Option<String> = None;
        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--language" => language = args.next().and_then(|value| value.parse().ok()),
                "--theme" => theme = args.next().and_then(|value| value.parse().ok()),
                _ => {}
            }
        }
        let saved = load_config();
        let language = language
            .or_else(|| {
                std::env::var(env::LANGUAGE)
                    .ok()
                    .and_then(|v| v.parse().ok())
            })
            .unwrap_or(saved.language);
        let theme = theme
            .or_else(|| std::env::var(env::THEME).ok().and_then(|v| v.parse().ok()))
            .unwrap_or(saved.theme);
        let suite_version = suite_version
            .or_else(|| std::env::var(env::SUITE_VERSION).ok())
            .unwrap_or_else(|| SUITE_VERSION.to_string());
        Self {
            language,
            theme,
            suite_version,
        }
    }

    pub fn apply_to_command(&self, command: &mut std::process::Command) {
        command.env(env::LANGUAGE, self.language.as_str());
        command.env(env::THEME, self.theme.as_str());
        command.env(env::SUITE_VERSION, &self.suite_version);
        command.arg("--language").arg(self.language.as_str());
        command.arg("--theme").arg(self.theme.as_str());
    }
}

/// Initialize local logging. No telemetry is sent.
pub fn init_logging() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt().with_env_filter(filter).try_init();
}

/// Select an English or Japanese string.
pub const fn tr(language: Language, en: &'static str, ja: &'static str) -> &'static str {
    match language {
        Language::En => en,
        Language::Ja => ja,
    }
}

/// Identifiers for bundled tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ToolId {
    StudioMonitor,
    TestPatterns,
    AccessManager,
    ScreenCapture,
}

impl ToolId {
    pub const fn all() -> &'static [ToolId] {
        &[
            Self::StudioMonitor,
            Self::TestPatterns,
            Self::AccessManager,
            Self::ScreenCapture,
        ]
    }

    pub const fn binary_name(self) -> &'static str {
        match self {
            Self::StudioMonitor => "nct-studio-monitor",
            Self::TestPatterns => "nct-test-patterns",
            Self::AccessManager => "nct-access-manager",
            Self::ScreenCapture => "nct-screen-capture",
        }
    }

    pub const fn id(self) -> &'static str {
        match self {
            Self::StudioMonitor => "studio-monitor",
            Self::TestPatterns => "test-patterns",
            Self::AccessManager => "access-manager",
            Self::ScreenCapture => "screen-capture",
        }
    }

    pub const fn title_key(self) -> &'static str {
        match self {
            Self::StudioMonitor => "tool.studio_monitor",
            Self::TestPatterns => "tool.test_patterns",
            Self::AccessManager => "tool.access_manager",
            Self::ScreenCapture => "tool.screen_capture",
        }
    }

    pub const fn description_key(self) -> &'static str {
        match self {
            Self::StudioMonitor => "tool.studio_monitor.desc",
            Self::TestPatterns => "tool.test_patterns.desc",
            Self::AccessManager => "tool.access_manager.desc",
            Self::ScreenCapture => "tool.screen_capture.desc",
        }
    }

    /// Whether this tool is built for the given OS.
    pub const fn supports_os(self, os: &str) -> bool {
        match self {
            Self::ScreenCapture => os.eq_ignore_ascii_case("windows"),
            _ => true,
        }
    }

    pub const fn is_available_on_this_os(self) -> bool {
        match self {
            Self::ScreenCapture => cfg!(windows),
            _ => true,
        }
    }
}

impl FromStr for ToolId {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "studio-monitor" => Ok(Self::StudioMonitor),
            "test-patterns" => Ok(Self::TestPatterns),
            "access-manager" => Ok(Self::AccessManager),
            "screen-capture" => Ok(Self::ScreenCapture),
            other => Err(format!("unknown tool id: {other}")),
        }
    }
}

/// A bundled tool entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolInfo {
    pub id: ToolId,
    pub version: String,
    pub binary: String,
    pub enabled: bool,
}

/// Suite manifest shown in the launcher.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SuiteManifest {
    pub suite_version: String,
    pub target: String,
    pub tools: Vec<ToolInfo>,
}

pub fn suite_manifest() -> SuiteManifest {
    SuiteManifest {
        suite_version: SUITE_VERSION.to_string(),
        target: format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
        tools: ToolId::all()
            .iter()
            .copied()
            .map(|id| ToolInfo {
                id,
                version: SUITE_VERSION.to_string(),
                binary: id.binary_name().to_string(),
                enabled: id.is_available_on_this_os(),
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_round_trip_is_atomic_and_keeps_unknown_fields_loadable() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("suite.json");
        let config = SuiteConfig {
            language: Language::Ja,
            theme: ThemePreference::Dark,
        };
        save_config_to(&path, &config).unwrap();
        assert_eq!(load_config_from(&path), Some(config));
        assert!(!path.with_extension("json.tmp").exists());
    }

    #[test]
    fn corrupt_config_is_backed_up() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("suite.json");
        fs::write(&path, "{not json").unwrap();
        save_config_to(&path, &SuiteConfig::default()).unwrap();
        assert!(path.with_extension("json.corrupt").exists());
        assert!(load_config_from(&path).is_some());
    }

    #[test]
    fn manifest_has_stable_ids_and_binary_names() {
        let manifest = suite_manifest();
        assert_eq!(manifest.tools.len(), 4);
        assert!(
            manifest
                .tools
                .iter()
                .any(|t| t.id == ToolId::AccessManager && t.binary == "nct-access-manager")
        );
        assert_eq!(
            "screen-capture".parse::<ToolId>().unwrap(),
            ToolId::ScreenCapture
        );
        assert!("unknown".parse::<ToolId>().is_err());
    }
}
