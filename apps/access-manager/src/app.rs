//! Read-only egui view for the native NDI configuration.
//!
//! There are deliberately no text inputs, toggles, sliders, combo boxes, or
//! save buttons here. Values are rendered as selectable monospace text. The
//! only button reloads the snapshot from disk without writing anything.

use std::time::SystemTime;

use eframe::egui::{self, Color32, RichText};
use nct_core::{Language, tr};
use serde_json::Value;

use crate::policy::{PolicySnapshot, PolicyValue, read_policy_snapshot};
use crate::settings::{ConfigSnapshot, LoadError, load_config};

const WARNING_BG: Color32 = Color32::from_rgb(140, 54, 16);
const WARNING_TEXT: Color32 = Color32::WHITE;
const ERROR_BG: Color32 = Color32::from_rgb(70, 22, 22);
const ERROR_COLOR: Color32 = Color32::from_rgb(220, 82, 82);
const CAUTION_BG: Color32 = Color32::from_rgb(176, 84, 10);

/// The mandatory warning banner text, English.
const WARNING_EN: &str = "This screen is a read-only viewer for native NDI settings. Changes made in the official Access Manager affect every application that uses native NDI. This app does not change anything. Native apps read their configuration at startup, so they must be restarted after a change.";
/// The mandatory warning banner text, Japanese.
const WARNING_JA: &str = "この画面は純正 NDI 設定の読み取り専用ビューアーです。公式 Access Manager での変更は純正 NDI を使う全アプリに影響します。変更はこのアプリからは行いません。純正アプリは起動時に設定を読むため再起動が必要です。";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Groups,
    ExternalSources,
    Advanced,
    AllSettings,
}

impl Tab {
    const ALL: [Self; 4] = [
        Self::Groups,
        Self::ExternalSources,
        Self::Advanced,
        Self::AllSettings,
    ];

