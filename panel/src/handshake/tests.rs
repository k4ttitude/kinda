extern crate std;

use super::*;

/// One update as the firmware runs it, `frames` frames long.
fn update(leader: &mut Leader, follower: &mut Follower, flags: &Handshake, frames: usize) {
    for _ in 0..frames {
        let frame = leader.start_frame(flags);
        assert!(!flags.table_ready(frame) && !flags.done(frame));
        assert_eq!(follower.poll(flags), Step::Frame(frame));
        follower.table_built(flags, frame);
        assert!(flags.table_ready(frame));
        follower.frame_done(flags, frame);
        assert!(flags.done(frame));
        assert_eq!(follower.poll(flags), Step::Wait);
    }
    let stop = leader.stop(flags);
    assert_eq!(follower.poll(flags), Step::Sleep);
    assert!(flags.done(stop));
}

/// The bug the review found (B1): an update that wakes core 1 and runs no
/// frame (the rails failed to power on). Core 1 must end asleep, and a
/// stale wake afterwards must not leave it spinning.
#[test]
fn an_update_with_no_frame_leaves_core_1_asleep() {
    let (mut leader, mut follower, flags) = (Leader::new(), Follower::new(), Handshake::new());
    update(&mut leader, &mut follower, &flags, 3);
    // No frame: the stop token is new, so `done` can't already match it.
    let stop = leader.stop(&flags);
    assert!(!flags.done(stop));
    assert_eq!(follower.poll(&flags), Step::Sleep);
    assert!(flags.done(stop));
    // A wake signal still pending from that update: straight back to sleep.
    assert_eq!(follower.poll(&flags), Step::Sleep);
    // The next update still runs.
    update(&mut leader, &mut follower, &flags, 2);
}

#[test]
fn a_wake_before_any_update_sleeps() {
    let mut follower = Follower::new();
    assert_eq!(follower.poll(&Handshake::new()), Step::Sleep);
}

#[test]
fn a_late_waker_still_gets_the_frame() {
    let (mut leader, mut follower, flags) = (Leader::new(), Follower::new(), Handshake::new());
    // The frame is handed out before core 1 has woken and looked.
    let frame = leader.start_frame(&flags);
    assert_eq!(follower.poll(&flags), Step::Frame(frame));
}

#[test]
fn flags_from_an_earlier_update_never_match_a_new_frame() {
    let (mut leader, mut follower, flags) = (Leader::new(), Follower::new(), Handshake::new());
    // A one-frame update leaves `table` at frame 1.
    update(&mut leader, &mut follower, &flags, 1);
    let frame = leader.start_frame(&flags);
    assert!(!flags.table_ready(frame), "frame {frame} matched a stale table flag");
}

#[test]
fn numbers_skip_zero_and_the_stop_bit_when_they_wrap() {
    let mut leader = Leader { last: STOP_BIT - 1 };
    let flags = Handshake::new();
    let frame = leader.start_frame(&flags);
    assert_eq!(frame, 1);
    let stop = leader.stop(&flags);
    assert!(is_idle(stop) && stop != frame | STOP_BIT);
}

#[test]
fn two_threads_run_many_updates_and_end_asleep() {
    use core::sync::atomic::AtomicBool;
    let flags = Handshake::new();
    let finished = AtomicBool::new(false);
    let mut follower = Follower::new();
    let served = std::thread::scope(|s| {
        // Core 1, polling as if every wake were spurious: it must serve
        // each frame once whatever it sees between updates.
        let core1 = s.spawn(|| {
            let mut served = 0u32;
            while !finished.load(Ordering::Acquire) {
                match follower.poll(&flags) {
                    Step::Frame(frame) => {
                        follower.table_built(&flags, frame);
                        follower.frame_done(&flags, frame);
                        served += 1;
                    }
                    Step::Wait | Step::Sleep => std::hint::spin_loop(),
                }
            }
            served
        });
        let mut leader = Leader::new();
        for update in 0..50u32 {
            // Every fifth update runs no frame, like a failed power-on.
            for _ in 0..(if update % 5 == 0 { 0 } else { 4 }) {
                let frame = leader.start_frame(&flags);
                while !flags.done(frame) {
                    std::hint::spin_loop();
                }
            }
            let stop = leader.stop(&flags);
            while !flags.done(stop) {
                std::hint::spin_loop();
            }
        }
        finished.store(true, Ordering::Release);
        core1.join().unwrap_or_default()
    });
    assert_eq!(served, 40 * 4);
    assert_eq!(follower.poll(&flags), Step::Sleep);
}
