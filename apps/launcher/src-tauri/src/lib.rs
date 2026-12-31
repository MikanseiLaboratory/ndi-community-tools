//! Tauri launcher backend. Only tools listed in the suite manifest can be started.

use std::path::{Path, PathBuf};
use std::process::Command;

use nct_core::{
    Language, LaunchOverrides, SUITE_VERSION, SuiteManifest, ThemePreference, ToolId, load_config,
    save_config, suite_manifest, tr,
};
use serde::{Deserialize, Serialize};
use tauri::Manager;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ToolCard {
    id: String,
    title: String,
    description: String,
    binary: String,
    enabled: bool,
    available: bool,
    version: String,
    platform_note: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Labels {
    title: String,
    docs: String,
    settings: String,
    save: String,
    language: String,
    theme: String,
    version: String,
    launching: String,
    unavailable: String,
    unsupported_os: String,
    close: String,
    theme_system: String,
    theme_light: String,
    theme_dark: String,
    tagline: String,
    cancel: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct LauncherState {
    language: String,
    theme: String,
    suite_version: String,
    labels: Labels,
    tools: Vec<ToolCard>,
    manifest: SuiteManifest,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SaveSettingsArgs {
    language: String,
    theme: String,
}

fn labels(language: Language) -> Labels {
    Labels {
        title: "NDI Community Tools".into(),
        docs: tr(language, "Docs & Guides", "ドキュメント").into(),
        settings: tr(language, "Settings", "設定").into(),
        save: tr(language, "Save", "保存").into(),
        language: tr(language, "Language", "言語").into(),
        theme: tr(language, "Theme", "テーマ").into(),
        version: tr(language, "Version", "バージョン").into(),
        launching: tr(language, "Launching…", "起動中…").into(),
        unavailable: tr(language, "Tool binary not found", "ツールの実行ファイルが見つかりません").into(),
        unsupported_os: tr(language, "Windows only in this release", "Windows のみ対応").into(),
        close: tr(language, "Close", "閉じる").into(),
        theme_system: tr(language, "System", "システム").into(),
        theme_light: tr(language, "Light", "ライト").into(),
        theme_dark: tr(language, "Dark", "ダーク").into(),
        cancel: tr(language, "Cancel", "キャンセル").into(),
        tagline: tr(
            language,
            "Independent community project. Not affiliated with or endorsed by Vizrt NDI AB. NDI is a trademark of Vizrt NDI AB.",
            "独立したコミュニティプロジェクトです。Vizrt NDI AB とは提携・承認関係にありません。NDI は Vizrt NDI AB の商標です。",
        )
        .into(),
    }
}

fn is_usable_tool_binary(path: &Path) -> bool {
    let Ok(metadata) = path.metadata() else {
        return false;
    };
    metadata.is_file() && metadata.len() > 64 * 1024
}

#[cfg(target_os = "macos")]
fn macos_app_name(tool: ToolId) -> Option<&'static str> {
    match tool {
        ToolId::StudioMonitor => Some("NCT Studio Monitor"),
        ToolId::TestPatterns => Some("NCT Test Patterns"),
        ToolId::AccessManager => Some("NCT Access Manager"),
        ToolId::ScreenCapture => None,
    }
}

#[cfg(target_os = "macos")]
fn macos_bundle_executables(
    resource_dir: Option<&Path>,
    manifest_dir: &Path,
    tool: ToolId,
) -> Vec<PathBuf> {
    let Some(app_name) = macos_app_name(tool) else {
        return Vec::new();
    };
    let executable = format!("{app_name}.app/Contents/MacOS/{}", tool.binary_name());
    let mut candidates = Vec::new();
    if let Some(resource_dir) = resource_dir {
        candidates.push(resource_dir.join("tools").join(&executable));
    }
    candidates.push(manifest_dir.join("binaries").join(executable));
    candidates
}

fn resolve_tool_path(app: &tauri::AppHandle, tool: ToolId) -> Option<PathBuf> {
    let name = tool.binary_name();
    let exe = format!("{name}.exe");
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let resource_dir = app.path().resource_dir().ok();
    // Prefer the .app bundle so macOS can attach Local Network permission to
    // the tool's own identity. This also covers `tauri dev`, where a bare
    // target/debug binary is present and would otherwise be found first.
    #[cfg(target_os = "macos")]
    if let Some(path) = macos_bundle_executables(resource_dir.as_deref(), &manifest_dir, tool)
        .into_iter()
        .find(|path| is_usable_tool_binary(path))
    {
        return Some(path);
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(resource) = resource_dir.as_ref() {
        for root in [resource.clone(), resource.join("binaries")] {
            candidates.push(root.join(name));
            candidates.push(root.join(&exe));
        }
    }
    if let Ok(current) = std::env::current_exe()
        && let Some(dir) = current.parent()
    {
        for root in [dir.to_path_buf(), dir.join("binaries")] {
            candidates.push(root.join(name));
            candidates.push(root.join(&exe));
        }
    }
    if let Some(workspace_root) = manifest_dir.ancestors().nth(3) {
        for profile in ["debug", "release"] {
            let dir = workspace_root.join("target").join(profile);
            candidates.push(dir.join(name));
            candidates.push(dir.join(&exe));
        }
    }
    candidates
        .into_iter()
        .find(|path| is_usable_tool_binary(path))
}

fn build_state(app: &tauri::AppHandle) -> LauncherState {
    let config = load_config();
    let manifest = suite_manifest();
    let os = std::env::consts::OS;
    let tools = manifest
        .tools
        .iter()
        .map(|info| {
            let supported = info.id.supports_os(os);
            let enabled = info.enabled && supported;
            let available = enabled && resolve_tool_path(app, info.id).is_some();
            ToolCard {
                id: info.id.id().to_string(),
                title: match info.id {
                    ToolId::StudioMonitor => "Studio Monitor",
                    ToolId::TestPatterns => "Test Patterns",
                    ToolId::AccessManager => "Access Manager",
                    ToolId::ScreenCapture => "Screen Capture",
                }
                .into(),
                description: match info.id {
                    ToolId::StudioMonitor => tr(
                        config.language,
                        "Discover, watch and hear NDI sources. Clean feed, tally and remote control.",
                        "NDI ソースを検出して視聴。クリーンフィード、タリー、リモート操作に対応。",
                    ),
                    ToolId::TestPatterns => tr(
                        config.language,
                        "Publish color bars, moving patterns and a reference tone.",
                        "カラーバー、動くパターン、基準トーンを送出します。",
                    ),
                    ToolId::AccessManager => tr(
                        config.language,
                        "Read-only view of the official NDI configuration with safety warnings.",
                        "公式 NDI 設定の読み取り専用ビューアー。",
                    ),
                    ToolId::ScreenCapture => tr(
                        config.language,
                        "Send a Windows display, window or region. Optional remote input.",
                        "Windows の画面・ウィンドウ・領域を送出。リモート入力にも対応。",
                    ),
                }
                .into(),
                binary: info.binary.clone(),
                enabled,
                available,
                version: info.version.clone(),
                platform_note: (!supported).then(|| labels(config.language).unsupported_os),
            }
        })
        .collect();
    LauncherState {
        language: config.language.as_str().to_string(),
        theme: config.theme.as_str().to_string(),
        suite_version: SUITE_VERSION.to_string(),
        labels: labels(config.language),
        tools,
        manifest,
    }
}

#[tauri::command]
fn get_launcher_state(app: tauri::AppHandle) -> LauncherState {
    build_state(&app)
}

const DOCS_URL: &str = "https://github.com/MikanseiLaboratory/ndi-community-tools#readme";

#[tauri::command]
fn open_docs() -> Result<(), String> {
    open::that(DOCS_URL).map_err(|error| error.to_string())
}

#[tauri::command]
fn save_settings(app: tauri::AppHandle, args: SaveSettingsArgs) -> Result<LauncherState, String> {
    let language = args
        .language
        .parse::<Language>()
        .map_err(|_| "invalid language".to_string())?;
    let theme = args
        .theme
        .parse::<ThemePreference>()
        .map_err(|_| "invalid theme".to_string())?;
    let mut config = load_config();
    config.language = language;
    config.theme = theme;
    save_config(&config)?;
    Ok(build_state(&app))
}

#[cfg(target_os = "macos")]
fn open_macos_app(app: &Path, overrides: &LaunchOverrides) -> std::io::Result<()> {
    let mut command = Command::new("open");
    command
        .arg("-n")
        .arg("-a")
        .arg(app)
        .arg("--env")
        .arg(format!(
            "{}={}",
            nct_core::env::LANGUAGE,
            overrides.language.as_str()
        ))
        .arg("--env")
        .arg(format!(
            "{}={}",
            nct_core::env::THEME,
            overrides.theme.as_str()
        ))
        .arg("--env")
        .arg(format!(
            "{}={}",
            nct_core::env::SUITE_VERSION,
            overrides.suite_version
        ))
        .arg("--args")
        .arg("--language")
        .arg(overrides.language.as_str())
        .arg("--theme")
        .arg(overrides.theme.as_str());
    command.spawn().map(|_| ())
}

#[tauri::command]
fn launch_tool(app: tauri::AppHandle, tool_id: String) -> Result<(), String> {
    let id = tool_id
        .parse::<ToolId>()
        .map_err(|_| "unknown tool".to_string())?;
    if !id.supports_os(std::env::consts::OS) {
        return Err("this tool is not supported on this operating system".into());
    }
    let path = resolve_tool_path(&app, id).ok_or_else(|| "tool binary not found".to_string())?;
    let config = load_config();
    let overrides = LaunchOverrides {
        language: config.language,
        theme: config.theme,
        suite_version: SUITE_VERSION.to_string(),
    };
    #[cfg(target_os = "macos")]
    if let Some(app) = path
        .ancestors()
        .find(|candidate| candidate.extension().and_then(|value| value.to_str()) == Some("app"))
    {
        return open_macos_app(app, &overrides)
            .map_err(|error| format!("failed to launch {}: {error}", path.display()));
    }
    let mut command = Command::new(&path);
    overrides.apply_to_command(&mut command);
    command
        .current_dir(path.parent().unwrap_or_else(|| Path::new(".")))
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("failed to launch {}: {error}", path.display()))
}

/// Run the Tauri launcher.
pub fn run() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            get_launcher_state,
            open_docs,
            save_settings,
            launch_tool
        ])
        .run(tauri::generate_context!())
        .expect("failed to run NDI Community Tools launcher");
}

#[cfg(test)]
mod tests {
    #[test]
    fn macos_bundle_declares_local_network_usage() {
        let plist = include_str!("../Info.plist");
        assert!(plist.contains("NSLocalNetworkUsageDescription"));
        assert!(plist.contains("NSBonjourServices"));
        assert!(plist.contains("_ndi._tcp"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_bundle_candidates_prefer_packaged_tools() {
        use super::*;

        let resource = Path::new("/Applications/NDI Community Tools.app/Contents/Resources");
        let manifest = Path::new("/repo/apps/launcher/src-tauri");
        let candidates = macos_bundle_executables(Some(resource), manifest, ToolId::StudioMonitor);
        assert_eq!(
            candidates,
            vec![
                resource.join("tools/NCT Studio Monitor.app/Contents/MacOS/nct-studio-monitor"),
                manifest.join("binaries/NCT Studio Monitor.app/Contents/MacOS/nct-studio-monitor"),
            ]
        );
    }
}
