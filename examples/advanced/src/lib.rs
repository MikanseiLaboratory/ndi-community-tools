//! Runnable capability samples. They are intentionally not part of the bundled applications.

use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use avconduit::{Event, PixelFormat, Receiver, State, VideoFrame};

pub fn unique_name(prefix: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    format!("{prefix} {nanos}")
}

pub fn rgba(width: u32, height: u32, value: u8) -> VideoFrame {
    let data: Arc<[u8]> = vec![value; (width * height * 4) as usize].into();
    VideoFrame::new(PixelFormat::Rgba8, width, height, data).expect("well-formed RGBA frame")
}

/// Wait until the loopback session reports Connected (or media starts arriving).
pub fn wait_connected(receiver: &Receiver, timeout: Duration) -> Result<(), String> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        match receiver.recv(Duration::from_millis(50)) {
            Some(Event::State(State::Connected)) => return Ok(()),
            Some(Event::Video(_)) | Some(Event::Audio(_)) => return Ok(()),
            Some(_) | None => {}
        }
    }
    Err("loopback session did not become ready".into())
}

/// Receive events until one matches, returning it or a timeout message.
pub fn wait_for_event(
    receiver: &Receiver,
    timeout: Duration,
    mut predicate: impl FnMut(&Event) -> bool,
) -> Result<Event, String> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Some(event) = receiver.recv(Duration::from_millis(50))
            && predicate(&event)
        {
            return Ok(event);
        }
    }
    Err("expected event did not arrive".into())
}

pub fn wait_until(mut condition: impl FnMut() -> bool, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if condition() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}
