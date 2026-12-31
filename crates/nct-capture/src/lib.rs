//! Screen capture adapter. This release implements Windows Graphics Capture.

use std::fmt;

pub use imp::*;

/// Capture failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureError(pub String);

impl fmt::Display for CaptureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for CaptureError {}

/// Capture target kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetKind {
    Monitor,
    Window,
}

/// One selectable capture target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureTarget {
    pub kind: TargetKind,
    pub index: usize,
    pub name: String,
    pub width: u32,
    pub height: u32,
}

impl CaptureTarget {
    pub fn id(&self) -> String {
        format!(
            "{}:{}",
            match self.kind {
                TargetKind::Monitor => "monitor",
                TargetKind::Window => "window",
            },
            self.index
        )
    }
}

/// Crop in captured pixels, measured from the top-left of the target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CropRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// Capture settings applied when a session starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureConfig {
    pub cursor: bool,
    pub fps: u32,
    pub crop: Option<CropRect>,
    pub scale: Option<(u32, u32)>,
}

impl Default for CaptureConfig {
    fn default() -> Self {
        Self {
            cursor: true,
            fps: 30,
            crop: None,
            scale: None,
        }
    }
}

impl CaptureConfig {
    pub fn is_full_display(&self, target: &CaptureTarget) -> bool {
        target.kind == TargetKind::Monitor && self.crop.is_none()
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    use nct_media::VideoFrame;
    use std::sync::mpsc::Receiver;

    pub fn list_targets() -> Result<Vec<CaptureTarget>, CaptureError> {
        Err(CaptureError(
            "Screen Capture is available on Windows only in this release".into(),
        ))
    }

    pub struct CaptureSession {
        _frames: Receiver<Result<VideoFrame, String>>,
    }

    impl CaptureSession {
        pub fn start(
            _target: &CaptureTarget,
            _config: &CaptureConfig,
        ) -> Result<Self, CaptureError> {
            Err(CaptureError(
                "Screen Capture is available on Windows only in this release".into(),
            ))
        }

        pub fn try_recv(&self) -> Option<Result<VideoFrame, String>> {
            None
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
    use std::time::{Duration, Instant};

    use nct_media::VideoFrame;
    use windows_capture::capture::{CaptureControl, Context, GraphicsCaptureApiHandler};
    use windows_capture::frame::{Frame, FrameBuffer};
    use windows_capture::graphics_capture_api::InternalCaptureControl;
    use windows_capture::monitor::Monitor;
    use windows_capture::settings::{
        ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings,
        MinimumUpdateIntervalSettings, SecondaryWindowSettings, Settings,
    };
    use windows_capture::window::Window;

    type HandlerError = Box<dyn std::error::Error + Send + Sync>;

    /// Enumerate monitors and capturable top-level windows.
    pub fn list_targets() -> Result<Vec<CaptureTarget>, CaptureError> {
        let mut targets = Vec::new();
        let monitors = Monitor::enumerate().map_err(|e| CaptureError(e.to_string()))?;
        for (index, monitor) in monitors.iter().enumerate() {
            let name = monitor
                .name()
                .unwrap_or_else(|_| format!("Monitor {}", index + 1));
            let width = monitor.width().unwrap_or(0);
            let height = monitor.height().unwrap_or(0);
            if width > 0 && height > 0 {
                targets.push(CaptureTarget {
                    kind: TargetKind::Monitor,
                    index,
                    name,
                    width,
                    height,
                });
            }
        }
        let windows = Window::enumerate().map_err(|e| CaptureError(e.to_string()))?;
        for (index, window) in windows.iter().enumerate() {
            let Ok(title) = window.title() else { continue };
            if title.trim().is_empty() {
                continue;
            }
            let width = window.width().unwrap_or(0).max(0) as u32;
            let height = window.height().unwrap_or(0).max(0) as u32;
            if width < 32 || height < 32 {
                continue;
            }
            targets.push(CaptureTarget {
                kind: TargetKind::Window,
                index,
                name: title,
                width,
                height,
            });
        }
        Ok(targets)
    }

    struct Flags {
        tx: SyncSender<Result<VideoFrame, String>>,
        fps: u32,
        crop: Option<CropRect>,
        scale: Option<(u32, u32)>,
    }

    struct Handler {
        flags: Flags,
        last_sent: Option<Instant>,
        scratch: Vec<u8>,
    }

    fn extract(
        buffer: &mut FrameBuffer<'_>,
        flags: &Flags,
        scratch: &mut Vec<u8>,
    ) -> Result<VideoFrame, String> {
        let width = buffer.width();
        let height = buffer.height();
        let raw = buffer.as_nopadding_buffer(scratch);
        let source: &[u8] = raw;
        let stride = width as usize * 4;
        if source.len() < stride * height as usize {
            return Err("capture buffer was smaller than its declared size".into());
        }
        let (x, y, cw, ch) = match flags.crop {
            Some(crop) => {
                if crop.width == 0
                    || crop.height == 0
                    || crop.x + crop.width > width
                    || crop.y + crop.height > height
                {
                    return Err("capture crop is outside the target".into());
                }
                (crop.x, crop.y, crop.width, crop.height)
            }
            None => (0, 0, width, height),
        };
        let (out_width, out_height) = flags.scale.unwrap_or((cw, ch));
        if out_width == 0 || out_height == 0 {
            return Err("capture scale has a zero dimension".into());
        }
        let mut out = Vec::with_capacity(out_width as usize * out_height as usize * 4);
        if out_width == cw && out_height == ch {
            for row in 0..ch {
                let start = (y + row) as usize * stride + x as usize * 4;
                out.extend_from_slice(&source[start..start + cw as usize * 4]);
            }
        } else {
            for oy in 0..out_height {
                let sy = y + (oy as u64 * ch as u64 / out_height as u64) as u32;
                let row_start = sy as usize * stride;
                for ox in 0..out_width {
                    let sx = x + (ox as u64 * cw as u64 / out_width as u64) as u32;
                    let at = row_start + sx as usize * 4;
                    out.extend_from_slice(&source[at..at + 4]);
                }
            }
        }
        Ok(VideoFrame {
            width: out_width,
            height: out_height,
            data: out.into(),
            color: None,
            bit_depth: None,
        })
    }

    impl GraphicsCaptureApiHandler for Handler {
        type Flags = Flags;
        type Error = HandlerError;

        fn new(ctx: Context<Self::Flags>) -> Result<Self, Self::Error> {
            Ok(Self {
                flags: ctx.flags,
                last_sent: None,
                scratch: Vec::new(),
            })
        }

        fn on_frame_arrived(
            &mut self,
            frame: &mut Frame,
            _capture_control: InternalCaptureControl,
        ) -> Result<(), Self::Error> {
            let interval = Duration::from_secs_f64(1.0 / self.flags.fps.max(1) as f64);
            if let Some(last) = self.last_sent
                && last.elapsed() < interval
            {
                return Ok(());
            }
            self.last_sent = Some(Instant::now());
            let mut buffer = frame.buffer()?;
            let result = extract(&mut buffer, &self.flags, &mut self.scratch);
            match self.flags.tx.try_send(result) {
                Ok(()) | Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => {}
            }
            Ok(())
        }

        fn on_closed(&mut self) -> Result<(), Self::Error> {
            let _ = self
                .flags
                .tx
                .try_send(Err("the capture target was closed".into()));
            Ok(())
        }
    }

    /// A running capture session.
    pub struct CaptureSession {
        frames: Receiver<Result<VideoFrame, String>>,
        control: Option<CaptureControl<Handler, HandlerError>>,
    }

    impl CaptureSession {
        pub fn start(target: &CaptureTarget, config: &CaptureConfig) -> Result<Self, CaptureError> {
            let (tx, rx) = mpsc::sync_channel(4);
            let flags = Flags {
                tx,
                fps: config.fps.clamp(1, 120),
                crop: config.crop,
                scale: config.scale,
            };
            let cursor = if config.cursor {
                CursorCaptureSettings::WithCursor
            } else {
                CursorCaptureSettings::WithoutCursor
            };
            let interval = Duration::from_secs_f64(1.0 / config.fps.clamp(1, 120) as f64);
            let control = match target.kind {
                TargetKind::Monitor => {
                    let monitor = Monitor::from_index(target.index + 1)
                        .map_err(|e| CaptureError(e.to_string()))?;
                    Handler::start_free_threaded(Settings::new(
                        monitor,
                        cursor,
                        DrawBorderSettings::WithoutBorder,
                        SecondaryWindowSettings::Default,
                        MinimumUpdateIntervalSettings::Custom(interval),
                        DirtyRegionSettings::Default,
                        ColorFormat::Rgba8,
                        flags,
                    ))
                    .map_err(|e| CaptureError(e.to_string()))?
                }
                TargetKind::Window => {
                    let windows = Window::enumerate().map_err(|e| CaptureError(e.to_string()))?;
                    let window = *windows.get(target.index).ok_or_else(|| {
                        CaptureError("the capture window no longer exists".into())
                    })?;
                    Handler::start_free_threaded(Settings::new(
                        window,
                        cursor,
                        DrawBorderSettings::WithoutBorder,
                        SecondaryWindowSettings::Default,
                        MinimumUpdateIntervalSettings::Custom(interval),
                        DirtyRegionSettings::Default,
                        ColorFormat::Rgba8,
                        flags,
                    ))
                    .map_err(|e| CaptureError(e.to_string()))?
                }
            };
            Ok(Self {
                frames: rx,
                control: Some(control),
            })
        }

        pub fn try_recv(&self) -> Option<Result<VideoFrame, String>> {
            self.frames.try_recv().ok()
        }
    }

    impl Drop for CaptureSession {
        fn drop(&mut self) {
            if let Some(control) = self.control.take() {
                let _ = control.stop();
            }
        }
    }
}
