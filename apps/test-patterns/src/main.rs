//! Test pattern and tone sender.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use eframe::egui;
use nct_core::{Language, LaunchOverrides, ThemePreference, init_logging, tr};
use nct_media::{MediaSender, SessionStats, TallyState};
use nct_patterns::{PatternKind, PatternRenderer, ToneGenerator, ToneSpec};
use nct_ui::tally_lamps;

fn main() -> eframe::Result<()> {
    init_logging();
    let overrides = LaunchOverrides::from_process();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("NCT Test Patterns")
            .with_inner_size([1080.0, 760.0])
            .with_min_inner_size([860.0, 620.0]),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    eframe::run_native(
        "NCT Test Patterns",
        options,
        Box::new(move |cc| {
            nct_ui::setup(&cc.egui_ctx, overrides.theme);
            Ok(Box::new(PatternsApp::new(
                overrides.language,
                overrides.theme,
            )))
        }),
    )
}

#[derive(Default)]
struct Runtime {
    running: bool,
    tally: TallyState,
    stats: SessionStats,
    error: Option<String>,
}

struct PatternsApp {
    language: Language,
    theme: ThemePreference,
    source_name: String,
    resolution: usize,
    fps: u32,
    pattern: PatternKind,
    tone_enabled: bool,
    frequency: f32,
    level_dbfs: f32,
    channels: u16,
    runtime: Arc<Mutex<Runtime>>,
    stop: Option<Arc<AtomicBool>>,
    worker: Option<JoinHandle<()>>,
    preview: Option<egui::TextureHandle>,
    preview_key: Option<(PatternKind, usize)>,
    preview_tick: u64,
    preview_updated: Option<Instant>,
}

const RESOLUTIONS: [(u32, u32); 3] = [(1280, 720), (1920, 1080), (3840, 2160)];

impl PatternsApp {
    fn new(language: Language, theme: ThemePreference) -> Self {
        Self {
            language,
            theme,
            source_name: "NCT Test Patterns".into(),
            resolution: 0,
            fps: 30,
            pattern: PatternKind::ColorBars,
            tone_enabled: true,
            frequency: 1_000.0,
            level_dbfs: -18.0,
            channels: 2,
            runtime: Arc::new(Mutex::new(Runtime::default())),
            stop: None,
            worker: None,
            preview: None,
            preview_key: None,
            preview_tick: 0,
            preview_updated: None,
        }
    }

