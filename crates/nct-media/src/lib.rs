//! The only crate that talks to `avconduit`.
//!
//! UI code receives plain frame, state, tally, and input types. Keeping the
//! transport library behind this boundary makes upgrades and protocol changes
//! a local concern instead of an application-wide rewrite.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{
    self, Receiver as ChannelReceiver, Sender as ChannelSender, SyncSender, TrySendError,
};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use avconduit::{
    AudioFrame as WireAudio, ConduitError, Discovery, DiscoveryConfig, Event, Kinds,
    KvmButtons as WireButtons, KvmEvent as WireKvm, PixelFormat, Receiver, ReceiverConfig,
    SampleFormat, Sender as WireSender, SenderConfig, SourceId, SourceInfo, State, StreamQuality,
    Transport, VideoFrame as WireVideo,
};

pub use avconduit::TallyState;

/// A transport or configuration failure surfaced to the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MediaError {
    Unsupported(String),
    Backpressure,
    Disconnected,
    NotFound,
    Other(String),
}

impl fmt::Display for MediaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported(what) => write!(f, "not supported: {what}"),
            Self::Backpressure => f.write_str("send queue is full"),
            Self::Disconnected => f.write_str("disconnected"),
            Self::NotFound => f.write_str("source not found"),
            Self::Other(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for MediaError {}

impl From<ConduitError> for MediaError {
    fn from(error: ConduitError) -> Self {
        match error {
            ConduitError::Unsupported(what) => Self::Unsupported(what.to_string()),
            ConduitError::Backpressure => Self::Backpressure,
            ConduitError::Disconnected => Self::Disconnected,
            ConduitError::NotFound => Self::NotFound,
            other => Self::Other(other.to_string()),
        }
    }
}

/// A discovered source, with the transport identifier kept private.
#[derive(Clone)]
pub struct Source {
    id: SourceId,
    pub name: String,
    pub groups: Vec<String>,
    pub has_video: bool,
    pub has_audio: bool,
    pub transport: String,
    pub attributes: Vec<(String, String)>,
    pub kvm_capable: bool,
    pub routing: bool,
}

impl Source {
    fn from_info(info: SourceInfo) -> Self {
        let kvm_capable = info
            .attributes
            .iter()
            .any(|(key, value)| key == "ntk_kvm" && value.eq_ignore_ascii_case("true"));
        let transport = info.id.transport().label().to_string();
        Self {
            id: info.id,
            name: info.name,
            groups: info.groups,
            has_video: info.kinds.contains(Kinds::VIDEO),
            has_audio: info.kinds.contains(Kinds::AUDIO),
            transport,
            attributes: info.attributes,
            kvm_capable,
            routing: info.routing,
        }
    }
}

impl fmt::Debug for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Source")
            .field("name", &self.name)
            .field("groups", &self.groups)
            .field("transport", &self.transport)
            .finish()
    }
}

/// Discovery events delivered on a bounded channel.
#[derive(Debug, Clone)]
pub enum DiscoveryEvent {
    Sources(Vec<Source>),
    Error(String),
}

enum DiscoveryCommand {
    Refresh,
    Stop,
}

/// Background source discovery. Refreshes explicitly on a worker thread.
pub struct DiscoveryService {
    commands: ChannelSender<DiscoveryCommand>,
    events: ChannelReceiver<DiscoveryEvent>,
    join: Option<JoinHandle<()>>,
}

impl DiscoveryService {
    pub fn start() -> Self {
        let (command_tx, command_rx) = mpsc::channel();
        let (event_tx, event_rx) = mpsc::sync_channel(8);
        let join = thread::Builder::new()
            .name("nct-discovery".into())
            .spawn(move || discovery_worker(command_rx, event_tx))
            .ok();
        Self {
            commands: command_tx,
            events: event_rx,
            join,
        }
    }

    pub fn refresh(&self) {
        let _ = self.commands.send(DiscoveryCommand::Refresh);
    }

    pub fn try_recv(&self) -> Option<DiscoveryEvent> {
        self.events.try_recv().ok()
    }
}

