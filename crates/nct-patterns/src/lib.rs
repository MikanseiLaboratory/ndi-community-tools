//! Deterministic test patterns and audio tones.

use std::f64::consts::TAU;
use std::sync::Arc;

/// Available picture patterns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PatternKind {
    ColorBars,
    Grid,
    MovingBox,
    GrayRamp,
}

impl PatternKind {
    pub const ALL: [PatternKind; 4] = [
        PatternKind::ColorBars,
        PatternKind::Grid,
        PatternKind::MovingBox,
        PatternKind::GrayRamp,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::ColorBars => "Color bars",
            Self::Grid => "Grid",
            Self::MovingBox => "Moving box",
            Self::GrayRamp => "Gray ramp",
        }
    }
}

/// Pre-rendered RGBA8 patterns at one geometry.
pub struct PatternRenderer {
    width: u32,
    height: u32,
    color_bars: Arc<[u8]>,
    grid: Arc<[u8]>,
    gray_ramp: Arc<[u8]>,
}

impl PatternRenderer {
    pub fn new(width: u32, height: u32) -> Self {
        let width = width.max(2);
        let height = height.max(2);
        Self {
            width,
            height,
            color_bars: build_color_bars(width, height).into(),
            grid: build_grid(width, height).into(),
            gray_ramp: build_gray_ramp(width, height).into(),
        }
    }

    pub const fn width(&self) -> u32 {
        self.width
    }

    pub const fn height(&self) -> u32 {
        self.height
    }

    /// Render one frame. Static patterns reuse their cached allocation.
    pub fn render(&self, kind: PatternKind, tick: u64) -> Arc<[u8]> {
        match kind {
            PatternKind::ColorBars => self.color_bars.clone(),
            PatternKind::Grid => self.grid.clone(),
            PatternKind::GrayRamp => self.gray_ramp.clone(),
            PatternKind::MovingBox => {
                let mut pixels = self.grid.to_vec();
                let box_size = (self.width.min(self.height) / 10).max(12) as i64;
                let travel_x = (self.width as i64 - box_size).max(1);
                let travel_y = (self.height as i64 - box_size).max(1);
                let period = 180u64;
                let phase = (tick % period) as i64;
                let x = (phase * travel_x / (period as i64 - 1)).clamp(0, travel_x);
                let y = (((period - 1 - (tick % period)) as i64) * travel_y / (period as i64 - 1))
                    .clamp(0, travel_y);
                for py in y..(y + box_size).min(self.height as i64) {
                    let row = py as usize * self.width as usize * 4;
                    for px in x..(x + box_size).min(self.width as i64) {
                        let offset = row + px as usize * 4;
                        pixels[offset] = 255;
                        pixels[offset + 1] = 190;
                        pixels[offset + 2] = 32;
                        pixels[offset + 3] = 255;
                    }
                }
                pixels.into()
            }
        }
    }
}

fn put(pixels: &mut [u8], width: u32, x: u32, y: u32, rgb: [u8; 3]) {
    let offset = (y as usize * width as usize + x as usize) * 4;
    pixels[offset] = rgb[0];
    pixels[offset + 1] = rgb[1];
    pixels[offset + 2] = rgb[2];
    pixels[offset + 3] = 255;
}

fn build_color_bars(width: u32, height: u32) -> Vec<u8> {
    let bars: [[u8; 3]; 7] = [
        [235, 235, 235],
        [235, 235, 16],
        [16, 235, 235],
        [16, 235, 16],
        [235, 16, 235],
        [235, 16, 16],
        [16, 16, 235],
    ];
    let mut pixels = vec![0u8; (width * height * 4) as usize];
    let main_height = (height as f32 * 0.72) as u32;
    for y in 0..height {
        for x in 0..width {
            let color = if y < main_height {
                bars[(x as usize * bars.len() / width as usize).min(bars.len() - 1)]
            } else if y < main_height + (height - main_height) / 2 {
                let ramp = (x as f32 / width as f32 * 255.0) as u8;
                [ramp, ramp, ramp]
            } else {
                let ramp = 255 - (x as f32 / width as f32 * 255.0) as u8;
                [ramp, ramp, ramp]
            };
            put(&mut pixels, width, x, y, color);
        }
    }
    pixels
}

