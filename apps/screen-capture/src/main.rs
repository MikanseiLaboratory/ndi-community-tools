//! Windows screen capture source with optional remote input.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(not(windows))]
fn main() {
    eprintln!("NDI Community Tools Screen Capture is available on Windows only in this release.");
}

#[cfg(windows)]
fn main() -> eframe::Result<()> {
    windows_app::run()
}

#[cfg(windows)]
mod windows_app {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::thread::{self, JoinHandle};
    use std::time::{Duration, Instant};

    use eframe::egui;
    use nct_capture::{
        CaptureConfig, CaptureSession, CaptureTarget, CropRect, TargetKind, list_targets,
    };
    use nct_core::{Language, LaunchOverrides, ThemePreference, init_logging, tr};
    use nct_input::Injector;
    use nct_media::{MediaSender, SessionStats, TallyState, VideoFrame};
    use nct_ui::tally_lamps;

    pub fn run() -> eframe::Result<()> {
        init_logging();
        let overrides = LaunchOverrides::from_process();
        let options = eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_title("NCT Screen Capture")
                .with_inner_size([1120.0, 780.0])
                .with_min_inner_size([900.0, 620.0]),
            renderer: eframe::Renderer::Wgpu,
            ..Default::default()
        };
        eframe::run_native(
            "NCT Screen Capture",
            options,
            Box::new(move |cc| {
                nct_ui::setup(&cc.egui_ctx, overrides.theme);
                Ok(Box::new(CaptureApp::new(
                    overrides.language,
                    overrides.theme,
                )))
            }),
        )
    }

    #[derive(Default)]
    struct Runtime {
        running: bool,
        stats: SessionStats,
        tally: TallyState,
        error: Option<String>,
        preview: Option<VideoFrame>,
        preview_seq: u64,
        input_active: bool,
    }

    struct CaptureApp {
        language: Language,
        theme: ThemePreference,
        targets: Vec<CaptureTarget>,
        target_index: usize,
        list_error: Option<String>,
        source_name: String,
        cursor: bool,
        fps: u32,
        crop_enabled: bool,
        crop: [u32; 4],
        scale_enabled: bool,
        scale: [u32; 2],
        allow_remote: bool,
        injector_available: bool,
        injector_reason: Option<String>,
        runtime: Arc<Mutex<Runtime>>,
        stop: Option<Arc<AtomicBool>>,
        worker: Option<JoinHandle<()>>,
        preview: Option<egui::TextureHandle>,
        preview_seq: u64,
        preview_size: Option<(u32, u32)>,
    }

    impl CaptureApp {
        fn new(language: Language, theme: ThemePreference) -> Self {
            let (targets, list_error) = match list_targets() {
                Ok(targets) => (targets, None),
                Err(error) => (Vec::new(), Some(error.to_string())),
            };
            let injector = Injector::new();
            Self {
                language,
                theme,
                targets,
                target_index: 0,
                list_error,
                source_name: "NCT Screen Capture".into(),
                cursor: true,
                fps: 30,
                crop_enabled: false,
                crop: [0, 0, 1280, 720],
                scale_enabled: false,
                scale: [1280, 720],
                allow_remote: false,
                injector_available: injector.is_available(),
                injector_reason: injector.unavailable_reason().map(str::to_string),
                runtime: Arc::new(Mutex::new(Runtime::default())),
                stop: None,
                worker: None,
                preview: None,
                preview_seq: 0,
                preview_size: None,
            }
        }

        fn refresh_targets(&mut self) {
            match list_targets() {
                Ok(targets) => {
                    self.targets = targets;
                    self.list_error = None;
                    self.target_index = self.target_index.min(self.targets.len().saturating_sub(1));
                }
                Err(error) => self.list_error = Some(error.to_string()),
            }
        }

        fn stop(&mut self) {
            if let Some(stop) = self.stop.take() {
                stop.store(true, Ordering::Release);
            }
            if let Some(worker) = self.worker.take() {
                let _ = worker.join();
            }
            self.allow_remote = false;
        }

        fn start(&mut self) {
            self.stop();
            let Some(target) = self.targets.get(self.target_index).cloned() else {
                self.runtime.lock().unwrap().error = Some(
                    tr(
                        self.language,
                        "Select a capture target.",
                        "キャプチャ対象を選択してください。",
                    )
                    .into(),
                );
                return;
            };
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
            let crop = self.crop_enabled.then_some(CropRect {
                x: self.crop[0],
                y: self.crop[1],
                width: self.crop[2],
                height: self.crop[3],
            });
            let scale = self.scale_enabled.then_some((self.scale[0], self.scale[1]));
            let config = CaptureConfig {
                cursor: self.cursor,
                fps: self.fps,
                crop,
                scale,
            };
            let allow_remote = self.allow_remote;
            if allow_remote {
                if !config.is_full_display(&target) {
                    self.runtime.lock().unwrap().error = Some(
                        tr(
                            self.language,
                            "Remote input is offered only when capturing a full monitor.",
                            "リモート入力はモニター全体のキャプチャでのみ利用できます。",
                        )
                        .into(),
                    );
                    return;
                }
                if !self.injector_available {
                    self.runtime.lock().unwrap().error = Some(
                        self.injector_reason
                            .clone()
                            .unwrap_or_else(|| "input injection unavailable".into()),
                    );
                    return;
                }
            }
            let stop = Arc::new(AtomicBool::new(false));
            let stop_thread = Arc::clone(&stop);
            let runtime = Arc::clone(&self.runtime);
            {
                let mut state = runtime.lock().unwrap();
                *state = Runtime {
                    running: true,
                    ..Runtime::default()
                };
            }
            let join = thread::Builder::new()
                .name("nct-screen-capture-sender".into())
                .spawn(move || run_sender(name, target, config, allow_remote, stop_thread, runtime))
                .ok();
            self.stop = Some(stop);
            self.worker = join;
        }

        fn update_preview(&mut self, ctx: &egui::Context) {
            let runtime = self.runtime.lock().unwrap();
            if runtime.preview_seq == self.preview_seq {
                return;
            }
            let Some(frame) = runtime.preview.clone() else {
                return;
            };
            let seq = runtime.preview_seq;
            drop(runtime);
            let image = egui::ColorImage::from_rgba_unmultiplied(
                [frame.width as usize, frame.height as usize],
                &frame.data,
            );
            match &mut self.preview {
                Some(texture) if self.preview_size == Some((frame.width, frame.height)) => {
                    texture.set(image, egui::TextureOptions::LINEAR);
                }
                _ => {
                    self.preview = Some(ctx.load_texture(
                        "capture-preview",
                        image,
                        egui::TextureOptions::LINEAR,
                    ));
                }
            }
            self.preview_size = Some((frame.width, frame.height));
            self.preview_seq = seq;
        }
    }

    impl Drop for CaptureApp {
        fn drop(&mut self) {
            self.stop();
        }
    }

    fn run_sender(
        name: String,
        target: CaptureTarget,
        config: CaptureConfig,
        allow_remote: bool,
        stop: Arc<AtomicBool>,
        runtime: Arc<Mutex<Runtime>>,
    ) {
        let capture = match CaptureSession::start(&target, &config) {
            Ok(capture) => capture,
            Err(error) => {
                let mut state = runtime.lock().unwrap();
                state.running = false;
                state.error = Some(error.to_string());
                return;
            }
        };
        let sender = match MediaSender::create(&name, false, allow_remote) {
            Ok(sender) => sender,
            Err(error) => {
                let mut state = runtime.lock().unwrap();
                state.running = false;
                state.error = Some(error.to_string());
                return;
            }
        };
        let mut injector = if allow_remote {
            let injector = Injector::new();
            if !injector.is_available() {
                let mut state = runtime.lock().unwrap();
                state.running = false;
                state.error = injector.unavailable_reason().map(str::to_string);
                sender.close();
                return;
            }
            Some(injector)
        } else {
            None
        };
        let mut last_status = Instant::now();
        let mut last_preview = Instant::now();
        let mut error: Option<String> = None;
        while !stop.load(Ordering::Acquire) {
            let mut received_frame = false;
            while let Some(result) = capture.try_recv() {
                match result {
                    Ok(frame) => {
                        received_frame = true;
                        if last_preview.elapsed() >= Duration::from_millis(120) {
                            last_preview = Instant::now();
                            let mut state = runtime.lock().unwrap();
                            state.preview = Some(frame.clone());
                            state.preview_seq = state.preview_seq.wrapping_add(1);
                        }
                        if let Err(nct_media::MediaError::Backpressure) = sender.send_video(&frame)
                        {
                            // The bounded queue refused this frame; try the next one.
                        }
                    }
                    Err(message) => {
                        error = Some(message);
                        break;
                    }
                }
            }
            if error.is_some() {
                break;
            }
            if let Some(injector) = injector.as_mut() {
                while let Some(event) = sender.recv_kvm(Duration::from_millis(1)) {
                    if let Err(inject_error) = injector.inject(event) {
                        error = Some(inject_error.to_string());
                        break;
                    }
                }
                if error.is_some() {
                    break;
                }
            } else {
                thread::sleep(if received_frame {
                    Duration::from_millis(1)
                } else {
                    Duration::from_millis(5)
                });
            }
            if last_status.elapsed() >= Duration::from_millis(250) {
                last_status = Instant::now();
                let mut state = runtime.lock().unwrap();
                state.stats = sender.statistics();
                state.tally = sender.tally_state();
                state.input_active = injector.is_some();
            }
        }
        if let Some(injector) = injector.as_mut() {
            injector.release_all();
        }
        sender.close();
        drop(capture);
        let mut state = runtime.lock().unwrap();
        state.running = false;
        state.stats = sender.statistics();
        state.tally = TallyState::default();
        if let Some(error) = error {
            state.error = Some(error);
        }
    }

    impl eframe::App for CaptureApp {
        fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
            let ctx = ui.ctx().clone();
            ctx.request_repaint_after(Duration::from_millis(33));
            self.update_preview(&ctx);
            let runtime = self.runtime.lock().unwrap();
            let running = runtime.running;
            let stats = runtime.stats;
            let tally = runtime.tally;
            let error = runtime.error.clone();
            let input_active = runtime.input_active;
            drop(runtime);

            egui::Panel::top("header").show(ui, |ui| {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.heading("NDI Community Tools");
                    ui.label(egui::RichText::new("Screen Capture").weak());
                    ui.separator();
                    ui.label(egui::RichText::new(tr(self.language, "Windows", "Windows")).weak());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let label = if running {
                            tr(self.language, "Stop sending", "送出を停止")
                        } else {
                            tr(self.language, "Start sending", "送出を開始")
                        };
                        let button = egui::Button::new(egui::RichText::new(label).strong()).fill(
                            if running {
                                egui::Color32::from_rgb(172, 54, 54)
                            } else {
                                egui::Color32::from_rgb(38, 128, 92)
                            },
                        );
                        if ui.add(button).clicked() {
                            if running {
                                if let Some(stop) = &self.stop {
                                    stop.store(true, Ordering::Release);
                                }
                                self.allow_remote = false;
                            } else {
                                self.start();
                            }
                        }
                    });
                });
                ui.add_space(8.0);
            });

            egui::Panel::left("capture-settings")
                .resizable(false)
                .exact_size(360.0)
                .show(ui, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        ui.add_space(8.0);
                        ui.label(egui::RichText::new(tr(self.language, "CAPTURE TARGET", "キャプチャ対象")).small().strong());
                        ui.horizontal(|ui| {
                            let selected = self
                                .targets
                                .get(self.target_index)
                                .map(|target| {
                                    format!(
                                        "{}  {}×{}",
                                        target.name, target.width, target.height
                                    )
                                })
                                .unwrap_or_else(|| tr(self.language, "No targets", "対象がありません").into());
                            egui::ComboBox::from_id_salt("target")
                                .width(270.0)
                                .selected_text(selected)
                                .show_ui(ui, |ui| {
                                    egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                                        for (index, target) in self.targets.iter().enumerate() {
                                            let prefix = match target.kind {
                                                TargetKind::Monitor => tr(self.language, "Monitor", "モニター"),
                                                TargetKind::Window => tr(self.language, "Window", "ウィンドウ"),
                                            };
                                            ui.selectable_value(
                                                &mut self.target_index,
                                                index,
                                                format!("{prefix}: {} ({}×{})", target.name, target.width, target.height),
                                            );
                                        }
                                    });
                                });
                            if ui.small_button(tr(self.language, "Refresh", "更新")).clicked() {
                                self.refresh_targets();
                            }
                        });
                        if let Some(error) = &self.list_error {
                            ui.colored_label(egui::Color32::from_rgb(235, 150, 100), error);
                        }
                        ui.add_space(8.0);
                        ui.label(egui::RichText::new(tr(self.language, "SOURCE", "ソース")).small().strong());
                        ui.add_enabled(
                            !running,
                            egui::TextEdit::singleline(&mut self.source_name),
                        );
                        ui.add_space(8.0);
                        ui.label(egui::RichText::new(tr(self.language, "VIDEO", "映像")).small().strong());
                        ui.checkbox(&mut self.cursor, tr(self.language, "Show cursor", "カーソルを表示"));
                        ui.horizontal(|ui| {
                            ui.label(tr(self.language, "Frame rate", "フレームレート"));
                            egui::ComboBox::from_id_salt("capture-fps")
                                .selected_text(format!("{} fps", self.fps))
                                .show_ui(ui, |ui| {
                                    for fps in [15, 30, 60] {
                                        ui.selectable_value(&mut self.fps, fps, format!("{fps} fps"));
                                    }
                                });
                        });
                        ui.checkbox(&mut self.crop_enabled, tr(self.language, "Crop region", "領域を切り抜く"));
                        ui.add_enabled_ui(self.crop_enabled, |ui| {
                            ui.horizontal(|ui| {
                                ui.label("X");
                                ui.add(egui::DragValue::new(&mut self.crop[0]).range(0..=16_384));
                                ui.label("Y");
                                ui.add(egui::DragValue::new(&mut self.crop[1]).range(0..=16_384));
                            });
                            ui.horizontal(|ui| {
                                ui.label("W");
                                ui.add(egui::DragValue::new(&mut self.crop[2]).range(1..=16_384));
                                ui.label("H");
                                ui.add(egui::DragValue::new(&mut self.crop[3]).range(1..=16_384));
                            });
                        });
                        ui.checkbox(&mut self.scale_enabled, tr(self.language, "Scale output", "出力を拡大・縮小"));
                        ui.add_enabled_ui(self.scale_enabled, |ui| {
                            ui.horizontal(|ui| {
                                ui.label("W");
                                ui.add(egui::DragValue::new(&mut self.scale[0]).range(1..=7_680));
                                ui.label("H");
                                ui.add(egui::DragValue::new(&mut self.scale[1]).range(1..=4_320));
                            });
                        });
                        ui.separator();
                        ui.label(egui::RichText::new(tr(self.language, "REMOTE INPUT (KVM)", "リモート入力（KVM）")).small().strong());
                        let full_display = self
                            .targets
                            .get(self.target_index)
                            .is_some_and(|target| {
                                target.kind == TargetKind::Monitor && !self.crop_enabled
                            });
                        ui.add_enabled_ui(!running && self.injector_available && full_display, |ui| {
                            ui.checkbox(&mut self.allow_remote, tr(self.language, "Allow remote control", "リモート操作を許可"));
                        });
                        if !full_display {
                            ui.label(egui::RichText::new(tr(self.language,
                                "Available only for a full monitor capture.",
                                "モニター全体のキャプチャでのみ利用できます。",
                            )).weak().small());
                        }
                        if !self.injector_available {
                            ui.label(egui::RichText::new(
                                self.injector_reason.clone().unwrap_or_default(),
                            ).weak().small());
                        }
                        ui.label(egui::RichText::new(tr(self.language,
                            "Off by default and reset for each session. Injected with Windows SendInput; elevated windows may refuse input.",
                            "既定はオフ。セッションごとにリセットされ、Windows の SendInput で入力します。管理者権限のウィンドウには入力できない場合があります。",
                        )).small().weak());
                        if input_active {
                            ui.colored_label(egui::Color32::from_rgb(240, 170, 70), tr(self.language, "Remote input is active", "リモート入力中"));
                        }
                        ui.label(egui::RichText::new(tr(self.language,
                            "ASCII keys and two pointer buttons only. No wheel, modifiers, arrows, F-keys or IME.",
                            "対応: マウスポインター、マウスの2ボタン、ASCII キー。ホイール、修飾キー、矢印、F キー、IME は未対応。",
                        )).small().weak());
                    });
                });

            egui::CentralPanel::default().show(ui, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    if let Some(error) = &error {
                        ui.colored_label(
                            egui::Color32::from_rgb(240, 130, 120),
                            format!("{}: {error}", tr(self.language, "Error", "エラー")),
                        );
                    }
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new(tr(self.language, "AGGREGATED TALLY", "集約タリー"))
                            .small()
                            .strong(),
                    );
                    tally_lamps(ui, self.language, tally.program, tally.preview, true);
                    ui.separator();
                    ui.label(
                        egui::RichText::new(tr(
                            self.language,
                            "CAPTURE PREVIEW",
                            "キャプチャプレビュー",
                        ))
                        .small()
                        .strong(),
                    );
                    if let Some(texture) = &self.preview {
                        let width = ui.available_width().min(700.0);
                        let aspect = self
                            .preview_size
                            .map(|(w, h)| w as f32 / h.max(1) as f32)
                            .unwrap_or(16.0 / 9.0);
                        ui.add(
                            egui::Image::new((texture.id(), egui::vec2(width, width / aspect)))
                                .corner_radius(8),
                        );
                    } else {
                        ui.add_space(30.0);
                        ui.label(
                            egui::RichText::new(tr(
                                self.language,
                                "Start sending to see captured frames here.",
                                "送出を開始すると、キャプチャ映像がここに表示されます。",
                            ))
                            .weak(),
                        );
                    }
                    ui.add_space(10.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            egui::RichText::new(if running {
                                tr(self.language, "Sending", "送出中")
                            } else {
                                tr(self.language, "Stopped", "停止中")
                            })
                            .strong(),
                        );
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
                        }
                    });
                    let _ = self.theme;
                });
            });
        }
    }
}
