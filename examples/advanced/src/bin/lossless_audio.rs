use std::sync::Arc;
use std::time::Duration;

use avconduit::{
    AudioFrame, Event, Kinds, Receiver, ReceiverConfig, SampleFormat, Sender, SenderConfig,
};
use nct_advanced_samples::{unique_name, wait_connected, wait_for_event};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let channels: u16 = 2;
    let frames = 480usize;
    let mut samples: Vec<f32> = Vec::with_capacity(frames * channels as usize);
    for frame in 0..frames {
        let phase = frame as f32 / 48.0;
        samples.push(phase.sin() * 0.25);
        samples.push((phase * 2.0).sin() * 0.15);
    }
    let mut bytes = Vec::with_capacity(samples.len() * 4);
    for sample in &samples {
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    let audio = AudioFrame::new(48_000, channels, SampleFormat::F32, Arc::from(bytes))?;

    let sender = Sender::create(
        &unique_name("nct-advanced-lossless"),
        Kinds::AUDIO,
        SenderConfig::default(),
    )?;
    let port = sender.port().ok_or("relay sender has no local port")?;
    let receiver = Receiver::open_at(&format!("127.0.0.1:{port}"), ReceiverConfig::default())?;
    wait_connected(&receiver, Duration::from_secs(4))?;
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    let mut audio = audio;
    let result = loop {
        match sender.send_lossless_audio(audio.clone()) {
            Ok(()) => break Ok(()),
            Err(avconduit::ConduitError::Backpressure) if std::time::Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(error) => break Err(error),
        }
    };
    let _ = &mut audio;
    match result {
        Ok(()) => {
            let event = wait_for_event(&receiver, Duration::from_secs(3), |event| {
                matches!(event, Event::Audio(_))
            })?;
            let Some(received) = event.as_audio() else {
                return Err("audio event missing".into());
            };
            println!(
                "received lossless float audio: {} Hz, {} channels, {} samples/block, format {:?}",
                received.rate(),
                received.channels(),
                received.samples(),
                received.sample_format()
            );
        }
        Err(error) => {
            println!("lossless audio payload was refused on this loopback: {error}");
        }
    }
    println!(
        "scope: caller-supplied float PCM on the lossless payload; this is not compressed AAC"
    );
    Ok(())
}
