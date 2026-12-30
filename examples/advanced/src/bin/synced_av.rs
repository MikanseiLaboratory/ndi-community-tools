use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use avconduit::{
    AudioFrame, Kinds, PixelFormat, Receiver, ReceiverConfig, SampleFormat, Sender, SenderConfig,
    SyncedFrame, SyncedReceiver, VideoFrame,
};
use nct_advanced_samples::{unique_name, wait_connected};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let sender = Sender::create(
        &unique_name("nct-advanced-sync"),
        Kinds::VIDEO | Kinds::AUDIO,
        SenderConfig::default(),
    )?;
    let port = sender.port().ok_or("relay sender has no local port")?;
    let receiver = Receiver::open_at(&format!("127.0.0.1:{port}"), ReceiverConfig::default())?;
    wait_connected(&receiver, Duration::from_secs(4))?;
    let synced = SyncedReceiver::new(receiver, Duration::from_millis(60));
    let base = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    for index in 0..8u64 {
        let pts = base + Duration::from_millis(index * 33);
        let video = VideoFrame::new(
            PixelFormat::Rgba8,
            96,
            54,
            vec![(index * 20) as u8; 96 * 54 * 4].into(),
        )?
        .with_pts(pts);
        let pcm = vec![0i16; 1600 * 2];
        let mut bytes = Vec::with_capacity(pcm.len() * 2);
        for sample in pcm {
            bytes.extend_from_slice(&sample.to_le_bytes());
        }
        let audio = AudioFrame::new(48_000, 2, SampleFormat::I16, Arc::from(bytes))?.with_pts(pts);
        let _ = sender.send_video(video);
        let _ = sender.send_audio(audio);
        std::thread::sleep(Duration::from_millis(33));
    }
    let mut pictures = 0u32;
    let mut paired_audio = 0u32;
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while std::time::Instant::now() < deadline {
        if let Some(SyncedFrame::Picture { audio, .. }) = synced.recv(Duration::from_millis(50)) {
            pictures += 1;
            paired_audio += audio.len() as u32;
        }
        if pictures >= 3 {
            break;
        }
    }
    let stats = synced.statistics();
    println!(
        "synced receiver delivered {pictures} pictures with {paired_audio} attached audio blocks"
    );
    println!("sync statistics: {stats:?}");
    println!(
        "scope: timestamp-based audio/video pairing at the receiver; this is not device genlock"
    );
    Ok(())
}
