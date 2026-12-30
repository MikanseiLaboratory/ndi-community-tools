use std::time::Duration;

use avconduit::{
    BitDepth, ColorDescription, ColorMatrixKind, ColorPrimaries, ColorRange, ColorTransfer, Event,
    Kinds, PixelFormat, Receiver, ReceiverConfig, Sender, SenderConfig, VideoFrame,
};
use nct_advanced_samples::{unique_name, wait_connected, wait_for_event};

fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let sender = Sender::create(
        &unique_name("nct-advanced-color"),
        Kinds::VIDEO,
        SenderConfig::default(),
    )?;
    let port = sender.port().ok_or("relay sender has no local port")?;
    let receiver = Receiver::open_at(&format!("127.0.0.1:{port}"), ReceiverConfig::default())?;
    wait_connected(&receiver, Duration::from_secs(4))?;
    let color = ColorDescription {
        primaries: ColorPrimaries::Bt2020,
        transfer: ColorTransfer::Bt2100Hlg,
        matrix: ColorMatrixKind::Bt2020,
        range: ColorRange::Limited,
    };
    let frame = VideoFrame::new(PixelFormat::Rgba8, 64, 36, vec![0x80; 64 * 36 * 4].into())?
        .with_color(color)
        .with_bit_depth(BitDepth::Ten);
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    loop {
        match sender.send_video(frame.clone()) {
            Ok(()) => break,
            Err(avconduit::ConduitError::Backpressure) if std::time::Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(error) => return Err(error.into()),
        }
    }
    let event = wait_for_event(&receiver, Duration::from_secs(3), |event| {
        matches!(event, Event::Video(_))
    })?;
    let Some(received) = event.as_video() else {
        return Err("video event missing".into());
    };
    println!(
        "declared color: primaries={:?} transfer={:?} matrix={:?} range={:?}; declared depth={:?}",
        received.color().primaries,
        received.color().transfer,
        received.color().matrix,
        received.color().range,
        received.declared_bit_depth()
    );
    println!(
        "scope: color and bit-depth declarations survive the loopback. The reconstructed payload is still 8-bit {:?}; this is not an HDR video pipeline",
        received.format()
    );
    Ok(())
}
