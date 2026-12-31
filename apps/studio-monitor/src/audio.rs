//! Small cpal playback bridge: source PCM is resampled into a bounded ring and
//! played on the selected output device. Video never waits for audio.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Sender};
use std::thread;
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, StreamConfig};
use nct_media::AudioBlock;
use parking_lot::Mutex;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AudioStatus {
    Starting,
    Ready { device: String },
    Unavailable(String),
}

struct Geometry {
    rate: u32,
    channels: usize,
}

struct Shared {
    ring: Mutex<VecDeque<f32>>,
    geometry: Mutex<Geometry>,
    volume: AtomicU32,
    muted: AtomicBool,
    status: Mutex<AudioStatus>,
}

enum Command {
    Shutdown,
}

/// List output devices, with the default device first.
pub fn output_devices() -> Vec<String> {
    let host = cpal::default_host();
    let default = host.default_output_device().map(|d| d.to_string());
    let Ok(devices) = host.output_devices() else {
        return Vec::new();
    };
    let mut names: Vec<String> = devices.map(|d| d.to_string()).collect();
    names.sort();
    names.dedup();
    if let Some(default) = default {
        names.retain(|name| name != &default);
        names.insert(0, default);
    }
    names
}

/// Owns the output thread and exposes non-blocking controls.
pub struct AudioPlayer {
    shared: Arc<Shared>,
    commands: Sender<Command>,
    join: Option<thread::JoinHandle<()>>,
}

impl AudioPlayer {
    pub fn start(device_name: Option<String>) -> Self {
        let shared = Arc::new(Shared {
            ring: Mutex::new(VecDeque::new()),
            geometry: Mutex::new(Geometry {
                rate: 48_000,
                channels: 2,
            }),
            volume: AtomicU32::new(100),
            muted: AtomicBool::new(false),
            status: Mutex::new(AudioStatus::Starting),
        });
        let (tx, rx) = mpsc::channel();
        let thread_shared = Arc::clone(&shared);
        let join = thread::Builder::new()
            .name("nct-audio-output".into())
            .spawn(move || audio_thread(thread_shared, device_name, rx))
            .ok();
        Self {
            shared,
            commands: tx,
            join,
        }
    }

    pub fn status(&self) -> AudioStatus {
        self.shared.status.lock().clone()
    }

    pub fn set_volume(&self, percent: u8) {
        self.shared
            .volume
            .store(percent.min(100) as u32, Ordering::Relaxed);
    }

    pub fn set_muted(&self, muted: bool) {
        self.shared.muted.store(muted, Ordering::Relaxed);
    }

    pub fn push(&self, block: &AudioBlock) {
        let geometry = self.shared.geometry.lock();
        let mut converted = resample_block(block, geometry.rate, geometry.channels);
        drop(geometry);
        if converted.is_empty() {
            return;
        }
        let capacity = {
            let geometry = self.shared.geometry.lock();
            geometry.rate as usize * geometry.channels * 2
        };
        let mut ring = self.shared.ring.lock();
        if ring.len() + converted.len() > capacity {
            let drop_count = ring.len() + converted.len() - capacity;
            let from_new = drop_count.min(converted.len());
            converted.drain(..from_new);
            let still_over = ring.len() + converted.len();
            if still_over > capacity {
                let drop_old = still_over - capacity;
                let ring_len = ring.len();
                ring.drain(..drop_old.min(ring_len));
            }
        }
        ring.extend(converted);
    }
}

impl Drop for AudioPlayer {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Shutdown);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

