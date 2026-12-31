//! Studio Monitor: discover sources, watch video, hear audio, signal tally, and
//! optionally send keyboard/pointer input to a source that advertises KVM.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;

use std::time::{Duration, Instant};

use audio::{AudioPlayer, AudioStatus, output_devices};
use eframe::egui;
use egui::{Color32, Key, Modifiers, PointerButton, Rect, Sense, TextureHandle, TextureOptions};
use nct_core::{Language, LaunchOverrides, ThemePreference, init_logging, tr};
use nct_media::{
    ConnectionState, DiscoveryEvent, DiscoveryService, KvmEvent, MonitorSession, PeerInfo, Quality,
    SessionEvent, SessionStats, Source, TallyState,
};
use nct_ui::tally_lamps;

#[cfg(target_os = "macos")]
fn warm_local_network_permission() {
    let marker = nct_core::config_dir().join("studio-monitor-local-network-permission");
    if marker.exists() {
        return;
    }
    std::thread::spawn(move || {
        match nct_media::MediaSender::create("NCT Studio Monitor", false, false) {
            Ok(sender) => {
                std::thread::sleep(std::time::Duration::from_secs(2));
                sender.close();
                if let Some(parent) = marker.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let _ = std::fs::write(&marker, "prompted\n");
            }
            Err(error) => {
                eprintln!("local network permission warm-up failed: {error}");
            }
        }
    });
}

fn main() -> eframe::Result<()> {
    init_logging();
    #[cfg(target_os = "macos")]
    warm_local_network_permission();
    let overrides = LaunchOverrides::from_process();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("NCT Studio Monitor")
            .with_inner_size([1320.0, 820.0])
            .with_min_inner_size([960.0, 620.0]),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    eframe::run_native(
        "NCT Studio Monitor",
        options,
        Box::new(move |cc| {
            nct_ui::setup(&cc.egui_ctx, overrides.theme);
            Ok(Box::new(MonitorApp::new(
                overrides.language,
                overrides.theme,
            )))
        }),
    )
}

struct MonitorApp {
    language: Language,
    theme: ThemePreference,
    discovery: DiscoveryService,
    sources: Vec<Source>,
    selected_name: Option<String>,
    session: Option<MonitorSession>,
    state: Option<ConnectionState>,
    video_texture: Option<TextureHandle>,
    video_size: Option<(u32, u32)>,
    video_rect: Option<Rect>,
    stats: SessionStats,
    peer: PeerInfo,
    tally: TallyState,
    local_tally: TallyState,
    tally_unsupported: Option<String>,
    error: Option<String>,
    quality: Quality,
    clean_feed: bool,
    audio: Option<AudioPlayer>,
    audio_devices: Vec<String>,
    audio_device_index: usize,
    audio_enabled: bool,
    volume: u8,
    muted: bool,
    remote_control: bool,
    remote_capture: bool,
    last_pointer: Option<(u16, u16, bool, bool)>,
    frames_window: u64,
    fps_window_start: Instant,
    fps_display: f32,
    frame_total: u64,
}

impl MonitorApp {
    fn new(language: Language, theme: ThemePreference) -> Self {
        let audio_devices = output_devices();
        let audio = Some(AudioPlayer::start(None));
        Self {
            language,
            theme,
            discovery: DiscoveryService::start(),
            sources: Vec::new(),
            selected_name: None,
            session: None,
            state: None,
            video_texture: None,
            video_size: None,
            video_rect: None,
            stats: SessionStats::default(),
            peer: PeerInfo::default(),
            tally: TallyState::default(),
            local_tally: TallyState::default(),
            tally_unsupported: None,
            error: None,
            quality: Quality::Full,
            clean_feed: false,
            audio,
            audio_devices,
            audio_device_index: 0,
            audio_enabled: true,
            volume: 100,
            muted: false,
            remote_control: false,
            remote_capture: false,
            last_pointer: None,
            frames_window: 0,
            fps_window_start: Instant::now(),
            fps_display: 0.0,
            frame_total: 0,
        }
    }