    fn label(self, language: Language) -> &'static str {
        match self {
            Self::Groups => tr(language, "Groups", "グループ"),
            Self::ExternalSources => tr(language, "External Sources", "外部ソース"),
            Self::Advanced => tr(language, "Advanced", "詳細設定"),
            Self::AllSettings => tr(language, "All settings", "すべての設定"),
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum Caution {
    Nic,
    Multicast,
    Network,
    Transport,
    Filter,
}

impl Caution {
    fn label(self, language: Language) -> &'static str {
        match self {
            Self::Nic => tr(language, "Caution: NIC selection", "注意: NIC の選択"),
            Self::Multicast => tr(language, "Caution: multicast", "注意: マルチキャスト"),
            Self::Network => tr(language, "Caution: network reach", "注意: ネットワーク範囲"),
            Self::Transport => tr(
                language,
                "Caution: transport ports",
                "注意: トランスポート設定",
            ),
            Self::Filter => tr(language, "Caution: source filter", "注意: ソースフィルター"),
        }
    }
}

struct SettingSpec {
    key: &'static str,
    title_en: &'static str,
    title_ja: &'static str,
    help_en: &'static str,
    help_ja: &'static str,
    caution: Option<Caution>,
}

const GROUP_SPECS: &[SettingSpec] = &[
    SettingSpec {
        key: "groups.send",
        title_en: "Send group",
        title_ja: "送信グループ",
        help_en: "NDI group used by senders (outputs) on this machine. An empty value means the default group.",
        help_ja: "このマシンの NDI 送信側（出力）が使うグループです。空欄は既定のグループです。",
        caution: None,
    },
    SettingSpec {
        key: "groups.recv",
        title_en: "Receive group",
        title_ja: "受信グループ",
        help_en: "NDI group used when this machine discovers sources. An empty value means the default group.",
        help_ja: "このマシンがソースを検出するときに使うグループです。空欄は既定のグループです。",
        caution: None,
    },
];

const EXTERNAL_SPECS: &[SettingSpec] = &[
    SettingSpec {
        key: "networks.ips",
        title_en: "External IP addresses",
        title_ja: "外部 IP アドレス",
        help_en: "IP addresses or host names of NDI sources outside the local network. Shown exactly as stored.",
        help_ja: "ローカルネットワーク外にある NDI ソースの IP アドレスまたはホスト名です。保存された内容をそのまま表示しています。",
        caution: Some(Caution::Network),
    },
    SettingSpec {
        key: "networks.discovery",
        title_en: "Discovery servers",
        title_ja: "ディスカバリーサーバー",
        help_en: "Discovery server addresses used to find NDI sources outside the local network.",
        help_ja: "ローカルネットワーク外の NDI ソースを見つけるためのディスカバリーサーバーのアドレスです。",
        caution: Some(Caution::Network),
    },
];

const ADVANCED_SPECS: &[SettingSpec] = &[
    SettingSpec {
        key: "machinename",
        title_en: "Machine name",
        title_ja: "マシン名",
        help_en: "Name this machine advertises to other NDI devices. An empty value uses the computer name.",
        help_ja: "他の NDI 機器に通知するこのマシンの名前です。空欄の場合はコンピューター名が使われます。",
        caution: None,
    },
    SettingSpec {
        key: "adapters.allowed",
        title_en: "Allowed network adapters (NIC)",
        title_ja: "許可するネットワークアダプター (NIC)",
        help_en: "Restricts native NDI to the listed network adapters. A wrong value can hide sources or senders.",
        help_ja: "純正 NDI が使うネットワークアダプターを制限します。誤った値はソースや送信側が見えなくなる原因になります。",
        caution: Some(Caution::Nic),
    },
    SettingSpec {
        key: "sourcefilter.regex",
        title_en: "Source filter (regular expression)",
        title_ja: "ソースフィルター（正規表現）",
        help_en: "Regular expression that limits which NDI sources are visible. A wrong expression can hide sources.",
        help_ja: "表示する NDI ソースを絞り込む正規表現です。誤った式はソースが見えなくなる原因になります。",
        caution: Some(Caution::Filter),
    },
    SettingSpec {
        key: "tcp.send",
        title_en: "TCP send port",
        title_ja: "TCP 送信ポート",
        help_en: "TCP transport port used by NDI senders (0 = default).",
        help_ja: "NDI 送信側が使う TCP トランスポートのポート番号です（0 = 既定）。",
        caution: Some(Caution::Transport),
    },
    SettingSpec {
        key: "tcp.recv",
        title_en: "TCP receive port",
        title_ja: "TCP 受信ポート",
        help_en: "TCP transport port used by NDI receivers (0 = default).",
        help_ja: "NDI 受信側が使う TCP トランスポートのポート番号です（0 = 既定）。",
        caution: Some(Caution::Transport),
    },
    SettingSpec {
        key: "rudp.send",
        title_en: "RUDP send port",
        title_ja: "RUDP 送信ポート",
        help_en: "Reliable UDP transport port used by NDI senders (0 = default).",
        help_ja: "NDI 送信側が使う Reliable UDP トランスポートのポート番号です（0 = 既定）。",
        caution: Some(Caution::Transport),
    },
    SettingSpec {
        key: "rudp.recv",
        title_en: "RUDP receive port",
        title_ja: "RUDP 受信ポート",
        help_en: "Reliable UDP transport port used by NDI receivers (0 = default).",
        help_ja: "NDI 受信側が使う Reliable UDP トランスポートのポート番号です（0 = 既定）。",
        caution: Some(Caution::Transport),
    },
    SettingSpec {
        key: "unicast.send",
        title_en: "Unicast send port",
        title_ja: "ユニキャスト送信ポート",
        help_en: "Unicast UDP transport port used by NDI senders (0 = default).",
        help_ja: "NDI 送信側が使うユニキャスト UDP トランスポートのポート番号です（0 = 既定）。",
        caution: Some(Caution::Transport),
    },
    SettingSpec {
        key: "unicast.recv",
        title_en: "Unicast receive port",
        title_ja: "ユニキャスト受信ポート",
        help_en: "Unicast UDP transport port used by NDI receivers (0 = default).",
        help_ja: "NDI 受信側が使うユニキャスト UDP トランスポートのポート番号です（0 = 既定）。",
        caution: Some(Caution::Transport),
    },
    SettingSpec {
        key: "multicast.send",
        title_en: "Multicast send port",
        title_ja: "マルチキャスト送信ポート",
        help_en: "Multicast UDP transport port used by NDI senders (0 = default). Changing multicast settings affects network load.",
        help_ja: "NDI 送信側が使うマルチキャスト UDP トランスポートのポート番号です（0 = 既定）。マルチキャストの設定はネットワーク負荷に影響します。",
        caution: Some(Caution::Multicast),
    },
    SettingSpec {
        key: "multicast.recv",
        title_en: "Multicast receive port",
        title_ja: "マルチキャスト受信ポート",
        help_en: "Multicast UDP transport port used by NDI receivers (0 = default). Changing multicast settings affects network load.",
        help_ja: "NDI 受信側が使うマルチキャスト UDP トランスポートのポート番号です（0 = 既定）。マルチキャストの設定はネットワーク負荷に影響します。",
        caution: Some(Caution::Multicast),
    },
];

/// The application state: the read-only snapshot, the policy view, and the selected tab.
pub struct AccessManagerApp {
    language: Language,
    tab: Tab,
    config: Result<ConfigSnapshot, LoadError>,
    policy: PolicySnapshot,
}

impl AccessManagerApp {
    pub fn new(language: Language) -> Self {
        Self {
            language,
            tab: Tab::Groups,
            config: load_config(),
            policy: read_policy_snapshot(),
        }
    }