impl Drop for DiscoveryService {
    fn drop(&mut self) {
        let _ = self.commands.send(DiscoveryCommand::Stop);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

fn discovery_worker(
    commands: ChannelReceiver<DiscoveryCommand>,
    events: SyncSender<DiscoveryEvent>,
) {
    type DiscoverySignature = Vec<(
        String,
        String,
        Vec<String>,
        bool,
        bool,
        bool,
        Vec<(String, String)>,
    )>;

    let discovery = match Discovery::new(DiscoveryConfig::default()) {
        Ok(discovery) => discovery,
        Err(error) => {
            let _ = events.try_send(DiscoveryEvent::Error(error.to_string()));
            return;
        }
    };
    let mut last_names: Option<DiscoverySignature> = None;
    loop {
        match discovery.refresh() {
            Ok(()) => {
                let sources: Vec<Source> = discovery
                    .sources()
                    .into_iter()
                    .map(Source::from_info)
                    .collect();
                let signature: DiscoverySignature = sources
                    .iter()
                    .map(|s| {
                        (
                            s.name.clone(),
                            s.transport.clone(),
                            s.groups.clone(),
                            s.has_video,
                            s.has_audio,
                            s.kvm_capable,
                            s.attributes.clone(),
                        )
                    })
                    .collect();
                if last_names.as_ref() != Some(&signature)
                    && events.try_send(DiscoveryEvent::Sources(sources)).is_ok()
                {
                    last_names = Some(signature);
                }
            }
            Err(error) => {
                let _ = events.try_send(DiscoveryEvent::Error(error.to_string()));
            }
        }
        let deadline = Instant::now() + Duration::from_millis(700);
        let wait = deadline.saturating_duration_since(Instant::now());
        match commands.recv_timeout(wait) {
            Ok(DiscoveryCommand::Refresh) => continue,
            Ok(DiscoveryCommand::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => return,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
}

/// Tightly packed RGBA8 picture handed to the UI.
#[derive(Clone)]
pub struct VideoFrame {
    pub width: u32,
    pub height: u32,
    pub data: Arc<[u8]>,
    /// Colour description declared by the source, when it declared one.
    pub color: Option<ColorInfo>,
    /// Bit depth declared by the source, when it declared one. The payload is
    /// still reconstructed at 8 bits.
    pub bit_depth: Option<u8>,
}

impl fmt::Debug for VideoFrame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VideoFrame")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("bytes", &self.data.len())
            .field("color", &self.color)
            .field("bit_depth", &self.bit_depth)
            .finish()
    }
}

/// Source colour declarations surfaced as plain strings for diagnostics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColorInfo {
    pub primaries: String,
    pub transfer: String,
    pub matrix: String,
    pub range: String,
}

/// Sample layout the source sent before normalization to f32.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioSampleFormat {
    I16,
    F32,
}

impl AudioSampleFormat {
    pub const fn label(self) -> &'static str {
        match self {
            Self::I16 => "i16",
            Self::F32 => "f32",
        }
    }
}

/// Interleaved float audio handed to playback.
#[derive(Clone)]
pub struct AudioBlock {
    pub rate: u32,
    pub channels: u16,
    pub samples: Arc<[f32]>,
    /// Format the source sent. Playback always receives normalized f32.
    pub source_format: AudioSampleFormat,
}

impl fmt::Debug for AudioBlock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AudioBlock")
            .field("rate", &self.rate)
            .field("channels", &self.channels)
            .field("samples", &self.samples.len())
            .field("source_format", &self.source_format)
            .finish()
    }
}

/// Per-stream counters shown as read-only diagnostics.
#[derive(Debug, Clone, Copy, Default)]
pub struct StreamCounters {
    pub frames: u64,
    pub bytes: u64,
    pub dropped: u64,
    pub bitrate_bps: Option<u64>,
    pub latency_ms: Option<u64>,
}

/// Session counters, including frames the preview deliberately skipped.
#[derive(Debug, Clone, Copy, Default)]
pub struct SessionStats {
    pub video: StreamCounters,
    pub audio: StreamCounters,
    pub reconnects: u64,
    pub preview_dropped: u64,
    /// Longest gap between two video frames in the most recent stats interval.
    pub max_video_gap_ms: Option<u64>,
}

/// Rates derived from two cumulative [`SessionStats`] samples.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ReceptionRates {
    /// Payload bitrate over the measured interval, from video and audio bytes.
    pub bitrate_bps: Option<u64>,
    /// Dropped video/audio/preview frames as a percentage of attempted frames.
    pub drop_rate_percent: Option<f32>,
    /// Duration between the two samples.
    pub interval_ms: u64,
}

/// Compute interval rates from cumulative counters.
///
/// avconduit's `dropped` counter covers receiver-side losses (a slow consumer
/// or a frame the decoder refused); it is not a packet-loss counter. The rate
/// therefore describes drops observed by this application, not wire loss.
pub fn measure_reception_rates(
    previous: &SessionStats,
    current: &SessionStats,
    elapsed: Duration,
) -> ReceptionRates {
    let seconds = elapsed.as_secs_f64();
    if seconds <= 0.0 {
        return ReceptionRates::default();
    }
    let bytes_now = current.video.bytes.saturating_add(current.audio.bytes);
    let bytes_before = previous.video.bytes.saturating_add(previous.audio.bytes);
    let bytes_delta = bytes_now.saturating_sub(bytes_before);
    let dropped_now = current
        .video
        .dropped
        .saturating_add(current.audio.dropped)
        .saturating_add(current.preview_dropped);
    let dropped_before = previous
        .video
        .dropped
        .saturating_add(previous.audio.dropped)
        .saturating_add(previous.preview_dropped);
    let dropped_delta = dropped_now.saturating_sub(dropped_before);
    let frames_delta = current.video.frames.saturating_sub(previous.video.frames);
    let attempted = frames_delta.saturating_add(dropped_delta);
    ReceptionRates {
        bitrate_bps: Some((bytes_delta as f64 / seconds) as u64),
        drop_rate_percent: (attempted > 0)
            .then_some(dropped_delta as f32 / attempted as f32 * 100.0),
        interval_ms: elapsed.as_millis() as u64,
    }
}

