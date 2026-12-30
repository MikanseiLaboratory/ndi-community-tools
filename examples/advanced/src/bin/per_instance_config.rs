use std::sync::Arc;
use std::time::Duration;

use avconduit::{
    Kinds, PixelFormat, Receiver, ReceiverConfig, ReconnectPolicy, Sender, SenderConfig,
};
use nct_advanced_samples::{rgba, unique_name, wait_connected, wait_for_event};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let sender_config = SenderConfig {
        queue_depth: 2,
        groups: vec!["studio".into()],
        ..SenderConfig::default()
    };
    let receiver_config = ReceiverConfig {
        preferred_format: Some(PixelFormat::Rgba8),
        audio_max_latency: Duration::from_millis(40),
        reconnect: ReconnectPolicy::Always {
            min: Duration::from_millis(100),
            max: Duration::from_secs(1),
        },
        ..ReceiverConfig::default()
    };
    println!("sender: queue_depth=2 groups=[studio] (this instance only)");
    println!("receiver: RGBA8, audio budget 40 ms, reconnect 100 ms..1 s");

    let sender = Sender::create(
        &unique_name("nct-advanced-config"),
        Kinds::VIDEO,
        sender_config,
    )?;
    let port = sender.port().ok_or("relay sender has no local port")?;
    let receiver = Receiver::open_at(&format!("127.0.0.1:{port}"), receiver_config)?;
    wait_connected(&receiver, Duration::from_secs(4))?;
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    loop {
        match sender.send_video(rgba(96, 54, 0x40)) {
            Ok(()) => break,
            Err(avconduit::ConduitError::Backpressure) if std::time::Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(error) => return Err(error.into()),
        }
    }
    let event = wait_for_event(&receiver, Duration::from_secs(3), |event| {
        matches!(event, avconduit::Event::Video(_))
    })?;
    let Some(frame) = event.as_video() else {
        return Err("video event missing".into());
    };
    println!(
        "received {}x{} as {} — configuration stayed inside this Sender/Receiver pair; no system NDI file was touched",
        frame.width(),
        frame.height(),
        frame.format()
    );
    let _ = Arc::<[u8]>::from(vec![]);
    Ok(())
}
