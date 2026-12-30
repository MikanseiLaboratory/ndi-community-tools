use std::time::Duration;

use avconduit::{Event, Kinds, Receiver, ReceiverConfig, Sender, SenderConfig, StreamQuality};
use nct_advanced_samples::{rgba, unique_name, wait_connected, wait_for_event};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let sender = Sender::create(
        &unique_name("nct-advanced-quality"),
        Kinds::VIDEO,
        SenderConfig::default(),
    )?;
    let port = sender.port().ok_or("relay sender has no local port")?;
    let receiver = Receiver::open_at(&format!("127.0.0.1:{port}"), ReceiverConfig::default())?;
    wait_connected(&receiver, Duration::from_secs(4))?;
    for tick in 0..10u8 {
        let _ = sender.send_video(rgba(160, 90, tick.wrapping_mul(17)));
        let _ = wait_for_event(&receiver, Duration::from_millis(200), |event| {
            matches!(event, Event::Video(_))
        });
    }
    match receiver.request_quality(StreamQuality::Reduced) {
        Ok(()) => println!("requested the reduced stream on the open session"),
        Err(error) => println!(
            "quality switching was refused: {error} (the request is not treated as success)"
        ),
    }
    match receiver.request_quality(StreamQuality::Full) {
        Ok(()) => println!("requested the full stream again on the same session"),
        Err(error) => println!("returning to full quality was refused: {error}"),
    }
    let stats = receiver.statistics();
    println!(
        "receiver statistics: video frames={} bytes={} dropped={} bitrate={:?} latency={:?}; reconnects={}",
        stats.video.frames,
        stats.video.bytes,
        stats.video.dropped,
        stats.video.bitrate_bps,
        stats.video.latency,
        stats.reconnects
    );
    println!(
        "scope: dynamic quality requests and counters exposed by avconduit; a source may refuse reduced quality"
    );
    Ok(())
}