    fn stop_sender(&mut self) {
        if let Some(stop) = self.stop.take() {
            stop.store(true, Ordering::Release);
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }

    fn start_sender(&mut self) {
        self.stop_sender();
        let (width, height) = RESOLUTIONS[self.resolution];
        let name = self.source_name.trim().to_string();
        if name.is_empty() {
            self.runtime.lock().unwrap().error = Some(
                tr(
                    self.language,
                    "Enter a source name.",
                    "ソース名を入力してください。",
                )
                .into(),
            );
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        let runtime = Arc::clone(&self.runtime);
        let config = RunConfig {
            name,
            width,
            height,
            fps: self.fps,
            pattern: self.pattern,
            tone_enabled: self.tone_enabled,
            tone: ToneSpec {
                rate: 48_000,
                channels: self.channels,
                frequency_hz: self.frequency,
                level_dbfs: self.level_dbfs,
            },
        };
        let stop_thread = Arc::clone(&stop);
        {
            let mut state = runtime.lock().unwrap();
            state.running = true;
            state.error = None;
            state.tally = TallyState::default();
            state.stats = SessionStats::default();
        }
        let join = thread::Builder::new()
            .name("nct-test-patterns-sender".into())
            .spawn(move || run_sender(config, stop_thread, runtime))
            .ok();
        self.stop = Some(stop);
        self.worker = join;
    }

    fn update_preview(&mut self, ctx: &egui::Context) {
        let key = (self.pattern, self.resolution);
        let due = self
            .preview_updated
            .is_none_or(|at| at.elapsed() > Duration::from_millis(120));
        if self.preview.is_some() && self.preview_key == Some(key) && !due {
            return;
        }
        if self.pattern == PatternKind::MovingBox {
            self.preview_tick = self.preview_tick.wrapping_add(4);
        }
        let renderer = PatternRenderer::new(480, 270);
        let data = renderer.render(self.pattern, self.preview_tick);
        let image = egui::ColorImage::from_rgba_unmultiplied([480, 270], &data);
        match &mut self.preview {
            Some(texture) if self.preview_key == Some(key) => {
                texture.set(image, egui::TextureOptions::LINEAR);
            }
            _ => {
                self.preview =
                    Some(ctx.load_texture("pattern-preview", image, egui::TextureOptions::LINEAR));
            }
        }
        self.preview_key = Some(key);
        self.preview_updated = Some(Instant::now());
    }
}

impl Drop for PatternsApp {
    fn drop(&mut self) {
        self.stop_sender();
    }
}

#[derive(Clone)]
struct RunConfig {
    name: String,
    width: u32,
    height: u32,
    fps: u32,
    pattern: PatternKind,
    tone_enabled: bool,
    tone: ToneSpec,
}

fn run_sender(config: RunConfig, stop: Arc<AtomicBool>, runtime: Arc<Mutex<Runtime>>) {
    let sender = match MediaSender::create(&config.name, config.tone_enabled, false) {
        Ok(sender) => sender,
        Err(error) => {
            let mut state = runtime.lock().unwrap();
            state.running = false;
            state.error = Some(error.to_string());
            return;
        }
    };
    let renderer = PatternRenderer::new(config.width, config.height);
    let mut tone = ToneGenerator::new(config.tone);
    let period = Duration::from_secs_f64(1.0 / config.fps.max(1) as f64);
    let audio_frames = (config.tone.rate as f64 / config.fps.max(1) as f64).round() as usize;
    let mut next = Instant::now();
    let mut tick = 0u64;
    let mut last_status = Instant::now();
    while !stop.load(Ordering::Acquire) {
        let now = Instant::now();
        if now < next {
            let wait = (next - now).min(Duration::from_millis(10));
            thread::sleep(wait);
            continue;
        }
        let frame = renderer.render(config.pattern, tick);
        let video = nct_media::VideoFrame {
            width: config.width,
            height: config.height,
            data: frame,
            color: None,
            bit_depth: None,
        };
        let _ = sender.send_video(&video);
        if config.tone_enabled {
            let samples = tone.next_block(audio_frames);
            let _ = sender.send_audio_i16(config.tone.rate, config.tone.channels, &samples);
        }
        tick = tick.wrapping_add(1);
        next += period;
        if Instant::now() > next + period * 3 {
            // Never burst stale frames after a stall.
            next = Instant::now() + period;
        }
        if last_status.elapsed() >= Duration::from_millis(250) {
            last_status = Instant::now();
            let mut state = runtime.lock().unwrap();
            state.stats = sender.statistics();
            state.tally = sender.tally_state();
        }
    }
    sender.close();
    let mut state = runtime.lock().unwrap();
    state.running = false;
    state.stats = sender.statistics();
    state.tally = TallyState::default();
}

impl eframe::App for PatternsApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        ctx.request_repaint_after(Duration::from_millis(50));
        self.update_preview(&ctx);
        let runtime = self.runtime.lock().unwrap();
        let running = runtime.running;
        let tally = runtime.tally;
        let stats = runtime.stats;
        let error = runtime.error.clone();
        drop(runtime);

        egui::Panel::top("header").show(ui, |ui| {
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.heading("NDI Community Tools");
                ui.label(egui::RichText::new("Test Patterns").weak());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let label = if running {
                        tr(self.language, "Stop sending", "送出を停止")
                    } else {
                        tr(self.language, "Start sending", "送出を開始")
                    };
                    let button =
                        egui::Button::new(egui::RichText::new(label).strong()).fill(if running {
                            egui::Color32::from_rgb(172, 54, 54)
                        } else {
                            egui::Color32::from_rgb(38, 128, 92)
                        });
                    if ui.add_enabled(true, button).clicked() {
                        if running {
                            if let Some(stop) = &self.stop {
                                stop.store(true, Ordering::Release);
                            }
                        } else {
                            self.start_sender();
                        }
                    }
                });
            });
            ui.add_space(8.0);
        });

        egui::Panel::left("settings")
            .resizable(false)
            .exact_size(340.0)
            .show(ui, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new(tr(self.language, "SOURCE", "ソース"))
                            .small()
                            .strong(),
                    );
                    ui.add_enabled(
                        !running,
                        egui::TextEdit::singleline(&mut self.source_name).hint_text(tr(
                            self.language,
                            "Source name",
                            "ソース名",
                        )),
                    );
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new(tr(self.language, "VIDEO", "映像"))
                            .small()
                            .strong(),
                    );
                    egui::Grid::new("video-settings")
                        .num_columns(2)
                        .spacing([12.0, 8.0])
                        .show(ui, |ui| {
                            ui.label(tr(self.language, "Resolution", "解像度"));
                            egui::ComboBox::from_id_salt("resolution")
                                .selected_text(format!(
                                    "{} × {}",
                                    RESOLUTIONS[self.resolution].0, RESOLUTIONS[self.resolution].1
                                ))
                                .show_ui(ui, |ui| {
                                    for (index, (w, h)) in RESOLUTIONS.iter().enumerate() {
                                        ui.selectable_value(
                                            &mut self.resolution,
                                            index,
                                            format!("{w} × {h}"),
                                        );
                                    }
                                });
                            ui.end_row();
                            ui.label(tr(self.language, "Frame rate", "フレームレート"));
                            egui::ComboBox::from_id_salt("fps")
                                .selected_text(format!("{} fps", self.fps))
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(&mut self.fps, 30, "30 fps");
                                    ui.selectable_value(&mut self.fps, 60, "60 fps");
                                });
                            ui.end_row();
                            ui.label(tr(self.language, "Pattern", "パターン"));
                            egui::ComboBox::from_id_salt("pattern")
                                .selected_text(self.pattern.label())
                                .show_ui(ui, |ui| {
                                    for kind in PatternKind::ALL {
                                        ui.selectable_value(&mut self.pattern, kind, kind.label());
                                    }
                                });
                            ui.end_row();
                        });
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new(tr(self.language, "AUDIO", "音声"))
                            .small()
                            .strong(),
                    );
                    ui.checkbox(&mut self.tone_enabled, tr(self.language, "Tone", "トーン"));
                    ui.add_enabled_ui(self.tone_enabled, |ui| {
                        egui::Grid::new("audio-settings")
                            .num_columns(2)
                            .spacing([12.0, 8.0])
                            .show(ui, |ui| {
                                ui.label(tr(self.language, "Frequency", "周波数"));
                                ui.add(
                                    egui::Slider::new(&mut self.frequency, 100.0..=8_000.0)
                                        .suffix(" Hz")
                                        .logarithmic(true),
                                );
                                ui.end_row();
                                ui.label(tr(self.language, "Level", "レベル"));
                                ui.add(
                                    egui::Slider::new(&mut self.level_dbfs, -48.0..=-3.0)
                                        .suffix(" dBFS"),
                                );
                                ui.end_row();
                                ui.label(tr(self.language, "Channels", "チャンネル"));
                                egui::ComboBox::from_id_salt("channels")
                                    .selected_text(format!("{} ch", self.channels))
                                    .show_ui(ui, |ui| {
                                        ui.selectable_value(&mut self.channels, 1, "Mono");
                                        ui.selectable_value(&mut self.channels, 2, "Stereo");
                                    });
                                ui.end_row();
                            });
                    });
                    ui.add_space(12.0);
                    ui.label(
                        egui::RichText::new(tr(
                            self.language,
                            "Settings apply the next time sending starts.",
                            "変更は次回の送出から反映されます。",
                        ))
                        .weak()
                        .small(),
                    );
                });
            });

        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                if let Some(error) = &error {
                    ui.add_space(8.0);
                    ui.colored_label(
                        egui::Color32::from_rgb(236, 120, 120),
                        format!("{}: {error}", tr(self.language, "Error", "エラー")),
                    );
                }
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(tr(self.language, "AGGREGATED TALLY", "集約タリー"))
                        .small()
                        .strong(),
                );
                tally_lamps(ui, self.language, tally.program, tally.preview, false);
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(tr(
                        self.language,
                        "Program and preview are combined across every connected receiver.",
                        "接続中の全レシーバーの番組・プレビュー状態を集約しています。",
                    ))
                    .weak(),
                );
                ui.separator();
                ui.label(
                    egui::RichText::new(tr(self.language, "PREVIEW", "プレビュー"))
                        .small()
                        .strong(),
                );
                if let Some(texture) = &self.preview {
                    let width = ui.available_width().min(760.0);
                    ui.add(
                        egui::Image::new((texture.id(), egui::vec2(width, width * 9.0 / 16.0)))
                            .corner_radius(8),
                    );
                }
                ui.add_space(10.0);
                ui.horizontal_wrapped(|ui| {
                    let status = if running {
                        tr(self.language, "Sending", "送出中")
                    } else {
                        tr(self.language, "Stopped", "停止中")
                    };
                    ui.label(egui::RichText::new(status).strong());
                    if running {
                        ui.separator();
                        ui.label(format!(
                            "{} {:.2} Mbps",
                            tr(self.language, "Video", "映像"),
                            stats.video.bitrate_bps.unwrap_or(0) as f64 / 1_000_000.0
                        ));
                        ui.label(format!(
                            "{} {}",
                            tr(self.language, "Frames", "フレーム"),
                            stats.video.frames
                        ));
                        ui.label(format!(
                            "{} {}",
                            tr(self.language, "Reconnects", "再接続回数"),
                            stats.reconnects
                        ));
                    }
                });
                if !running {
                    ui.add_space(6.0);
                    ui.label(
                        egui::RichText::new(tr(
                            self.language,
                            "Start sending to publish this source on the LAN.",
                            "送出を開始すると、このソースが LAN に公開されます。",
                        ))
                        .weak(),
                    );
                }
                let _ = self.theme;
            });
        });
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