/// What the source says about this receiver.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PeerInfo {
    pub name: Option<String>,
    pub kvm: bool,
    pub on_program: bool,
    pub on_preview: bool,
    pub capabilities: Vec<(String, String)>,
}

/// Connection state shown in the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionState {
    Connecting,
    Connected,
    Reconnecting { attempt: u32 },
    Disconnected,
}

/// Desired stream quality.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quality {
    Full,
    Reduced,
}

/// Remote keyboard or pointer event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KvmEvent {
    Pointer {
        x: u16,
        y: u16,
        first_button: bool,
        second_button: bool,
    },
    Key {
        code: u8,
        pressed: bool,
    },
}

impl KvmEvent {
    pub fn pointer(x: u16, y: u16, first_button: bool, second_button: bool) -> Self {
        Self::Pointer {
            x: x.min(0x7fff),
            y: y.min(0x7fff),
            first_button,
            second_button,
        }
    }

    pub fn key(code: u8, pressed: bool) -> Self {
        Self::Key { code, pressed }
    }
}

impl From<KvmEvent> for WireKvm {
    fn from(event: KvmEvent) -> Self {
        match event {
            KvmEvent::Pointer {
                x,
                y,
                first_button,
                second_button,
            } => WireKvm::pointer(
                x,
                y,
                WireButtons {
                    first: first_button,
                    second: second_button,
                },
            ),
            KvmEvent::Key { code, pressed } => WireKvm::key(code, pressed),
        }
    }
}

/// Events delivered by a monitor session.
#[derive(Debug, Clone)]
pub enum SessionEvent {
    State(ConnectionState),
    Video(VideoFrame),
    Audio(AudioBlock),
    Peer(PeerInfo),
    Tally(TallyState),
    TallyUnsupported(String),
    /// Opaque source metadata document, already bounded and stripped of control
    /// characters. It is for display only; tally uses the standard API.
    Metadata(String),
    Stats(SessionStats),
    Error(String),
    Ended,
}

/// Hysteresis policy for automatic full/reduced quality switching.
///
/// It only reacts to dropped frames reported by avconduit and the preview
/// channel. Two consecutive intervals with a drop request the reduced stream;
/// ten clean intervals request full quality again. Disabled by default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdaptiveQuality {
    enabled: bool,
    quality: Quality,
    bad_intervals: u8,
    clean_intervals: u8,
}

impl Default for AdaptiveQuality {
    fn default() -> Self {
        Self {
            enabled: false,
            quality: Quality::Full,
            bad_intervals: 0,
            clean_intervals: 0,
        }
    }
}

impl AdaptiveQuality {
    pub const BAD_INTERVALS_TO_REDUCE: u8 = 2;
    pub const CLEAN_INTERVALS_TO_RESTORE: u8 = 10;

    pub const fn enabled(&self) -> bool {
        self.enabled
    }

    pub const fn quality(&self) -> Quality {
        self.quality
    }

    /// Enable or disable the policy. Enabling starts from full quality.
    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        self.bad_intervals = 0;
        self.clean_intervals = 0;
        if enabled {
            self.quality = Quality::Full;
        }
    }

    /// A manual quality choice disables automatic switching.
    pub fn note_manual_quality(&mut self, quality: Quality) {
        self.enabled = false;
        self.quality = quality;
        self.bad_intervals = 0;
        self.clean_intervals = 0;
    }

    /// Feed one observation interval. Returns the quality to request when the
    /// policy changes its decision.
    pub fn observe(&mut self, dropped_in_interval: u64) -> Option<Quality> {
        if !self.enabled {
            return None;
        }
        if dropped_in_interval > 0 {
            self.bad_intervals = self.bad_intervals.saturating_add(1);
            self.clean_intervals = 0;
            if self.quality == Quality::Full && self.bad_intervals >= Self::BAD_INTERVALS_TO_REDUCE
            {
                self.quality = Quality::Reduced;
                self.bad_intervals = 0;
                return Some(Quality::Reduced);
            }
        } else {
            self.clean_intervals = self.clean_intervals.saturating_add(1);
            self.bad_intervals = 0;
            if self.quality == Quality::Reduced
                && self.clean_intervals >= Self::CLEAN_INTERVALS_TO_RESTORE
            {
                self.quality = Quality::Full;
                self.clean_intervals = 0;
                return Some(Quality::Full);
            }
        }
        None
    }
}