    fn connect(&mut self, source: Source) {
        self.release_remote();
        self.session = None;
        self.selected_name = Some(source.name.clone());
        self.state = Some(ConnectionState::Connecting);
        self.peer = PeerInfo::default();
        self.tally = TallyState::default();
        self.local_tally = TallyState::default();
        self.tally_unsupported = None;
        self.error = None;
        self.stats = SessionStats::default();
        self.remote_control = false;
        self.frames_window = 0;
        self.frame_total = 0;
        self.fps_window_start = Instant::now();
        self.fps_display = 0.0;
        match MonitorSession::open(&source) {
            Ok(session) => self.session = Some(session),
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    fn disconnect(&mut self) {
        self.release_remote();
        self.session = None;
        self.state = None;
        self.peer = PeerInfo::default();
        self.tally = TallyState::default();
        self.tally_unsupported = None;
        self.video_size = None;
        self.video_texture = None;
        self.remote_control = false;
    }

    fn release_remote(&mut self) {
        if let Some((x, y, _, _)) = self.last_pointer
            && let Some(session) = &self.session
        {
            session.send_kvm(KvmEvent::pointer(x, y, false, false));
        }
        self.last_pointer = None;
        self.remote_capture = false;
    }

    fn drain_events(&mut self, ctx: &egui::Context) {
        while let Some(event) = self.discovery.try_recv() {
            match event {
                DiscoveryEvent::Sources(sources) => self.sources = sources,
                DiscoveryEvent::Error(error) => self.error = Some(error),
            }
        }
        let mut ended = false;
        let events: Vec<SessionEvent> = self
            .session
            .as_ref()
            .map(|session| std::iter::from_fn(|| session.try_recv()).collect())
            .unwrap_or_default();
        for event in events {
            match event {
                SessionEvent::State(state) => {
                    if matches!(state, ConnectionState::Disconnected) {
                        self.release_remote();
                        self.peer = PeerInfo::default();
                    }
                    self.state = Some(state);
                }
                SessionEvent::Video(frame) => {
                    let image = egui::ColorImage::from_rgba_unmultiplied(
                        [frame.width as usize, frame.height as usize],
                        &frame.data,
                    );
                    let same_size = self.video_size == Some((frame.width, frame.height));
                    match &mut self.video_texture {
                        Some(texture) if same_size => {
                            texture.set(image, TextureOptions::LINEAR);
                        }
                        _ => {
                            self.video_texture = Some(ctx.load_texture(
                                "monitor-video",
                                image,
                                TextureOptions::LINEAR,
                            ));
                        }
                    }
                    self.video_size = Some((frame.width, frame.height));
                    self.frame_total += 1;
                    self.frames_window += 1;
                }
                SessionEvent::Audio(block) => {
                    if self.audio_enabled
                        && let Some(player) = &self.audio
                    {
                        player.push(&block);
                    }
                }
                SessionEvent::Peer(peer) => {
                    if !peer.kvm {
                        self.release_remote();
                        self.remote_control = false;
                    }
                    self.peer = peer;
                }
                SessionEvent::Tally(tally) => self.tally = tally,
                SessionEvent::TallyUnsupported(message) => {
                    self.tally_unsupported = Some(message);
                }
                SessionEvent::Stats(stats) => self.stats = stats,
                SessionEvent::Error(error) => self.error = Some(error),
                SessionEvent::Ended => ended = true,
            }
        }
        if ended {
            self.session = None;
            self.state = Some(ConnectionState::Disconnected);
        }
        if self.fps_window_start.elapsed() >= Duration::from_secs(1) {
            self.fps_display = self.frames_window as f32
                / self.fps_window_start.elapsed().as_secs_f32().max(0.001);
            self.frames_window = 0;
            self.fps_window_start = Instant::now();
        }
    }

    fn apply_audio_controls(&mut self) {
        if let Some(player) = &self.audio {
            player.set_volume(self.volume);
            player.set_muted(self.muted);
        }
    }

    fn change_audio_device(&mut self, index: usize) {
        self.audio = None;
        let name = self.audio_devices.get(index).cloned();
        self.audio = Some(AudioPlayer::start(name));
        self.audio_device_index = index;
    }

    fn send_text_keys(&mut self, text: &str) {
        let Some(session) = &self.session else {
            return;
        };
        for ch in text.chars() {
            if ch.is_ascii() && !ch.is_ascii_control() {
                let code = ch as u8;
                session.send_kvm(KvmEvent::key(code, true));
                session.send_kvm(KvmEvent::key(code, false));
            }
        }
    }

    fn handle_remote_input(&mut self, ctx: &egui::Context, video_rect: Rect) {
        if !self.remote_capture {
            return;
        }
        let focused = ctx.input(|i| i.focused);
        let leave = ctx.input_mut(|i| {
            i.consume_key(
                Modifiers {
                    ctrl: true,
                    alt: true,
                    ..Default::default()
                },
                Key::Escape,
            )
        });
        if !focused || leave {
            self.release_remote();
            return;
        }
        let events = ctx.input(|i| i.events.clone());
        for event in events {
            match event {
                egui::Event::Text(text) => self.send_text_keys(&text),
                egui::Event::Key {
                    key, pressed: true, ..
                } => {
                    let code = match key {
                        Key::Backspace => Some(0x08),
                        Key::Tab => Some(0x09),
                        Key::Enter => Some(0x0d),
                        Key::Delete => Some(0x7f),
                        _ => None,
                    };
                    if let Some(code) = code
                        && let Some(session) = &self.session
                    {
                        session.send_kvm(KvmEvent::key(code, true));
                        session.send_kvm(KvmEvent::key(code, false));
                    }
                }
                _ => {}
            }
        }
        let (pointer, primary, secondary) = ctx.input(|i| {
            (
                i.pointer.latest_pos(),
                i.pointer.button_down(PointerButton::Primary),
                i.pointer.button_down(PointerButton::Secondary),
            )
        });
        let inside = pointer.filter(|pos| video_rect.contains(*pos));
        if let Some(pos) = inside {
            let nx = ((pos.x - video_rect.left()) / video_rect.width().max(1.0) * 0x7fff as f32)
                .round()
                .clamp(0.0, 0x7fff as f32) as u16;
            let ny = ((pos.y - video_rect.top()) / video_rect.height().max(1.0) * 0x7fff as f32)
                .round()
                .clamp(0.0, 0x7fff as f32) as u16;
            let next = (nx, ny, primary, secondary);
            if self.last_pointer != Some(next) {
                self.last_pointer = Some(next);
                if let Some(session) = &self.session {
                    session.send_kvm(KvmEvent::pointer(nx, ny, primary, secondary));
                }
            }
        } else if let Some((x, y, old_primary, old_secondary)) = self.last_pointer
            && (old_primary || old_secondary)
        {
            let next = (x, y, false, false);
            self.last_pointer = Some(next);
            if let Some(session) = &self.session {
                session.send_kvm(KvmEvent::pointer(x, y, false, false));
            }
        }
    }

    fn video_area(&mut self, ui: &mut egui::Ui, clean: bool) {
        let available = ui.available_size();
        let (outer, response) = ui.allocate_exact_size(available, Sense::click_and_drag());
        ui.painter()
            .rect_filled(outer, 0.0, Color32::from_rgb(5, 7, 10));
        if let (Some(texture), Some((width, height))) = (&self.video_texture, self.video_size) {
            let aspect = width as f32 / height.max(1) as f32;
            let mut size = outer.size();
            if size.x / size.y > aspect {
                size.x = size.y * aspect;
            } else {
                size.y = size.x / aspect;
            }
            let rect = Rect::from_center_size(outer.center(), size);
            ui.painter().image(
                texture.id(),
                rect,
                Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                Color32::WHITE,
            );
            self.video_rect = Some(rect);
            if response.clicked() && self.remote_control && self.peer.kvm {
                self.remote_capture = true;
            }
        } else {
            self.video_rect = None;
            let text = if self.session.is_some() {
                tr(self.language, "Waiting for video…", "映像を待機中…")
            } else {
                tr(
                    self.language,
                    "Choose a source to start monitoring.",
                    "ソースを選ぶと監視を始めます。",
                )
            };
            ui.painter().text(
                outer.center(),
                egui::Align2::CENTER_CENTER,
                text,
                egui::FontId::proportional(18.0),
                Color32::from_gray(150),
            );
        }
        if clean {
            ui.painter().text(
                egui::pos2(outer.left() + 16.0, outer.bottom() - 18.0),
                egui::Align2::LEFT_CENTER,
                "F11 / Esc: exit clean feed",
                egui::FontId::proportional(13.0),
                Color32::from_white_alpha(110),
            );
        }
        if let Some(rect) = self.video_rect {
            self.handle_remote_input(ui.ctx(), rect);
        }
        if response.clicked() && self.remote_control && self.peer.kvm && self.video_rect.is_some() {
            self.remote_capture = true;
        }
    }
}

impl Drop for MonitorApp {
    fn drop(&mut self) {
        self.release_remote();
    }
}

impl eframe::App for MonitorApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        ctx.request_repaint_after(Duration::from_millis(16));
        self.drain_events(&ctx);
        self.apply_audio_controls();

        let toggle_clean = ctx.input(|i| i.key_pressed(Key::F11));
        if toggle_clean {
            self.clean_feed = !self.clean_feed;
        }
        if self.clean_feed {
            let exit = ctx.input(|i| i.key_pressed(Key::Escape));
            if exit {
                self.clean_feed = false;
            } else {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE.fill(Color32::from_rgb(5, 7, 10)))
                    .show(ui, |ui| self.video_area(ui, true));
                return;
            }
        }