fn build_grid(width: u32, height: u32) -> Vec<u8> {
    let mut pixels = vec![0u8; (width * height * 4) as usize];
    let cell = (width.min(height) / 12).max(16);
    for y in 0..height {
        for x in 0..width {
            let line = x % cell < 2 || y % cell < 2 || x == 0 || y == 0;
            let color = if line {
                [210, 220, 232]
            } else if (x / cell + y / cell).is_multiple_of(2) {
                [22, 28, 38]
            } else {
                [34, 43, 56]
            };
            put(&mut pixels, width, x, y, color);
        }
    }
    pixels
}

fn build_gray_ramp(width: u32, height: u32) -> Vec<u8> {
    let mut pixels = vec![0u8; (width * height * 4) as usize];
    for y in 0..height {
        for x in 0..width {
            let value = (x as f32 / (width - 1) as f32 * 255.0) as u8;
            put(&mut pixels, width, x, y, [value, value, value]);
        }
    }
    pixels
}

/// Tone settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ToneSpec {
    pub rate: u32,
    pub channels: u16,
    pub frequency_hz: f32,
    pub level_dbfs: f32,
}

impl Default for ToneSpec {
    fn default() -> Self {
        Self {
            rate: 48_000,
            channels: 2,
            frequency_hz: 1_000.0,
            level_dbfs: -18.0,
        }
    }
}

/// Continuous sine tone generator with deterministic phase.
pub struct ToneGenerator {
    spec: ToneSpec,
    phase: f64,
}

impl ToneGenerator {
    pub fn new(spec: ToneSpec) -> Self {
        Self { spec, phase: 0.0 }
    }

    pub fn next_block(&mut self, frames: usize) -> Vec<i16> {
        let amplitude =
            10f64.powf(self.spec.level_dbfs.clamp(-60.0, 0.0) as f64 / 20.0) * i16::MAX as f64;
        let step = TAU * self.spec.frequency_hz.max(1.0) as f64 / self.spec.rate.max(1) as f64;
        let channels = self.spec.channels.max(1) as usize;
        let mut samples = Vec::with_capacity(frames * channels);
        for _ in 0..frames {
            let value = (self.phase.sin() * amplitude)
                .round()
                .clamp(i16::MIN as f64, i16::MAX as f64) as i16;
            for _ in 0..channels {
                samples.push(value);
            }
            self.phase = (self.phase + step) % TAU;
        }
        samples
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_are_rgba_and_deterministic() {
        let renderer = PatternRenderer::new(320, 180);
        for kind in PatternKind::ALL {
            let frame = renderer.render(kind, 7);
            assert_eq!(frame.len(), 320 * 180 * 4);
            assert_eq!(&frame[..], &renderer.render(kind, 7)[..]);
            assert!(frame.chunks_exact(4).all(|p| p[3] == 255));
        }
        assert_ne!(
            &renderer.render(PatternKind::MovingBox, 0)[..],
            &renderer.render(PatternKind::MovingBox, 50)[..]
        );
    }

    #[test]
    fn tone_has_expected_rms_and_channel_count() {
        let spec = ToneSpec {
            rate: 48_000,
            channels: 2,
            frequency_hz: 1_000.0,
            level_dbfs: -18.0,
        };
        let mut tone = ToneGenerator::new(spec);
        let samples = tone.next_block(4_800);
        assert_eq!(samples.len(), 9_600);
        assert!(samples.chunks_exact(2).all(|pair| pair[0] == pair[1]));
        let rms = (samples.iter().map(|&s| (s as f64).powi(2)).sum::<f64>() / samples.len() as f64)
            .sqrt();
        let expected = 10f64.powf(-18.0 / 20.0) * 32_767.0 / 2f64.sqrt();
        assert!(
            (rms - expected).abs() / expected < 0.02,
            "rms {rms} vs {expected}"
        );
    }
}