enum SessionCommand {
    SetTally { program: bool, preview: bool },
    RequestQuality(Quality),
    SendKvm(KvmEvent),
    Stop,
}

/// A running receive session. Commands and events are non-blocking at the UI.
pub struct MonitorSession {
    commands: ChannelSender<SessionCommand>,
    events: ChannelReceiver<SessionEvent>,
    join: Option<JoinHandle<()>>,
}

impl MonitorSession {
    pub fn open(source: &Source) -> Result<Self, MediaError> {
        Self::spawn(Receiver::open(source.id.clone(), receiver_config()))
    }

    /// Open a loopback or explicitly addressed source, used by tests and samples.
    pub fn open_address(address: &str) -> Result<Self, MediaError> {
        let id = SourceId::address(Transport::Relay, address);
        Self::spawn(Receiver::open(id, receiver_config()))
    }

    fn spawn(opened: Result<Receiver, ConduitError>) -> Result<Self, MediaError> {
        let (command_tx, command_rx) = mpsc::channel();
        let (event_tx, event_rx) = mpsc::sync_channel(32);
        let receiver = match opened {
            Ok(receiver) => receiver,
            Err(error) => {
                let _ = event_tx.try_send(SessionEvent::Error(error.to_string()));
                let _ = event_tx.try_send(SessionEvent::Ended);
                let join = thread::spawn(|| {});
                return Ok(Self {
                    commands: command_tx,
                    events: event_rx,
                    join: Some(join),
                });
            }
        };
        let join = thread::Builder::new()
            .name("nct-monitor-session".into())
            .spawn(move || monitor_worker(receiver, command_rx, event_tx))
            .map_err(|e| MediaError::Other(e.to_string()))?;
        Ok(Self {
            commands: command_tx,
            events: event_rx,
            join: Some(join),
        })
    }

    pub fn set_tally(&self, program: bool, preview: bool) {
        let _ = self
            .commands
            .send(SessionCommand::SetTally { program, preview });
    }

    pub fn request_quality(&self, quality: Quality) {
        let _ = self.commands.send(SessionCommand::RequestQuality(quality));
    }

    pub fn send_kvm(&self, event: KvmEvent) {
        let _ = self.commands.send(SessionCommand::SendKvm(event));
    }

    pub fn try_recv(&self) -> Option<SessionEvent> {
        self.events.try_recv().ok()
    }
}