    fn reload(&mut self) {
        self.config = load_config();
        self.policy = read_policy_snapshot();
    }
}

impl eframe::App for AccessManagerApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.show_warning_banner(ui);
        self.show_header(ui);
        egui::CentralPanel::default().show(ui, |ui| self.show_body(ui));
    }
}

impl AccessManagerApp {
    /// Always-visible warning banner, pinned above the tabs and never scrolled.
    fn show_warning_banner(&self, ui: &mut egui::Ui) {
        let frame = egui::Frame::new()
            .fill(WARNING_BG)
            .inner_margin(egui::Margin::symmetric(16, 10));
        egui::Panel::top("nct_access_warning_banner")
            .frame(frame)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("⚠").size(20.0).strong().color(WARNING_TEXT));
                    ui.label(
                        RichText::new(tr(
                            self.language,
                            "READ-ONLY VIEWER — NOT THE OFFICIAL ACCESS MANAGER",
                            "読み取り専用ビューアー — 公式 Access Manager ではありません",
                        ))
                        .size(16.0)
                        .strong()
                        .color(WARNING_TEXT),
                    );
                });
                ui.add_space(2.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(tr(self.language, WARNING_EN, WARNING_JA))
                            .size(15.0)
                            .color(WARNING_TEXT),
                    )
                    .wrap(),
                );
            });
    }

    fn show_header(&mut self, ui: &mut egui::Ui) {
        let mut reload = false;
        egui::Panel::top("nct_access_header").show(ui, |ui| {
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("NDI Community Tools · Access Manager")
                        .strong()
                        .size(18.0),
                );
                ui.separator();
                match &self.config {
                    Ok(snapshot) => {
                        ui.label(tr(self.language, "Config file:", "設定ファイル:"));
                        ui.add(
                            egui::Label::new(
                                RichText::new(snapshot.path.display().to_string()).monospace(),
                            )
                            .selectable(true)
                            .wrap(),
                        );
                    }
                    Err(LoadError::NotFound { .. }) => {
                        ui.label(
                            RichText::new(tr(
                                self.language,
                                "Config file: not detected",
                                "設定ファイル: 未検出",
                            ))
                            .strong(),
                        );
                    }
                    Err(_) => {
                        ui.label(
                            RichText::new(tr(
                                self.language,
                                "Config file: error",
                                "設定ファイル: エラー",
                            ))
                            .strong()
                            .color(ERROR_COLOR),
                        );
                    }
                }
            });
            ui.horizontal_wrapped(|ui| {
                if ui
                    .button(tr(
                        self.language,
                        "Reload from disk (read-only)",
                        "ディスクから再読み込み（読み取り専用）",
                    ))
                    .clicked()
                {
                    reload = true;
                }
                if let Ok(snapshot) = &self.config {
                    let mut details = vec![format!("{} bytes", snapshot.size_bytes)];
                    if let Some(modified) = snapshot.modified.and_then(format_system_time_utc) {
                        details.push(format!(
                            "{} {modified}",
                            tr(self.language, "modified", "更新")
                        ));
                    }
                    ui.label(RichText::new(details.join(" · ")).weak());
                }
                ui.label(
                    RichText::new(tr(
                        self.language,
                        "This app never writes to the configuration file or the registry.",
                        "このアプリは設定ファイルやレジストリへ一切書き込みません。",
                    ))
                    .weak(),
                );
            });
            ui.add_space(6.0);
        });
        if reload {
            self.reload();
        }
    }

    fn show_body(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            for tab in Tab::ALL {
                let selected = self.tab == tab;
                let label = RichText::new(tab.label(self.language)).size(15.0);
                let label = if selected { label.strong() } else { label };
                if ui.selectable_label(selected, label).clicked() {
                    self.tab = tab;
                }
            }
        });
        ui.separator();
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add_space(4.0);
                match &self.config {
                    Ok(snapshot) => match self.tab {
                        Tab::Groups => show_groups_tab(ui, self.language, snapshot),
                        Tab::ExternalSources => {
                            show_external_sources_tab(ui, self.language, snapshot)
                        }
                        Tab::Advanced => show_advanced_tab(ui, self.language, snapshot),
                        Tab::AllSettings => show_all_settings_tab(ui, self.language, snapshot),
                    },
                    Err(error) => show_load_error(ui, self.language, error),
                }
                ui.add_space(18.0);
                show_policy_section(ui, self.language, &self.policy);
            });
    }
}

