use std::time::Duration;

use avconduit::{
    Completion, Event, Kinds, QueuedSender, Receiver, ReceiverConfig, Sender, SenderConfig,
};
use nct_advanced_samples::{rgba, unique_name, wait_connected, wait_for_event};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let sender = Sender::create(
        &unique_name("nct-advanced-queued"),
        Kinds::VIDEO,
        SenderConfig::default(),
    )?;
    let port = sender.port().ok_or("relay sender has no local port")?;
    let receiver = Receiver::open_at(&format!("127.0.0.1:{port}"), ReceiverConfig::default())?;
    wait_connected(&receiver, Duration::from_secs(4))?;
    let queued = QueuedSender::new(sender, 3);
    let submission = queued.submit_video(rgba(128, 72, 0x22))?;
    let completion = queued.wait(submission, Duration::from_secs(2))?;
    println!(
        "queued submission completed with {completion:?} (Sent means at least one receiver took it)"
    );
    let event = wait_for_event(&receiver, Duration::from_secs(2), |event| {
        matches!(event, Event::Video(_))
    });
    println!(
        "receiver saw the queued picture: {}",
        if event.is_ok() {
            "yes"
        } else {
            "not within this short sample window"
        }
    );
    println!(
        "scope: bounded async submission and completion tracking; completion is not a delivery receipt for every receiver"
    );
    let _ = Completion::Dropped;
    Ok(())
}