fn audio_thread(
    shared: Arc<Shared>,
    device_name: Option<String>,
    commands: mpsc::Receiver<Command>,
) {
    let host = cpal::default_host();
    let device = match device_name.as_deref() {
        Some(name) => host
            .output_devices()
            .ok()
            .and_then(|mut devices| devices.find(|d| d.to_string() == name)),
        None => host.default_output_device(),
    };
    let Some(device) = device else {
        *shared.status.lock() = AudioStatus::Unavailable("no output device".into());
        return;
    };
    let name = device.to_string();
    let Ok(supported) = device.default_output_config() else {
        *shared.status.lock() = AudioStatus::Unavailable(format!("{name}: no output format"));
        return;
    };
    let sample_format = supported.sample_format();
    let config: StreamConfig = supported.into();
    {
        let mut geometry = shared.geometry.lock();
        geometry.rate = config.sample_rate;
        geometry.channels = config.channels as usize;
    }
    let stream = match sample_format {
        SampleFormat::F32 => build_stream::<f32>(&device, &config, Arc::clone(&shared)),
        SampleFormat::I16 => build_stream::<i16>(&device, &config, Arc::clone(&shared)),
        SampleFormat::U16 => build_stream::<u16>(&device, &config, Arc::clone(&shared)),
        other => Err(format!("unsupported sample format {other:?}")),
    };
    let stream = match stream {
        Ok(stream) => stream,
        Err(error) => {
            *shared.status.lock() = AudioStatus::Unavailable(format!("{name}: {error}"));
            return;
        }
    };
    if let Err(error) = stream.play() {
        *shared.status.lock() = AudioStatus::Unavailable(format!("{name}: {error}"));
        return;
    }
    *shared.status.lock() = AudioStatus::Ready { device: name };
    loop {
        match commands.recv_timeout(Duration::from_millis(200)) {
            Ok(Command::Shutdown) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
    drop(stream);
}

fn build_stream<T>(
    device: &cpal::Device,
    config: &StreamConfig,
    shared: Arc<Shared>,
) -> Result<cpal::Stream, String>
where
    T: cpal::Sample + cpal::SizedSample + cpal::FromSample<f32>,
{
    let error_shared = Arc::clone(&shared);
    device
        .build_output_stream(
            *config,
            move |data: &mut [T], _| {
                let volume = shared.volume.load(Ordering::Relaxed) as f32 / 100.0;
                let muted = shared.muted.load(Ordering::Relaxed);
                if let Some(mut ring) = shared.ring.try_lock() {
                    for sample in data.iter_mut() {
                        let value = ring.pop_front().unwrap_or(0.0);
                        *sample = T::from_sample(if muted { 0.0 } else { value * volume });
                    }
                } else {
                    for sample in data.iter_mut() {
                        *sample = T::from_sample(0.0);
                    }
                }
            },
            move |error| {
                *error_shared.status.lock() =
                    AudioStatus::Unavailable(format!("output stream error: {error}"));
            },
            None,
        )
        .map_err(|e| e.to_string())
}

/// Linear resampling and channel mapping, kept pure for tests.
pub fn resample_block(block: &AudioBlock, target_rate: u32, target_channels: usize) -> Vec<f32> {
    let source_channels = block.channels.max(1) as usize;
    let target_channels = target_channels.max(1);
    if block.rate == 0 || target_rate == 0 || block.samples.is_empty() {
        return Vec::new();
    }
    let source_frames = block.samples.len() / source_channels;
    if source_frames == 0 {
        return Vec::new();
    }
    let target_frames = ((source_frames as u64 * target_rate as u64 + block.rate as u64 / 2)
        / block.rate as u64) as usize;
    let mut out = Vec::with_capacity(target_frames * target_channels);
    for frame in 0..target_frames {
        let position = frame as f64 * block.rate as f64 / target_rate as f64;
        let index = (position.floor() as usize).min(source_frames - 1);
        let next = (index + 1).min(source_frames - 1);
        let fraction = (position - index as f64) as f32;
        for channel in 0..target_channels {
            let source_channel = if source_channels == 1 {
                0
            } else {
                channel.min(source_channels - 1)
            };
            let a = block.samples[index * source_channels + source_channel];
            let b = block.samples[next * source_channels + source_channel];
            out.push(a + (b - a) * fraction);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mono_is_duplicated_to_stereo_and_resampled() {
        let block = AudioBlock {
            rate: 48_000,
            channels: 1,
            samples: vec![0.5; 480].into(),
            source_format: nct_media::AudioSampleFormat::F32,
        };
        let out = resample_block(&block, 24_000, 2);
        assert_eq!(out.len(), 240 * 2);
        assert!(
            out.chunks_exact(2)
                .all(|pair| (pair[0] - 0.5).abs() < 0.001 && (pair[1] - 0.5).abs() < 0.001)
        );
    }
}
