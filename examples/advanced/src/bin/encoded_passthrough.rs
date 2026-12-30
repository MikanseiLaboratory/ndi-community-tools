use std::sync::Arc;
use std::time::Duration;

use avconduit::{
    Codec, EncodedFrame, Event, Kinds, Receiver, ReceiverConfig, Sender, SenderConfig,
};
use nct_advanced_samples::{unique_name, wait_connected, wait_for_event};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let sender = Sender::create(
        &unique_name("nct-advanced-encoded"),
        Kinds::VIDEO,
        SenderConfig::default(),
    )?;
    let port = sender.port().ok_or("relay sender has no local port")?;
    let receiver = Receiver::open_at(&format!("127.0.0.1:{port}"), ReceiverConfig::default())?;
    wait_connected(&receiver, Duration::from_secs(4))?;

    let payload: Arc<[u8]> = b"opaque compressed access unit (not a real H.264/H.265 bitstream)"
        .to_vec()
        .into();
    let sent = EncodedFrame::new(Codec::H264, true, 1280, 720, payload.clone());
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    loop {
        match sender.send_encoded(sent.clone()) {
            Ok(()) => break,
            Err(avconduit::ConduitError::Backpressure) if std::time::Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(error) => return Err(error.into()),
        }
    }
    let event = wait_for_event(&receiver, Duration::from_secs(3), |event| {
        matches!(event, Event::Encoded(_))
    })?;
    let Event::Encoded(received) = event else {
        return Err("encoded event missing".into());
    };
    assert_eq!(received.data.as_ref(), payload.as_ref());
    println!(
        "relayed {} bytes as {} {}x{} without decoding or re-encoding",
        received.data.len(),
        received.codec,
        received.width,
        received.height
    );
    println!(
        "scope: encoded payload pass-through only; avconduit did not encode or decode H.264/H.265 here"
    );
    Ok(())
}