fn show_groups_tab(ui: &mut egui::Ui, language: Language, snapshot: &ConfigSnapshot) {
    ui.heading(tr(language, "Groups", "グループ"));
    ui.add(
        egui::Label::new(
            RichText::new(tr(
                language,
                "Groups isolate native NDI discovery. Senders and receivers only see devices in the same group; an empty value means the default group.",
                "グループは純正 NDI の検出を分離します。送信側と受信側は同じグループの機器だけを認識します。空欄は既定のグループです。",
            ))
            .weak(),
        )
        .wrap(),
    );
    ui.add_space(8.0);
    for spec in GROUP_SPECS {
        setting_row(ui, language, snapshot, spec);
    }
}

fn show_external_sources_tab(ui: &mut egui::Ui, language: Language, snapshot: &ConfigSnapshot) {
    ui.heading(tr(language, "External Sources", "外部ソース"));
    ui.add(
        egui::Label::new(
            RichText::new(tr(
                language,
                "External Sources lists native NDI sources outside the local network, together with the discovery servers that find them.",
                "外部ソースは、ローカルネットワーク外にある純正 NDI ソースと、それを見つけるためのディスカバリーサーバーを扱います。",
            ))
            .weak(),
        )
        .wrap(),
    );
    ui.add_space(8.0);
    for spec in EXTERNAL_SPECS {
        setting_row(ui, language, snapshot, spec);
    }
}

fn show_advanced_tab(ui: &mut egui::Ui, language: Language, snapshot: &ConfigSnapshot) {
    ui.heading(tr(language, "Advanced", "詳細設定"));
    ui.add(
        egui::Label::new(
            RichText::new(tr(
                language,
                "Advanced settings control the machine name, network adapters, source filtering, and transport ports. Items marked with a caution badge can disconnect sources or change network traffic.",
                "詳細設定は、マシン名、ネットワークアダプター、ソースフィルター、トランスポートのポートを扱います。注意バッジの付いた項目は、ソースが見えなくなったりネットワーク通信が変わったりする原因になります。",
            ))
            .weak(),
        )
        .wrap(),
    );
    ui.add_space(8.0);
    for spec in ADVANCED_SPECS {
        setting_row(ui, language, snapshot, spec);
    }
}

fn show_all_settings_tab(ui: &mut egui::Ui, language: Language, snapshot: &ConfigSnapshot) {
    ui.heading(tr(language, "All settings", "すべての設定"));
    ui.add(
        egui::Label::new(
            RichText::new(tr(
                language,
                "The complete tree read from the configuration file. Unknown keys are shown as-is. Values whose key looks secret-like are replaced with \"(hidden)\".",
                "設定ファイルから読み取ったツリー全体です。未知のキーもそのまま表示します。秘密情報らしいキーの値は \"(hidden)\" に置換しています。",
            ))
            .weak(),
        )
        .wrap(),
    );
    ui.add_space(8.0);
    egui::Frame::new()
        .fill(ui.visuals().faint_bg_color)
        .inner_margin(egui::Margin::same(10))
        .corner_radius(egui::CornerRadius::same(6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            show_json_tree(ui, &snapshot.root, tr(language, "root", "ルート"), 0);
        });
}

