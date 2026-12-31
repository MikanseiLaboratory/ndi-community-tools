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
    AdaptiveQuality, AudioBlock, AudioSampleFormat, ColorInfo, ConnectionState, DiscoveryEvent,
    DiscoveryService, KvmEvent, MonitorSession, PeerInfo, Quality, ReceptionRates, SessionEvent,
    SessionStats, Source, TallyState, measure_reception_rates,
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
    connected_source: Option<Source>,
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
    adaptive_quality: AdaptiveQuality,
    auto_last_dropped: u64,
    auto_last_tick: Instant,
    clean_feed: bool,
    audio: Option<AudioPlayer>,
    audio_devices: Vec<String>,
    audio_device_index: usize,
    audio_enabled: bool,
    volume: u8,
    remote_control: bool,
    remote_capture: bool,
    last_pointer: Option<(u16, u16, bool, bool)>,
    frames_window: u64,
    fps_window_start: Instant,
    fps_display: f32,
    frame_total: u64,
    video_color: Option<ColorInfo>,
    video_bit_depth: Option<u8>,
    audio_format: Option<(u32, u16, AudioSampleFormat)>,
    last_metadata: Option<String>,
    audio_peak_l: f32,
    audio_peak_r: f32,
    rates_previous: SessionStats,
    rates_at: Instant,
    reception_rates: ReceptionRates,
}