        let mut connect_source: Option<Source> = None;
        let mut disconnect = false;
        let mut request_quality: Option<Quality> = None;
        let mut tally_changed = false;
        let mut new_audio_device: Option<usize> = None;
        let mut new_remote_control = self.remote_control;
        let mut new_clean = self.clean_feed;

        egui::Panel::top("header").show(ui, |ui| {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.heading("NDI Community Tools");
                ui.label(egui::RichText::new("Studio Monitor").weak());
                ui.separator();
                let state_text = match self.state {
                    None => tr(self.language, "Not connected", "未接続"),
                    Some(ConnectionState::Connecting) => {
                        tr(self.language, "Connecting…", "接続中…")
                    }
                    Some(ConnectionState::Connected) => tr(self.language, "Connected", "接続済み"),
                    Some(ConnectionState::Reconnecting { attempt }) => {
                        if attempt % 2 == 0 {
                            tr(self.language, "Reconnecting…", "再接続中…")
                        } else {
                            tr(self.language, "Reconnecting", "再接続中")
                        }
                    }
                    Some(ConnectionState::Disconnected) => {
                        tr(self.language, "Disconnected", "切断")
                    }
                };
                let color = match self.state {
                    Some(ConnectionState::Connected) => Color32::from_rgb(80, 200, 130),
                    Some(ConnectionState::Reconnecting { .. }) => Color32::from_rgb(240, 170, 60),
                    Some(ConnectionState::Disconnected) => Color32::from_rgb(230, 100, 100),
                    _ => Color32::from_gray(150),
                };
                ui.colored_label(color, state_text);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self.session.is_some()
                        && ui
                            .button(tr(self.language, "Disconnect", "切断"))
                            .on_hover_text(tr(
                                self.language,
                                "Stop receiving the current source.",
                                "現在のソースから切断します。",
                            ))
                            .clicked()
                    {
                        disconnect = true;
                    }
                    ui.checkbox(
                        &mut new_clean,
                        tr(self.language, "Clean feed", "クリーンフィード"),
                    );
                    egui::ComboBox::from_id_salt("quality")
                        .selected_text(match self.quality {
                            Quality::Full => tr(self.language, "Full quality", "フル画質"),
                            Quality::Reduced => tr(self.language, "Reduced quality", "低画質"),
                        })
                        .show_ui(ui, |ui| {
                            if ui
                                .selectable_value(
                                    &mut self.quality,
                                    Quality::Full,
                                    tr(self.language, "Full quality", "フル画質"),
                                )
                                .changed()
                            {
                                request_quality = Some(Quality::Full);
                            }
                            if ui
                                .selectable_value(
                                    &mut self.quality,
                                    Quality::Reduced,
                                    tr(self.language, "Reduced quality", "低画質"),
                                )
                                .changed()
                            {
                                request_quality = Some(Quality::Reduced);
                            }
                        });
                });
            });
            ui.add_space(6.0);
        });

        egui::Panel::left("sidebar")
            .resizable(false)
            .exact_size(330.0)
            .show(ui, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(tr(self.language, "SOURCES", "ソース")).small().strong(),
                        );
                        if ui
                            .small_button(tr(self.language, "Refresh", "更新"))
                            .clicked()
                        {
                            self.discovery.refresh();
                        }
                    });
                    if self.sources.is_empty() {
                        ui.label(
                            egui::RichText::new(tr(self.language,
                                "Searching the LAN for NDI sources…",
                                "LAN の NDI ソースを検索中…",
                            ))
                            .weak(),
                        );
                    }
                    for source in &self.sources {
                        let selected = self.selected_name.as_deref() == Some(source.name.as_str());
                        let label = format!(
                            "{}{}",
                            source.name,
                            if source.kvm_capable { "  ·  KVM" } else { "" }
                        );
                        let response = ui.add_sized(
                            [ui.available_width(), 30.0],
                            egui::Button::new(label).selected(selected),
                        );
                        if response.clicked() {
                            connect_source = Some(source.clone());
                        }
                    }
                    ui.separator();
                    ui.label(egui::RichText::new(tr(self.language, "TALLY", "タリー")).small().strong());
                    if self.session.is_some() {
                        let mut program = self.local_tally.program;
                        let mut preview = self.local_tally.preview;
                        ui.horizontal(|ui| {
                            if ui.checkbox(&mut program, "Program").changed() {
                                tally_changed = true;
                            }
                            if ui.checkbox(&mut preview, "Preview").changed() {
                                tally_changed = true;
                            }
                        });
                        if tally_changed {
                            self.local_tally = TallyState { program, preview };
                        }
                        tally_lamps(ui, self.language, self.tally.program, self.tally.preview, true);
                        if let Some(message) = &self.tally_unsupported {
                            ui.colored_label(
                                Color32::from_rgb(235, 170, 70),
                                format!("{}: {message}", tr(self.language, "Tally unsupported", "タリー未対応")),
                            );
                        }
                    } else {
                        ui.label(
                            egui::RichText::new(tr(self.language,
                                "Connect to a source to signal tally.",
                                "接続するとタリーを送信できます。",
                            ))
                            .weak(),
                        );
                    }
                    ui.separator();
                    ui.label(egui::RichText::new(tr(self.language, "AUDIO", "音声")).small().strong());
                    ui.checkbox(&mut self.audio_enabled, tr(self.language, "Play audio", "音声を再生"));
                    ui.horizontal(|ui| {
                        ui.label(tr(self.language, "Volume", "音量"));
                        ui.add(egui::Slider::new(&mut self.volume, 0..=100).show_value(true));
                    });
                    ui.checkbox(&mut self.muted, tr(self.language, "Mute", "ミュート"));
                    egui::ComboBox::from_id_salt("audio-device")
                        .selected_text(
                            self.audio_devices
                                .get(self.audio_device_index)
                                .cloned()
                                .unwrap_or_else(|| tr(self.language, "System default", "システム既定").into()),
                        )
                        .show_ui(ui, |ui| {
                            if self.audio_devices.is_empty() {
                                ui.label(tr(self.language, "No output devices", "出力デバイスがありません"));
                            }
                            for (index, name) in self.audio_devices.iter().enumerate() {
                                if ui
                                    .selectable_value(&mut self.audio_device_index, index, name)
                                    .changed()
                                {
                                    new_audio_device = Some(index);
                                }
                            }
                        });
                    if let Some(player) = &self.audio {
                        match player.status() {
                            AudioStatus::Ready { .. } => {}
                            AudioStatus::Starting => {
                                ui.label(egui::RichText::new(tr(self.language, "Opening audio…", "音声出力を準備中…")).weak());
                            }
                            AudioStatus::Unavailable(reason) => {
                                ui.colored_label(
                                    Color32::from_rgb(235, 170, 70),
                                    format!("{}: {reason}", tr(self.language, "Audio unavailable", "音声を再生できません")),
                                );
                            }
                        }
                    }
                    ui.separator();
                    ui.label(egui::RichText::new(tr(self.language, "REMOTE CONTROL", "リモート操作")).small().strong());
                    if self.peer.kvm {
                        let mut remote = new_remote_control;
                        ui.checkbox(&mut remote, tr(self.language, "Enable remote control", "リモート操作を有効にする"));
                        new_remote_control = remote;
                        if self.remote_control {
                            let text = if self.remote_capture {
                                tr(self.language,
                                    "Sending input. Ctrl+Alt+Esc releases it.",
                                    "入力送信中。Ctrl+Alt+Esc で停止します。",
                                )
                            } else {
                                tr(self.language, "Click the video to send input.", "映像をクリックすると入力送信を開始します。")
                            };
                            ui.colored_label(Color32::from_rgb(240, 180, 80), text);
                        }
                        ui.label(
                            egui::RichText::new(tr(self.language,
                                "Pointer, two buttons, ASCII keys. No wheel, modifiers, arrows, F-keys, or IME.",
                                "対応: マウスポインター、マウスの2ボタン、ASCII キー。ホイール、修飾キー、矢印、F キー、IME は未対応。",
                            ))
                            .small()
                            .weak(),
                        );
                    } else {
                        ui.label(
                            egui::RichText::new(tr(self.language,
                                "This source does not advertise remote input.",
                                "このソースはリモート操作に未対応です。",
                            ))
                            .weak(),
                        );
                    }
                    ui.separator();
                    ui.label(egui::RichText::new(tr(self.language, "STATISTICS", "統計")).small().strong());
                    ui.label(format!("{} {:.1} fps", tr(self.language, "Video", "映像"), self.fps_display));
                    ui.label(format!(
                        "{} {}",
                        tr(self.language, "Frames", "フレーム"),
                        self.stats.video.frames
                    ));
                    ui.label(format!(
                        "{} {:.2} Mbps",
                        tr(self.language, "Bitrate", "ビットレート"),
                        self.stats.video.bitrate_bps.unwrap_or(0) as f64 / 1_000_000.0
                    ));
                    ui.label(format!(
                        "{} {}",
                        tr(self.language, "Dropped by transport", "転送による破棄"),
                        self.stats.video.dropped + self.stats.audio.dropped
                    ));
                    ui.label(format!(
                        "{} {}",
                        tr(self.language, "Preview skipped", "プレビュー省略"),
                        self.stats.preview_dropped
                    ));
                    ui.label(format!(
                        "{} {}",
                        tr(self.language, "Reconnects", "再接続回数"),
                        self.stats.reconnects
                    ));
                    if let Some(latency) = self.stats.video.latency_ms {
                        ui.label(format!("{} {} ms", tr(self.language, "Transport latency", "転送遅延"), latency));
                    }
                    ui.add_space(12.0);
                });
            });

        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .inner_margin(0.0)
                    .fill(Color32::from_rgb(5, 7, 10)),
            )
            .show(ui, |ui| {
                if let Some(error) = &self.error {
                    egui::Area::new(egui::Id::unique("error-banner"))
                        .anchor(egui::Align2::CENTER_TOP, [0.0, 60.0])
                        .show(&ctx, |ui| {
                            egui::Frame::popup(ui.style()).show(ui, |ui| {
                                ui.colored_label(
                                    Color32::from_rgb(255, 150, 140),
                                    format!("{}: {error}", tr(self.language, "Error", "エラー")),
                                );
                            });
                        });
                }
                self.video_area(ui, false);
            });

        if new_clean != self.clean_feed {
            self.clean_feed = new_clean;
        }
        if let Some(source) = connect_source {
            self.connect(source);
        }
        if disconnect {
            self.disconnect();
        }
        if let Some(quality) = request_quality
            && let Some(session) = &self.session
        {
            session.request_quality(quality);
        }
        if tally_changed && let Some(session) = &self.session {
            session.set_tally(self.local_tally.program, self.local_tally.preview);
        }
        if let Some(index) = new_audio_device {
            self.change_audio_device(index);
        }
        if new_remote_control != self.remote_control {
            self.remote_control = new_remote_control;
            if !new_remote_control {
                self.release_remote();
            }
        }
        let _ = self.theme;
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn macos_info_plist_declares_local_network() {
        let plist = include_str!("../Info.plist");
        assert!(plist.contains("NSLocalNetworkUsageDescription"));
        assert!(plist.contains("NSBonjourServices"));
        assert!(plist.contains("_ndi._tcp"));
    }
}