fn show_json_tree(ui: &mut egui::Ui, value: &Value, name: &str, depth: usize) {
    match value {
        Value::Object(map) => {
            let title = RichText::new(format!("{name}  {{{}}}", map.len()))
                .monospace()
                .strong();
            egui::CollapsingHeader::new(title)
                .default_open(depth < 2)
                .show(ui, |ui| {
                    if map.is_empty() {
                        ui.label(RichText::new("{}").monospace().weak());
                    }
                    for (key, child) in map {
                        show_json_tree(ui, child, key, depth + 1);
                    }
                });
        }
        Value::Array(items) => {
            let title = RichText::new(format!("{name}  [{}]", items.len()))
                .monospace()
                .strong();
            egui::CollapsingHeader::new(title)
                .default_open(depth < 2)
                .show(ui, |ui| {
                    if items.is_empty() {
                        ui.label(RichText::new("[]").monospace().weak());
                    }
                    for (index, child) in items.iter().enumerate() {
                        show_json_tree(ui, child, &format!("[{index}]"), depth + 1);
                    }
                });
        }
        scalar => {
            // `Value`'s Display is compact JSON, so strings stay quoted and escaped.
            let text = format!("{name}: {scalar}");
            ui.add(
                egui::Label::new(RichText::new(text).monospace())
                    .selectable(true)
                    .wrap(),
            );
        }
    }
}

fn setting_row(
    ui: &mut egui::Ui,
    language: Language,
    snapshot: &ConfigSnapshot,
    spec: &SettingSpec,
) {
    egui::Frame::new()
        .fill(ui.visuals().faint_bg_color)
        .inner_margin(egui::Margin::same(10))
        .corner_radius(egui::CornerRadius::same(6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(tr(language, spec.title_en, spec.title_ja))
                        .strong()
                        .size(15.0),
                );
                if let Some(caution) = spec.caution {
                    caution_badge(ui, language, caution);
                }
                ui.label(RichText::new(spec.key).monospace().weak());
            });
            ui.add(
                egui::Label::new(RichText::new(tr(language, spec.help_en, spec.help_ja)).weak())
                    .wrap(),
            );
            ui.add_space(3.0);
            match snapshot.lookup(spec.key) {
                Some(value) => {
                    ui.add(
                        egui::Label::new(
                            RichText::new(value_text(value, language))
                                .monospace()
                                .size(15.0),
                        )
                        .selectable(true)
                        .wrap(),
                    );
                }
                None => {
                    ui.label(
                        RichText::new(tr(
                            language,
                            "(not set in this file)",
                            "（このファイルには未設定）",
                        ))
                        .weak()
                        .italics(),
                    );
                }
            }
        });
    ui.add_space(6.0);
}

fn value_text(value: &Value, language: Language) -> String {
    match value {
        Value::String(text) if text.is_empty() => {
            tr(language, "(empty string)", "（空文字列）").to_string()
        }
        Value::String(text) => text.clone(),
        Value::Null => tr(language, "(null)", "（null）").to_string(),
        other => other.to_string(),
    }
}

fn caution_badge(ui: &mut egui::Ui, language: Language, caution: Caution) {
    egui::Frame::new()
        .fill(CAUTION_BG)
        .inner_margin(egui::Margin::symmetric(6, 1))
        .corner_radius(egui::CornerRadius::same(4))
        .show(ui, |ui| {
            ui.label(
                RichText::new(format!("⚠ {}", caution.label(language)))
                    .color(Color32::WHITE)
                    .strong()
                    .size(12.0),
            );
        });
}

