use std::time::Duration;

use avconduit::{
    Event, Kinds, KvmButtons, KvmEvent, Receiver, ReceiverConfig, Sender, SenderConfig, TallyState,
};
use nct_advanced_samples::{unique_name, wait_connected, wait_until};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let sender = Sender::create(
        &unique_name("nct-advanced-tally"),
        Kinds::VIDEO,
        SenderConfig {
            accepts_input: true,
            ..SenderConfig::default()
        },
    )?;
    let port = sender.port().ok_or("relay sender has no local port")?;
    let receiver = Receiver::open_at(&format!("127.0.0.1:{port}"), ReceiverConfig::default())?;
    wait_connected(&receiver, Duration::from_secs(4))?;

    receiver.set_tally_state(true, false)?;
    assert!(wait_until(
        || sender.tally_state().program,
        Duration::from_secs(2)
    ));
    println!(
        "receiver set program=true preview=false; sender aggregate = {:?}",
        sender.tally_state()
    );
    receiver.set_tally_state(false, true)?;
    assert!(wait_until(
        || sender.tally_state().preview,
        Duration::from_secs(2)
    ));
    println!(
        "receiver set program=false preview=true; sender aggregate = {:?}",
        sender.tally_state()
    );
    println!("receiver sees its echo = {:?}", receiver.tally_state());
    assert_eq!(receiver.tally_state(), TallyState::new(false, true));
    receiver.set_tally_state(false, false)?;
    assert!(wait_until(
        || !sender.tally_state().is_on(),
        Duration::from_secs(2)
    ));

    receiver.send_kvm(KvmEvent::pointer(0x4000, 0x2000, KvmButtons::NONE))?;
    match sender.recv_event(Duration::from_secs(2)) {
        Some(Event::Kvm(event)) => println!("source received KVM event: {event:?}"),
        other => println!("no KVM event in the sample window: {other:?}"),
    }
    println!("scope: standard program/preview tally and the observed pointer/key KVM subset only");
    Ok(())
}