fn audio_peaks(block: &AudioBlock) -> (f32, f32) {
    let channels = block.channels.max(1) as usize;
    let mut left = 0.0_f32;
    let mut right = 0.0_f32;
    for (index, sample) in block.samples.iter().enumerate() {
        let peak = sample.abs();
        match index % channels {
            0 => left = left.max(peak),
            1 => right = right.max(peak),
            _ => {}
        }
    }
    if channels == 1 {
        right = left;
    }
    (left.clamp(0.0, 1.0), right.clamp(0.0, 1.0))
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
            connected_source: None,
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
            adaptive_quality: AdaptiveQuality::default(),
            auto_last_dropped: 0,
            auto_last_tick: Instant::now(),
            clean_feed: false,
            audio,
            audio_devices,
            audio_device_index: 0,
            audio_enabled: true,
            volume: 100,
            remote_control: false,
            remote_capture: false,
            last_pointer: None,
            frames_window: 0,
            fps_window_start: Instant::now(),
            fps_display: 0.0,
            frame_total: 0,
            video_color: None,
            video_bit_depth: None,
            audio_format: None,
            last_metadata: None,
            audio_peak_l: 0.0,
            audio_peak_r: 0.0,
            rates_previous: SessionStats::default(),
            rates_at: Instant::now(),
            reception_rates: ReceptionRates::default(),
        }
    }

    fn connect(&mut self, source: Source) {
        self.release_remote();
        self.session = None;
        self.selected_name = Some(source.name.clone());
        self.connected_source = Some(source.clone());
        self.state = Some(ConnectionState::Connecting);
        self.peer = PeerInfo::default();
        self.tally = TallyState::default();
        self.local_tally = TallyState::default();
        self.tally_unsupported = None;
        self.error = None;
        self.stats = SessionStats::default();
        self.adaptive_quality = AdaptiveQuality::default();
        self.auto_last_dropped = 0;
        self.auto_last_tick = Instant::now();
        self.video_color = None;
        self.video_bit_depth = None;
        self.audio_format = None;
        self.last_metadata = None;
        self.audio_peak_l = 0.0;
        self.audio_peak_r = 0.0;
        self.rates_previous = SessionStats::default();
        self.rates_at = Instant::now();
        self.reception_rates = ReceptionRates::default();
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
        self.connected_source = None;
        self.state = None;
        self.peer = PeerInfo::default();
        self.tally = TallyState::default();
        self.tally_unsupported = None;
        self.video_size = None;
        self.video_texture = None;
        self.remote_control = false;
        self.adaptive_quality = AdaptiveQuality::default();
        self.audio_format = None;
        self.last_metadata = None;
        self.audio_peak_l = 0.0;
        self.audio_peak_r = 0.0;
        self.rates_previous = SessionStats::default();
        self.rates_at = Instant::now();
        self.reception_rates = ReceptionRates::default();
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
                    self.video_color = frame.color.clone();
                    self.video_bit_depth = frame.bit_depth;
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
                    self.audio_format = Some((block.rate, block.channels, block.source_format));
                    let (left, right) = audio_peaks(&block);
                    self.audio_peak_l = self.audio_peak_l.max(left);
                    self.audio_peak_r = self.audio_peak_r.max(right);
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
                SessionEvent::Metadata(text) => self.last_metadata = Some(text),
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
        if self.session.is_some() && self.rates_at.elapsed() >= Duration::from_secs(1) {
            self.reception_rates =
                measure_reception_rates(&self.rates_previous, &self.stats, self.rates_at.elapsed());
            self.rates_previous = self.stats;
            self.rates_at = Instant::now();
        }
        self.maybe_auto_quality();
    }

    fn maybe_auto_quality(&mut self) {
        if !self.adaptive_quality.enabled()
            || !matches!(self.state, Some(ConnectionState::Connected))
            || self.auto_last_tick.elapsed() < Duration::from_secs(1)
        {
            return;
        }
        let dropped_now = self
            .stats
            .video
            .dropped
            .saturating_add(self.stats.audio.dropped)
            .saturating_add(self.stats.preview_dropped);
        let dropped_in_interval = dropped_now.saturating_sub(self.auto_last_dropped);
        self.auto_last_dropped = dropped_now;
        self.auto_last_tick = Instant::now();
        if let Some(quality) = self.adaptive_quality.observe(dropped_in_interval) {
            self.quality = quality;
            if let Some(session) = &self.session {
                session.request_quality(quality);
            }
        }
    }

    fn apply_audio_controls(&mut self) {
        if let Some(player) = &self.audio {
            player.set_volume(self.volume);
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
        self.audio_peak_l *= 0.92;
        self.audio_peak_r *= 0.92;
        self.drain_events(&ctx);
        self.apply_audio_controls();
        let p = nct_ui::palette(&ctx);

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
        let mut auto_quality_enabled = self.adaptive_quality.enabled();
        let mut auto_quality_changed = false;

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
                    Some(ConnectionState::Connected) => p.success,
                    Some(ConnectionState::Reconnecting { .. }) => p.warning,
                    Some(ConnectionState::Disconnected) => p.danger,
                    _ => p.muted,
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
                    if ui
                        .checkbox(
                            &mut auto_quality_enabled,
                            tr(self.language, "Auto quality", "自動画質"),
                        )
                        .on_hover_text(tr(
                            self.language,
                            "Start at full quality and request the reduced stream after repeated frame drops, then return to full after ten clean seconds. A manual quality choice turns this off.",
                            "フル画質から開始し、フレーム破棄が続くと低画質へ切り替え、10秒間安定するとフル画質へ戻します。手動で画質を選ぶと解除されます。",
                        ))
                        .changed()
                    {
                        auto_quality_changed = true;
                    }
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
                                p.warning,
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
                        ui.add_enabled(
                            self.audio_enabled,
                            egui::Slider::new(&mut self.volume, 0..=100).show_value(true),
                        );
                    });
                    ui.add_enabled_ui(self.audio_enabled, |ui| {
                        egui::ComboBox::from_id_salt("audio-device")
                            .selected_text(
                                self.audio_devices
                                    .get(self.audio_device_index)
                                    .cloned()
                                    .unwrap_or_else(|| {
                                        tr(self.language, "System default", "システム既定").into()
                                    }),
                            )
                            .show_ui(ui, |ui| {
                                if self.audio_devices.is_empty() {
                                    ui.label(tr(
                                        self.language,
                                        "No output devices",
                                        "出力デバイスがありません",
                                    ));
                                }
                                for (index, name) in self.audio_devices.iter().enumerate() {
                                    if ui
                                        .selectable_value(
                                            &mut self.audio_device_index,
                                            index,
                                            name,
                                        )
                                        .changed()
                                    {
                                        new_audio_device = Some(index);
                                    }
                                }
                            });
                    });
                    if let Some(player) = &self.audio {
                        match player.status() {
                            AudioStatus::Ready { .. } => {}
                            AudioStatus::Starting => {
                                ui.label(egui::RichText::new(tr(self.language, "Opening audio…", "音声出力を準備中…")).weak());
                            }
                            AudioStatus::Unavailable(reason) => {
                                ui.colored_label(
                                    p.warning,
                                    format!("{}: {reason}", tr(self.language, "Audio unavailable", "音声を再生できません")),
                                );
                            }
                        }
                    }
                    ui.horizontal(|ui| {
                        ui.label("L");
                        ui.add(
                            egui::ProgressBar::new(self.audio_peak_l.clamp(0.0, 1.0))
                                .desired_width(150.0),
                        );
                    });
                    ui.horizontal(|ui| {
                        ui.label("R");
                        ui.add(
                            egui::ProgressBar::new(self.audio_peak_r.clamp(0.0, 1.0))
                                .desired_width(150.0),
                        );
                    });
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
                            ui.colored_label(p.warning, text);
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
                        tr(self.language, "Receive bitrate", "受信ビットレート"),
                        self.reception_rates
                            .bitrate_bps
                            .or(self.stats.video.bitrate_bps)
                            .unwrap_or(0) as f64
                            / 1_000_000.0
                    ));
                    ui.label(format!(
                        "{} {}",
                        tr(self.language, "Dropped by receiver", "受信側で破棄"),
                        self.stats.video.dropped + self.stats.audio.dropped
                    ));
                    match self.reception_rates.drop_rate_percent {
                        Some(rate) => {
                            ui.label(format!(
                                "{} {:.2}%",
                                tr(self.language, "Drop rate (last interval)", "ドロップ率（直近）"),
                                rate
                            ))
                            .on_hover_text(tr(
                                self.language,
                                "Drops counted by avconduit and the preview channel as a share of attempted frames. This includes slow-consumer and decoder-refused frames, not only network loss.",
                                "avconduit とプレビュー経路が数えた破棄を作試行フレーム数で割った値です。ネットワーク損失だけでなく、消費側の遅れやデコーダー拒否も含みます。",
                            ));
                        }
                        None => {
                            ui.label(format!(
                                "{}: {}",
                                tr(self.language, "Drop rate (last interval)", "ドロップ率（直近）"),
                                tr(self.language, "n/a", "なし")
                            ));
                        }
                    }
                    ui.label(format!(
                        "{} {}",
                        tr(self.language, "Preview skipped", "プレビュー省略"),
                        self.stats.preview_dropped
                    ));
                    ui.label(match self.stats.max_video_gap_ms {
                        Some(gap) => format!(
                            "{} {gap} ms",
                            tr(self.language, "Max frame gap", "最大フレーム間隔")
                        ),
                        None => format!(
                            "{}: {}",
                            tr(self.language, "Max frame gap", "最大フレーム間隔"),
                            tr(self.language, "n/a", "なし")
                        ),
                    });
                    ui.label(format!(
                        "{} {}",
                        tr(self.language, "Reconnects", "再接続回数"),
                        self.stats.reconnects
                    ));
                    ui.label(match self.stats.video.latency_ms {
                        Some(latency) => format!(
                            "{} {latency} ms",
                            tr(self.language, "Transport latency", "転送遅延")
                        ),
                        None => format!(
                            "{}: {}",
                            tr(self.language, "Transport latency", "転送遅延"),
                            tr(self.language, "not reported", "未報告")
                        ),
                    });
                    ui.separator();
                    egui::CollapsingHeader::new(tr(
                        self.language,
                        "ADVANCED DIAGNOSTICS",
                        "高度な診断",
                    ))
                    .default_open(false)
                    .show(ui, |ui| {
                        let quality = match self.quality {
                            Quality::Full => tr(self.language, "Full", "フル"),
                            Quality::Reduced => tr(self.language, "Reduced", "低画質"),
                        };
                        let mode = if self.adaptive_quality.enabled() {
                            tr(self.language, "automatic", "自動")
                        } else {
                            tr(self.language, "manual", "手動")
                        };
                        ui.label(format!(
                            "{}: {quality} ({mode})",
                            tr(self.language, "Quality", "画質")
                        ));
                        if let Some(source) = &self.connected_source {
                            ui.label(format!(
                                "{}: {}",
                                tr(self.language, "Source", "ソース"),
                                source.name
                            ));
                            ui.label(format!(
                                "{}: {}",
                                tr(
                                    self.language,
                                    "Source transport",
                                    "ソースのトランスポート"
                                ),
                                source.transport
                            ))
                            .on_hover_text(tr(
                                self.language,
                                "Transport reported by avconduit. The current relay does not expose NDI's TCP/RUDP mode or protocol version.",
                                "avconduit が報告するトランスポートです。現在の relay は NDI の TCP/RUDP モードやプロトコルバージョンを公開していません。",
                            ));
                            if !source.groups.is_empty() {
                                ui.label(format!(
                                    "{}: {}",
                                    tr(self.language, "Groups", "グループ"),
                                    source.groups.join(", ")
                                ));
                            }
                            if source.attributes.is_empty() {
                                ui.label(tr(
                                    self.language,
                                    "Source attributes: none",
                                    "ソース属性: なし",
                                ));
                            } else {
                                ui.label(
                                    egui::RichText::new(tr(
                                        self.language,
                                        "Source attributes",
                                        "ソース属性",
                                    ))
                                    .small()
                                    .strong(),
                                )
                                .on_hover_text(tr(
                                    self.language,
                                    "Raw TXT record advertised by the source.",
                                    "ソースが広告している TXT レコードの生データです。",
                                ));
                                for (key, value) in &source.attributes {
                                    ui.label(
                                        egui::RichText::new(format!("{key} = {value}"))
                                            .monospace()
                                            .small(),
                                    );
                                }
                            }
                        }
                        match &self.video_color {
                            Some(color) => {
                                ui.label(format!(
                                    "{}: {} / {} / {} / {}",
                                    tr(self.language, "Colour", "色"),
                                    color.primaries,
                                    color.transfer,
                                    color.matrix,
                                    color.range
                                ));
                            }
                            None => {
                                ui.label(tr(
                                    self.language,
                                    "Colour: not declared by source",
                                    "色: ソースから宣言なし",
                                ));
                            }
                        }
                        ui.label(match self.video_bit_depth {
                            Some(depth) => format!(
                                "{}: {depth}-bit {}",
                                tr(self.language, "Declared depth", "宣言ビット深度"),
                                tr(self.language, "(payload 8-bit)", "（映像は8ビット）")
                            ),
                            None => format!(
                                "{}: {}",
                                tr(self.language, "Declared depth", "宣言ビット深度"),
                                tr(self.language, "not declared", "未宣言")
                            ),
                        });
                        if let Some((rate, channels, format)) = self.audio_format {
                            ui.label(format!(
                                "{}: {rate} Hz · {channels} ch · {}",
                                tr(self.language, "Source audio", "音声入力"),
                                format.label()
                            ));
                        }
                        if let Some(metadata) = &self.last_metadata {
                            ui.label(
                                egui::RichText::new(tr(
                                    self.language,
                                    "Source metadata (opaque, display only)",
                                    "ソースメタデータ（表示のみ）",
                                ))
                                .small()
                                .strong(),
                            );
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(metadata).monospace().small(),
                                )
                                .wrap(),
                            );
                        }
                        if self.peer.capabilities.is_empty() {
                            ui.label(tr(
                                self.language,
                                "Capabilities: not reported",
                                "ケーパビリティ: 未報告",
                            ));
                        } else {
                            ui.label(
                                egui::RichText::new(tr(
                                    self.language,
                                    "Reported capabilities",
                                    "報告されたケーパビリティ",
                                ))
                                .small()
                                .strong(),
                            );
                            for (key, value) in &self.peer.capabilities {
                                ui.label(
                                    egui::RichText::new(format!("{key} = {value}"))
                                        .monospace()
                                        .small(),
                                );
                            }
                        }
                        ui.add_space(4.0);
                        ui.label(
                            egui::RichText::new(tr(
                                self.language,
                                "avconduit does not expose connected receiver count, wire packet-loss counters, the negotiated protocol version, or TCP/RUDP mode. Any version advertised in the source's TXT record is listed above. Drop rate and frame gap are measured by this application.",
                                "avconduit は接続クライアント数、ワイヤ上のパケットロス数、ネゴシエートされたプロトコルバージョン、TCP/RUDP モードを公開していません。ソースの TXT レコードに広告されたバージョンは上に表示されます。ドロップ率とフレーム間隔はこのアプリで実測しています。",
                            ))
                            .small()
                            .weak(),
                        );
                    });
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
                                    p.danger,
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
        if auto_quality_changed {
            if auto_quality_enabled {
                self.adaptive_quality.set_enabled(true);
                self.quality = Quality::Full;
                self.auto_last_dropped = self
                    .stats
                    .video
                    .dropped
                    .saturating_add(self.stats.audio.dropped)
                    .saturating_add(self.stats.preview_dropped);
                self.auto_last_tick = Instant::now();
                if let Some(session) = &self.session {
                    session.request_quality(Quality::Full);
                }
            } else {
                self.adaptive_quality.set_enabled(false);
            }
        } else if let Some(quality) = request_quality {
            self.adaptive_quality.note_manual_quality(quality);
            if let Some(session) = &self.session {
                session.request_quality(quality);
            }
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
    use super::*;

    fn block(channels: u16, samples: &[f32]) -> AudioBlock {
        AudioBlock {
            rate: 48_000,
            channels,
            samples: samples.into(),
            source_format: AudioSampleFormat::F32,
        }
    }

    #[test]
    fn stereo_peak_meters_use_their_own_channels() {
        let (left, right) = audio_peaks(&block(2, &[0.8, -0.2, -0.5, 0.1]));
        assert!((left - 0.8).abs() < 1e-6);
        assert!((right - 0.2).abs() < 1e-6);
    }

    #[test]
    fn mono_peak_is_shown_on_both_meters_and_clamped() {
        let (left, right) = audio_peaks(&block(1, &[0.3, -0.6, 1.5]));
        assert!((left - 1.0).abs() < 1e-6);
        assert_eq!(left, right);
    }

    #[test]
    fn macos_info_plist_declares_local_network() {
        let plist = include_str!("../Info.plist");
        assert!(plist.contains("NSLocalNetworkUsageDescription"));
        assert!(plist.contains("NSBonjourServices"));
        assert!(plist.contains("_ndi._tcp"));
    }
}