fn show_load_error(ui: &mut egui::Ui, language: Language, error: &LoadError) {
    egui::Frame::new()
        .fill(ERROR_BG)
        .inner_margin(egui::Margin::same(12))
        .corner_radius(egui::CornerRadius::same(6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            match error {
                LoadError::NotFound { searched } => {
                    ui.label(
                        RichText::new(tr(
                            language,
                            "NDI configuration file not found",
                            "NDI 設定ファイルが見つかりません",
                        ))
                        .strong()
                        .size(16.0)
                        .color(WARNING_TEXT),
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(tr(
                                language,
                                "This read-only viewer did not create a configuration file. Checked locations:",
                                "この読み取り専用ビューアーは設定ファイルを作成しません。確認した場所:",
                            ))
                            .color(WARNING_TEXT),
                        )
                        .wrap(),
                    );
                    for path in searched {
                        ui.add(
                            egui::Label::new(
                                RichText::new(path.display().to_string())
                                    .monospace()
                                    .color(WARNING_TEXT),
                            )
                            .selectable(true)
                            .wrap(),
                        );
                    }
                    ui.add(
                        egui::Label::new(
                            RichText::new(tr(
                                language,
                                "Set the NCT_NDI_CONFIG environment variable to read a specific file, then reload.",
                                "特定のファイルを読むには環境変数 NCT_NDI_CONFIG を指定してから再読み込みしてください。",
                            ))
                            .color(WARNING_TEXT),
                        )
                        .wrap(),
                    );
                }
                LoadError::Io { path, message } => {
                    ui.label(
                        RichText::new(tr(
                            language,
                            "Could not read the NDI configuration file",
                            "NDI 設定ファイルを読み取れませんでした",
                        ))
                        .strong()
                        .size(16.0)
                        .color(WARNING_TEXT),
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(path.display().to_string())
                                .monospace()
                                .color(WARNING_TEXT),
                        )
                        .selectable(true)
                        .wrap(),
                    );
                    ui.add(
                        egui::Label::new(RichText::new(message.as_str()).color(WARNING_TEXT)).wrap(),
                    );
                }
                LoadError::InvalidJson { path, message } => {
                    ui.label(
                        RichText::new(tr(
                            language,
                            "The NDI configuration file is not valid JSON",
                            "NDI 設定ファイルが正しい JSON ではありません",
                        ))
                        .strong()
                        .size(16.0)
                        .color(WARNING_TEXT),
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(path.display().to_string())
                                .monospace()
                                .color(WARNING_TEXT),
                        )
                        .selectable(true)
                        .wrap(),
                    );
                    ui.add(
                        egui::Label::new(RichText::new(message.as_str()).color(WARNING_TEXT)).wrap(),
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(tr(
                                language,
                                "The file has been left exactly as it is. Nothing was repaired, rewritten, or saved.",
                                "ファイルは一切変更していません。修復・書き換え・保存は行っていません。",
                            ))
                            .color(WARNING_TEXT),
                        )
                        .wrap(),
                    );
                }
            }
        });
}