impl Drop for MonitorSession {
    fn drop(&mut self) {
        let _ = self.commands.send(SessionCommand::Stop);
        // Unblock a worker handing over a state change before joining it.
        while self.events.try_recv().is_ok() {}
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

fn receiver_config() -> ReceiverConfig {
    ReceiverConfig {
        preferred_format: Some(PixelFormat::Rgba8),
        ..ReceiverConfig::default()
    }
}

fn try_send_event(tx: &SyncSender<SessionEvent>, event: SessionEvent) -> bool {
    match tx.try_send(event) {
        Ok(()) => true,
        Err(TrySendError::Full(_)) => false,
        Err(TrySendError::Disconnected(_)) => false,
    }
}

/// State, tally, peer, and error events must not disappear because media filled
/// the queue. The UI drains this channel continuously.
fn send_event(tx: &SyncSender<SessionEvent>, event: SessionEvent) {
    let _ = tx.send(event);
}

fn normalize_video(frame: &WireVideo) -> Result<VideoFrame, MediaError> {
    let width = frame.width();
    let height = frame.height();
    let row_bytes = width as usize * 4;
    let data: Arc<[u8]> = if frame.format() == PixelFormat::Rgba8 && frame.stride() == row_bytes {
        frame.data().clone()
    } else if frame.format() == PixelFormat::Rgba8 {
        let mut packed = Vec::with_capacity(row_bytes * height as usize);
        for y in 0..height {
            packed.extend_from_slice(&frame.row(y)[..row_bytes]);
        }
        packed.into()
    } else {
        frame.to_rgba()?.into()
    };
    let color = frame.declared_color().map(|color| ColorInfo {
        primaries: color.primaries.wire_name().to_string(),
        transfer: color.transfer.wire_name().to_string(),
        matrix: color.matrix.wire_name().to_string(),
        range: color.range.wire_name().to_string(),
    });
    let bit_depth = frame.declared_bit_depth().map(|depth| depth.bits() as u8);
    Ok(VideoFrame {
        width,
        height,
        data,
        color,
        bit_depth,
    })
}

fn normalize_audio(frame: &WireAudio) -> Result<AudioBlock, MediaError> {
    let bytes = frame.data();
    let (samples, source_format) = match frame.sample_format() {
        SampleFormat::I16 => {
            if !bytes.len().is_multiple_of(2) {
                return Err(MediaError::Other(
                    "audio payload is not aligned to i16".into(),
                ));
            }
            let mut samples = Vec::with_capacity(bytes.len() / 2);
            for chunk in bytes.chunks_exact(2) {
                samples.push(f32::from(i16::from_le_bytes([chunk[0], chunk[1]])) / 32_768.0);
            }
            (samples, AudioSampleFormat::I16)
        }
        SampleFormat::F32 => {
            if !bytes.len().is_multiple_of(4) {
                return Err(MediaError::Other(
                    "audio payload is not aligned to f32".into(),
                ));
            }
            let mut samples = Vec::with_capacity(bytes.len() / 4);
            for chunk in bytes.chunks_exact(4) {
                samples.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
            }
            (samples, AudioSampleFormat::F32)
        }
    };
    Ok(AudioBlock {
        rate: frame.rate(),
        channels: frame.channels(),
        samples: samples.into(),
        source_format,
    })
}

fn sanitize_metadata(text: &str) -> String {
    text.chars()
        .filter(|character| !character.is_control() || matches!(character, '\n' | '\t'))
        .take(2048)
        .collect()
}

fn map_state(state: State) -> ConnectionState {
    match state {
        State::Idle | State::Connecting => ConnectionState::Connecting,
        State::Connected => ConnectionState::Connected,
        State::Reconnecting { attempt } => ConnectionState::Reconnecting { attempt },
        State::Disconnected => ConnectionState::Disconnected,
    }
}

fn counters(stats: avconduit::StreamStats) -> StreamCounters {
    StreamCounters {
        frames: stats.frames,
        bytes: stats.bytes,
        dropped: stats.dropped,
        bitrate_bps: stats.bitrate_bps,
        latency_ms: stats.latency.map(|d| d.as_millis() as u64),
    }
}

fn monitor_worker(
    receiver: Receiver,
    commands: ChannelReceiver<SessionCommand>,
    events: SyncSender<SessionEvent>,
) {
    send_event(&events, SessionEvent::State(ConnectionState::Connecting));
    let mut desired_tally: Option<(bool, bool)> = None;
    let mut last_peer: Option<PeerInfo> = None;
    let mut last_tally: Option<TallyState> = None;
    let mut last_stats = Instant::now();
    let mut last_poll = Instant::now();
    let mut preview_dropped = 0u64;
    let mut observed_reconnects = 0u64;
    let mut was_reconnecting = false;
    let mut last_video_at: Option<Instant> = None;
    let mut max_video_gap_ms: Option<u64> = None;
    loop {
        let mut stop = false;
        while let Ok(command) = commands.try_recv() {
            match command {
                SessionCommand::SetTally { program, preview } => {
                    desired_tally = Some((program, preview));
                    match receiver.set_tally_state(program, preview) {
                        Ok(()) => {}
                        Err(error) => {
                            let message = error.to_string();
                            if matches!(error, ConduitError::Unsupported(_)) {
                                send_event(&events, SessionEvent::TallyUnsupported(message));
                            } else {
                                send_event(&events, SessionEvent::Error(message));
                            }
                        }
                    }
                }
                SessionCommand::RequestQuality(quality) => {
                    let quality = match quality {
                        Quality::Full => StreamQuality::Full,
                        Quality::Reduced => StreamQuality::Reduced,
                    };
                    if let Err(error) = receiver.request_quality(quality) {
                        send_event(
                            &events,
                            SessionEvent::Error(format!("quality request: {error}")),
                        );
                    }
                }
                SessionCommand::SendKvm(event) => {
                    if let Err(error) = receiver.send_kvm(event.into()) {
                        send_event(
                            &events,
                            SessionEvent::Error(format!("remote input: {error}")),
                        );
                    }
                }
                SessionCommand::Stop => {
                    stop = true;
                    break;
                }
            }
        }
        if stop {
            break;
        }
        match receiver.recv(Duration::from_millis(30)) {
            Some(Event::Video(frame)) => match normalize_video(&frame) {
                Ok(frame) => {
                    let now = Instant::now();
                    if let Some(previous) = last_video_at {
                        let gap = now.duration_since(previous).as_millis() as u64;
                        max_video_gap_ms =
                            Some(max_video_gap_ms.map_or(gap, |longest| longest.max(gap)));
                    }
                    last_video_at = Some(now);
                    if !try_send_event(&events, SessionEvent::Video(frame)) {
                        preview_dropped += 1;
                    }
                }
                Err(error) => {
                    send_event(&events, SessionEvent::Error(error.to_string()));
                }
            },
            Some(Event::Audio(frame)) => match normalize_audio(&frame) {
                Ok(block) => {
                    if !try_send_event(&events, SessionEvent::Audio(block)) {
                        preview_dropped += 1;
                    }
                }
                Err(error) => {
                    send_event(&events, SessionEvent::Error(error.to_string()));
                }
            },
            Some(Event::State(state)) => {
                let mapped = map_state(state);
                if matches!(mapped, ConnectionState::Reconnecting { .. }) {
                    was_reconnecting = true;
                } else if matches!(mapped, ConnectionState::Connected) && was_reconnecting {
                    observed_reconnects = observed_reconnects.saturating_add(1);
                    was_reconnecting = false;
                }
                send_event(&events, SessionEvent::State(mapped));
                if matches!(mapped, ConnectionState::Connected)
                    && let Some((program, preview)) = desired_tally
                {
                    let _ = receiver.set_tally_state(program, preview);
                }
            }
            Some(Event::Metadata(metadata)) => {
                send_event(
                    &events,
                    SessionEvent::Metadata(sanitize_metadata(&metadata.text)),
                );
            }
            Some(_) => {}
            None => {}
        }
        if last_poll.elapsed() >= Duration::from_millis(120) {
            last_poll = Instant::now();
            let peer = receiver.peer_info().map(|peer| PeerInfo {
                name: peer.name.clone(),
                kvm: peer
                    .capability("ntk_kvm")
                    .is_some_and(|value| value.eq_ignore_ascii_case("true")),
                on_program: peer.on_program,
                on_preview: peer.on_preview,
                capabilities: peer.capabilities.clone(),
            });
            if peer != last_peer {
                last_peer = peer.clone();
                if let Some(peer) = peer {
                    send_event(&events, SessionEvent::Peer(peer));
                }
            }
            let tally = receiver.tally_state();
            if Some(tally) != last_tally {
                last_tally = Some(tally);
                send_event(&events, SessionEvent::Tally(tally));
            }
        }
        if last_stats.elapsed() >= Duration::from_millis(400) {
            last_stats = Instant::now();
            let stats = receiver.statistics();
            send_event(
                &events,
                SessionEvent::Stats(SessionStats {
                    video: counters(stats.video),
                    audio: counters(stats.audio),
                    reconnects: stats.reconnects.max(observed_reconnects),
                    preview_dropped,
                    max_video_gap_ms,
                }),
            );
            max_video_gap_ms = None;
        }
    }
    receiver.close();
    send_event(&events, SessionEvent::State(ConnectionState::Disconnected));
    send_event(&events, SessionEvent::Ended);
}

/// Sending side used by Test Patterns and Screen Capture.
pub struct MediaSender {
    inner: WireSender,
}

impl MediaSender {
    pub fn create(name: &str, with_audio: bool, accepts_input: bool) -> Result<Self, MediaError> {
        let kinds = if with_audio {
            Kinds::VIDEO | Kinds::AUDIO
        } else {
            Kinds::VIDEO
        };
        let config = SenderConfig {
            accepts_input,
            ..SenderConfig::default()
        };
        Ok(Self {
            inner: WireSender::create(name, kinds, config)?,
        })
    }

    pub fn send_video(&self, frame: &VideoFrame) -> Result<(), MediaError> {
        let wire = WireVideo::new(
            PixelFormat::Rgba8,
            frame.width,
            frame.height,
            frame.data.clone(),
        )?;
        Ok(self.inner.send_video(wire)?)
    }

    pub fn send_audio_i16(
        &self,
        rate: u32,
        channels: u16,
        samples: &[i16],
    ) -> Result<(), MediaError> {
        let mut bytes = Vec::with_capacity(samples.len() * 2);
        for sample in samples {
            bytes.extend_from_slice(&sample.to_le_bytes());
        }
        let wire = WireAudio::new(rate, channels, avconduit::SampleFormat::I16, bytes.into())?;
        Ok(self.inner.send_audio(wire)?)
    }

    /// Publish an opaque metadata document for receivers.
    pub fn set_metadata(&self, text: &str) -> Result<(), MediaError> {
        self.inner.set_metadata(&avconduit::Metadata::new(text))?;
        Ok(())
    }

    pub fn tally_state(&self) -> TallyState {
        self.inner.tally_state()
    }

    pub fn recv_kvm(&self, timeout: Duration) -> Option<KvmEvent> {
        let deadline = Instant::now() + timeout;
        loop {
            let now = Instant::now();
            if now >= deadline {
                return None;
            }
            match self.inner.recv_event(deadline - now) {
                Some(Event::Kvm(event)) => {
                    return Some(match event {
                        WireKvm::Pointer { .. } => {
                            let (x, y, buttons) = event.as_pointer().expect("pointer variant");
                            KvmEvent::Pointer {
                                x,
                                y,
                                first_button: buttons.first,
                                second_button: buttons.second,
                            }
                        }
                        WireKvm::Key { .. } => {
                            let (code, pressed) = event.as_key().expect("key variant");
                            KvmEvent::Key { code, pressed }
                        }
                    });
                }
                Some(_) => continue,
                None => return None,
            }
        }
    }

    pub fn statistics(&self) -> SessionStats {
        let stats = self.inner.statistics();
        SessionStats {
            video: counters(stats.video),
            audio: counters(stats.audio),
            reconnects: stats.reconnects,
            preview_dropped: 0,
            max_video_gap_ms: None,
        }
    }

    pub fn port(&self) -> Option<u16> {
        self.inner.port()
    }

    pub fn name(&self) -> String {
        self.inner.name().to_string()
    }

    pub fn close(&self) {
        self.inner.close();
    }
}

impl Drop for MediaSender {
    fn drop(&mut self) {
        self.inner.close();
    }
}

/// Wait for a condition without blocking a UI thread; used by tests and samples.
pub fn wait_for_event<F>(
    session: &MonitorSession,
    timeout: Duration,
    mut predicate: F,
) -> Option<SessionEvent>
where
    F: FnMut(&SessionEvent) -> bool,
{
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        while let Some(event) = session.try_recv() {
            if predicate(&event) {
                return Some(event);
            }
        }
        thread::sleep(Duration::from_millis(5));
    }
    None
}

/// A small unique name helper for loopback tests and samples.
pub fn unique_source_name(prefix: &str) -> String {
    static COUNTER: AtomicBool = AtomicBool::new(false);
    let _ = COUNTER.swap(true, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    format!("{prefix} {nanos}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rgba(width: u32, height: u32, value: u8) -> VideoFrame {
        VideoFrame {
            width,
            height,
            data: vec![value; (width * height * 4) as usize].into(),
            color: None,
            bit_depth: None,
        }
    }

    #[test]
    fn kvm_pointer_is_clamped_to_the_wire_scale() {
        let KvmEvent::Pointer { x, y, .. } = KvmEvent::pointer(u16::MAX, 40_000, false, false)
        else {
            panic!("pointer");
        };
        assert_eq!((x, y), (0x7fff, 0x7fff));
    }

    #[test]
    fn loopback_carries_video_audio_tally_and_kvm() {
        let sender = MediaSender::create(&unique_source_name("nct-test"), true, true).unwrap();
        let port = sender.port().expect("relay sender has a local port");
        let session = MonitorSession::open_address(&format!("127.0.0.1:{port}")).unwrap();
        assert!(
            wait_for_event(&session, Duration::from_secs(4), |event| {
                matches!(event, SessionEvent::State(ConnectionState::Connected))
            })
            .is_some()
        );

        session.set_tally(true, false);
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && !sender.tally_state().program {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(sender.tally_state().program);
        session.set_tally(false, true);
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && !sender.tally_state().preview {
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            sender.tally_state(),
            TallyState {
                program: false,
                preview: true
            }
        );

        session.send_kvm(KvmEvent::pointer(100, 200, false, false));
        assert!(matches!(
            sender.recv_kvm(Duration::from_secs(2)),
            Some(KvmEvent::Pointer { x: 100, y: 200, .. })
        ));
        session.send_kvm(KvmEvent::key(b'a', true));
        assert!(matches!(
            sender.recv_kvm(Duration::from_secs(2)),
            Some(KvmEvent::Key {
                code: b'a',
                pressed: true
            })
        ));

        sender
            .set_metadata("<nct_test value=\"1\"/>")
            .expect("metadata accepted");
        match wait_for_event(&session, Duration::from_secs(2), |event| {
            matches!(event, SessionEvent::Metadata(_))
        }) {
            Some(SessionEvent::Metadata(text)) => {
                assert!(text.contains("nct_test"));
            }
            _ => panic!("metadata event missing"),
        }

        let frame = rgba(64, 48, 0x80);
        for _ in 0..20 {
            let _ = sender.send_video(&frame);
            let _ = sender.send_audio_i16(48_000, 2, &[0; 800]);
            if wait_for_event(&session, Duration::from_millis(40), |event| {
                matches!(event, SessionEvent::Video(_))
            })
            .is_some()
            {
                break;
            }
        }
        let audio = wait_for_event(&session, Duration::from_secs(2), |event| {
            matches!(event, SessionEvent::Audio(_))
        });
        match audio {
            Some(SessionEvent::Audio(block)) => {
                // avconduit's relay decodes block-scaled audio into f32 before delivery.
                assert_eq!(block.source_format, AudioSampleFormat::F32);
                assert_eq!(block.rate, 48_000);
                assert_eq!(block.channels, 2);
            }
            _ => panic!("audio event missing"),
        }
    }

    #[test]
    fn adaptive_quality_has_hysteresis_and_manual_override() {
        let mut policy = AdaptiveQuality::default();
        assert!(!policy.enabled());
        assert_eq!(policy.observe(100), None);

        policy.set_enabled(true);
        assert_eq!(policy.quality(), Quality::Full);
        assert_eq!(policy.observe(1), None);
        assert_eq!(policy.observe(1), Some(Quality::Reduced));
        assert_eq!(policy.quality(), Quality::Reduced);
        assert_eq!(policy.observe(0), None);
        for _ in 0..(AdaptiveQuality::CLEAN_INTERVALS_TO_RESTORE - 2) {
            assert_eq!(policy.observe(0), None);
        }
        assert_eq!(policy.observe(0), Some(Quality::Full));
        assert_eq!(policy.quality(), Quality::Full);

        policy.note_manual_quality(Quality::Reduced);
        assert!(!policy.enabled());
        assert_eq!(policy.observe(1), None);
    }

    #[test]
    fn audio_normalization_avoids_a_second_allocation_and_keeps_values() {
        let mut i16_bytes = Vec::new();
        for sample in [i16::MIN, -16_384, 0, 16_384, i16::MAX] {
            i16_bytes.extend_from_slice(&sample.to_le_bytes());
        }
        let wire = WireAudio::new(48_000, 1, SampleFormat::I16, i16_bytes.into()).unwrap();
        let normalized = normalize_audio(&wire).unwrap();
        assert_eq!(normalized.source_format, AudioSampleFormat::I16);
        assert_eq!(normalized.samples.len(), 5);
        assert!((normalized.samples[0] + 1.0).abs() < 1e-6);
        assert!((normalized.samples[1] + 0.5).abs() < 1e-6);
        assert_eq!(normalized.samples[2], 0.0);
        assert!((normalized.samples[3] - 0.5).abs() < 1e-6);

        let mut f32_bytes = Vec::new();
        for sample in [0.25_f32, -0.75] {
            f32_bytes.extend_from_slice(&sample.to_le_bytes());
        }
        let wire = WireAudio::new(44_100, 2, SampleFormat::F32, f32_bytes.into()).unwrap();
        let normalized = normalize_audio(&wire).unwrap();
        assert_eq!(normalized.source_format, AudioSampleFormat::F32);
        assert_eq!(normalized.rate, 44_100);
        assert_eq!(normalized.channels, 2);
        assert_eq!(&normalized.samples[..], &[0.25, -0.75]);
    }

    #[test]
    fn color_and_bit_depth_declarations_survive_normalization() {
        use avconduit::{
            BitDepth, ColorDescription, ColorMatrixKind, ColorPrimaries, ColorRange, ColorTransfer,
        };
        let color = ColorDescription {
            primaries: ColorPrimaries::Bt2020,
            transfer: ColorTransfer::Bt2100Hlg,
            matrix: ColorMatrixKind::Bt2020,
            range: ColorRange::Limited,
        };
        let wire = WireVideo::new(PixelFormat::Rgba8, 2, 2, vec![0u8; 16].into())
            .unwrap()
            .with_color(color)
            .with_bit_depth(BitDepth::Ten);
        let frame = normalize_video(&wire).unwrap();
        let declared = frame.color.expect("declared color");
        assert_eq!(declared.primaries, "bt_2020");
        assert_eq!(declared.transfer, "bt_2100_hlg");
        assert_eq!(declared.matrix, "bt_2020");
        assert_eq!(declared.range, "limited");
        assert_eq!(frame.bit_depth, Some(10));
    }

    #[test]
    fn reception_rates_use_interval_deltas() {
        let previous = SessionStats {
            video: StreamCounters {
                frames: 100,
                bytes: 1_000_000,
                dropped: 2,
                ..StreamCounters::default()
            },
            audio: StreamCounters {
                frames: 50,
                bytes: 200_000,
                ..StreamCounters::default()
            },
            preview_dropped: 3,
            ..SessionStats::default()
        };
        let current = SessionStats {
            video: StreamCounters {
                frames: 200,
                bytes: 2_000_000,
                dropped: 5,
                ..StreamCounters::default()
            },
            audio: StreamCounters {
                frames: 100,
                bytes: 400_000,
                ..StreamCounters::default()
            },
            preview_dropped: 8,
            ..SessionStats::default()
        };
        let rates = measure_reception_rates(&previous, &current, Duration::from_secs(1));
        assert_eq!(rates.bitrate_bps, Some(1_200_000));
        let drop_rate = rates.drop_rate_percent.expect("drop rate");
        assert!((drop_rate - (8.0 / 108.0 * 100.0)).abs() < 1e-3);
        assert_eq!(rates.interval_ms, 1000);
    }
}