fn show_policy_section(ui: &mut egui::Ui, language: Language, policy: &PolicySnapshot) {
    ui.separator();
    ui.add_space(6.0);
    ui.heading(tr(
        language,
        "Policy overrides (read-only)",
        "ポリシー上書き（読み取り専用）",
    ));
    match policy {
        PolicySnapshot::NotApplicable => {
            ui.add(
                egui::Label::new(
                    RichText::new(tr(
                        language,
                        "Not applicable on this OS. Windows management policy under HKLM\\SOFTWARE\\NDI is read only on Windows.",
                        "この OS では対象外です。Windows の管理ポリシー HKLM\\SOFTWARE\\NDI は Windows でのみ読み取ります。",
                    ))
                    .weak(),
                )
                .wrap(),
            );
        }
        PolicySnapshot::NotPresent => {
            ui.add(
                egui::Label::new(
                    RichText::new(tr(
                        language,
                        "No policy overrides found under HKLM\\SOFTWARE\\NDI. The values shown above come only from the configuration file.",
                        "HKLM\\SOFTWARE\\NDI 配下にポリシー上書きは見つかりませんでした。上に表示した値は設定ファイルのものだけです。",
                    ))
                    .weak(),
                )
                .wrap(),
            );
        }
        PolicySnapshot::Available(report) => {
            ui.add(
                egui::Label::new(
                    RichText::new(tr(
                        language,
                        "Registry values under HKLM\\SOFTWARE\\NDI override the configuration file for native NDI apps. They are shown for reference only and cannot be changed here.",
                        "HKLM\\SOFTWARE\\NDI 配下のレジストリ値は、純正 NDI アプリでは設定ファイルより優先されます。参照用の表示のみで、ここからは変更できません。",
                    ))
                    .weak(),
                )
                .wrap(),
            );
            ui.add_space(4.0);
            if report.values.is_empty() && report.errors.is_empty() {
                ui.add(
                    egui::Label::new(
                        RichText::new(tr(
                            language,
                            "The policy key exists but contains no values or subkeys.",
                            "ポリシーキーは存在しますが、値やサブキーはありません。",
                        ))
                        .weak(),
                    )
                    .wrap(),
                );
            }
            for value in &report.values {
                policy_row(ui, language, value);
            }
            for error in &report.errors {
                ui.add(
                    egui::Label::new(
                        RichText::new(format!(
                            "{}: {error}",
                            tr(
                                language,
                                "Could not read part of the policy key",
                                "ポリシーキーの一部を読み取れませんでした",
                            )
                        ))
                        .color(ERROR_COLOR),
                    )
                    .wrap(),
                );
            }
        }
        PolicySnapshot::Error(message) => {
            ui.add(
                egui::Label::new(
                    RichText::new(format!(
                        "{}: {message}",
                        tr(
                            language,
                            "Could not read policy overrides under HKLM\\SOFTWARE\\NDI",
                            "HKLM\\SOFTWARE\\NDI のポリシー上書きを読み取れませんでした",
                        )
                    ))
                    .color(ERROR_COLOR),
                )
                .wrap(),
            );
        }
    }
}

fn policy_row(ui: &mut egui::Ui, language: Language, value: &PolicyValue) {
    egui::Frame::new()
        .fill(ui.visuals().faint_bg_color)
        .inner_margin(egui::Margin::same(8))
        .corner_radius(egui::CornerRadius::same(5))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(format!("HKLM\\{}", value.key_path))
                        .monospace()
                        .strong(),
                );
                ui.label(RichText::new("›").weak());
                let name = if value.name.is_empty() {
                    tr(language, "(default)", "（既定）")
                } else {
                    value.name.as_str()
                };
                ui.label(RichText::new(name).monospace());
                ui.label(RichText::new(value.kind).monospace().weak());
            });
            ui.add(
                egui::Label::new(RichText::new(value.data.as_str()).monospace())
                    .selectable(true)
                    .wrap(),
            );
        });
    ui.add_space(4.0);
}

fn format_system_time_utc(time: SystemTime) -> Option<String> {
    let seconds = time.duration_since(SystemTime::UNIX_EPOCH).ok()?.as_secs();
    Some(format_unix_utc(seconds as i64))
}

/// Format a Unix timestamp as `YYYY-MM-DD HH:MM:SS UTC` without extra dependencies.
fn format_unix_utc(seconds: i64) -> String {
    let days = seconds.div_euclid(86_400);
    let second_of_day = seconds.rem_euclid(86_400);
    let hour = second_of_day / 3_600;
    let minute = (second_of_day % 3_600) / 60;
    let second = second_of_day % 60;

    // Howard Hinnant's civil-from-days algorithm.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    };
    let year = if month <= 2 { year + 1 } else { year };
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02} UTC")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unix_timestamps_are_formatted_as_utc() {
        assert_eq!(format_unix_utc(0), "1970-01-01 00:00:00 UTC");
        assert_eq!(format_unix_utc(1_700_000_000), "2023-11-14 22:13:20 UTC");
        assert_eq!(format_unix_utc(951_782_400), "2000-02-29 00:00:00 UTC");
    }

    #[test]
    fn the_warning_banner_keeps_every_required_sentence() {
        for needle in [
            "read-only viewer for native NDI settings",
            "official Access Manager",
            "every application that uses native NDI",
            "does not change anything",
            "restarted",
        ] {
            assert!(WARNING_EN.contains(needle), "missing: {needle}");
        }
        for needle in [
            "読み取り専用ビューアー",
            "公式 Access Manager",
            "純正 NDI を使う全アプリに影響",
            "このアプリからは行いません",
            "再起動が必要です",
        ] {
            assert!(WARNING_JA.contains(needle), "missing: {needle}");
        }
    }
}
