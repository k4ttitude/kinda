extern crate std;

use super::*;

/// One update with core 1 awake from the start, `frames` frames long.
fn update(leader: &mut Leader, follower: &mut Follower, flags: &Handshake, frames: usize) {
    let update = leader.begin_update(flags);
    assert!(!flags.awake(update));
    follower.woke(flags);
    assert!(flags.awake(update));
    assert_eq!(follower.poll(flags), Step::Wait);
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
    let stop = leader.stop(flags, update);
    assert_eq!(follower.poll(flags), Step::Sleep);
    assert!(flags.done(stop));
}

/// Review finding B1: an update that runs no frame (the rails failed to
/// power on). Core 1 answers its own stop, and a stale wake afterwards
/// sends it back to sleep instead of spinning.
#[test]
fn an_update_with_no_frame_leaves_core_1_asleep() {
    let (mut leader, mut follower, flags) = (Leader::new(), Follower::new(), Handshake::new());
    update(&mut leader, &mut follower, &flags, 3);
    let u = leader.begin_update(&flags);
    follower.woke(&flags);
    let stop = leader.stop(&flags, u);
    assert!(!flags.done(stop));
    assert_eq!(follower.poll(&flags), Step::Sleep);
    assert!(flags.done(stop));
    // A wake signal still pending from that update.
    follower.woke(&flags);
    assert_eq!(follower.poll(&flags), Step::Sleep);
    update(&mut leader, &mut follower, &flags, 2);
}

/// The device bug of 2026-12-12: core 1 never woke, and core 0 waited for a
/// table it would never build. Core 0 now sees that core 1 isn't awake for
/// this update and hands it no frame.
#[test]
fn core_0_sees_when_core_1_never_wakes() {
    let (mut leader, flags) = (Leader::new(), Handshake::new());
    for _ in 0..3 {
        let u = leader.begin_update(&flags);
        assert!(!flags.awake(u));
        // Core 0 builds alone and ends the update; nothing waits on core 1.
        leader.stop(&flags, u);
    }
}

/// Core 1 wakes after core 0 gave up on it: the update is over, so it
/// answers the stop and sleeps, and it serves the next update normally.
#[test]
fn a_core_1_that_wakes_late_finds_the_update_over() {
    let (mut leader, mut follower, flags) = (Leader::new(), Follower::new(), Handshake::new());
    let u = leader.begin_update(&flags);
    let stop = leader.stop(&flags, u);
    follower.woke(&flags);
    assert_eq!(follower.poll(&flags), Step::Sleep);
    assert!(flags.done(stop));
    update(&mut leader, &mut follower, &flags, 2);
}

/// Core 1 wakes during an update core 0 already builds alone: it waits for
/// that update's stop, not an earlier one, and takes no frame.
#[test]
fn a_core_1_that_wakes_mid_update_waits_for_its_stop() {
    let (mut leader, mut follower, flags) = (Leader::new(), Follower::new(), Handshake::new());
    update(&mut leader, &mut follower, &flags, 1);
    let u = leader.begin_update(&flags);
    follower.woke(&flags);
    // `go` still holds the last update's stop: not this one's.
    assert_eq!(follower.poll(&flags), Step::Wait);
    leader.stop(&flags, u);
    assert_eq!(follower.poll(&flags), Step::Sleep);
}

/// Core 1 still sleeping from an update core 0 ran alone, woken by the next
/// update's signal (both wakes merged into one): it joins the new update.
#[test]
fn a_merged_wake_joins_the_latest_update() {
    let (mut leader, mut follower, flags) = (Leader::new(), Follower::new(), Handshake::new());
    let first = leader.begin_update(&flags);
    leader.stop(&flags, first);
    let second = leader.begin_update(&flags);
    follower.woke(&flags);
    assert!(flags.awake(second) && !flags.awake(first));
    let frame = leader.start_frame(&flags);
    assert_eq!(follower.poll(&flags), Step::Frame(frame));
}

#[test]
fn a_wake_before_any_update_joins_the_first_one() {
    let (mut leader, mut follower, flags) = (Leader::new(), Follower::new(), Handshake::new());
    follower.woke(&flags);
    assert_eq!(follower.poll(&flags), Step::Wait);
    // The first update begins: core 1 joins it without another wake.
    let u = leader.begin_update(&flags);
    assert_eq!(follower.poll(&flags), Step::Wait);
    assert!(flags.awake(u));
    leader.stop(&flags, u);
    assert_eq!(follower.poll(&flags), Step::Sleep);
}

/// Review round 3, finding 1: core 1 acks an update that runs no frame,
/// then misses its stop because the next update has already started and
/// stopped. It must rejoin the latest update, not spin forever.
#[test]
fn a_missed_stop_rejoins_the_latest_update() {
    let (mut leader, mut follower, flags) = (Leader::new(), Follower::new(), Handshake::new());
    let first = leader.begin_update(&flags);
    follower.woke(&flags);
    leader.stop(&flags, first);
    // Core 1 is held off the CPU through a whole second update.
    let second = leader.begin_update(&flags);
    leader.stop(&flags, second);
    let third = leader.begin_update(&flags);
    assert_eq!(follower.poll(&flags), Step::Wait);
    assert!(flags.awake(third));
    let frame = leader.start_frame(&flags);
    assert_eq!(follower.poll(&flags), Step::Frame(frame));
    follower.frame_done(&flags, frame);
    let stop = leader.stop(&flags, third);
    assert_eq!(follower.poll(&flags), Step::Sleep);
    assert!(flags.done(stop));
}

#[test]
fn flags_from_an_earlier_update_never_match_a_new_frame() {
    let (mut leader, mut follower, flags) = (Leader::new(), Follower::new(), Handshake::new());
    update(&mut leader, &mut follower, &flags, 1);
    let u = leader.begin_update(&flags);
    assert!(!flags.awake(u));
    let frame = leader.start_frame(&flags);
    assert!(!flags.table_ready(frame), "frame {frame} matched a stale table flag");
}

#[test]
fn numbers_skip_zero_and_the_stop_bit_when_they_wrap() {
    let mut leader = Leader { last: STOP_BIT - 1 };
    let flags = Handshake::new();
    let update = leader.begin_update(&flags);
    assert_eq!(update, 1);
    let frame = leader.start_frame(&flags);
    assert_eq!(frame, 2);
    let stop = leader.stop(&flags, update);
    assert!(is_idle(stop) && stop & !STOP_BIT == update);
}

#[test]
fn two_threads_run_many_updates_and_end_asleep() {
    use core::sync::atomic::AtomicBool;
    let flags = Handshake::new();
    let finished = AtomicBool::new(false);
    let mut follower = Follower::new();
    let served = std::thread::scope(|s| {
        // Core 1, waking again after every sleep as if each wake were
        // spurious: it must serve each frame once whatever it sees.
        let core1 = s.spawn(|| {
            let mut served = 0u32;
            while !finished.load(Ordering::Acquire) {
                follower.woke(&flags);
                loop {
                    match follower.poll(&flags) {
                        Step::Frame(frame) => {
                            follower.table_built(&flags, frame);
                            follower.frame_done(&flags, frame);
                            served += 1;
                        }
                        Step::Wait if !finished.load(Ordering::Acquire) => std::hint::spin_loop(),
                        Step::Wait | Step::Sleep => break,
                    }
                }
            }
            served
        });
        let mut leader = Leader::new();
        let mut handed = 0u32;
        for update in 0..50u32 {
            let u = leader.begin_update(&flags);
            // Every fifth update runs no frame, like a failed power-on.
            let frames = if update % 5 == 0 { 0 } else { 4 };
            // Hand frames only to a core 1 that's awake for this update.
            let deadline = std::time::Instant::now() + std::time::Duration::from_millis(50);
            let with_core1 = frames > 0 && loop {
                if flags.awake(u) {
                    break true;
                }
                if std::time::Instant::now() > deadline {
                    break false;
                }
                std::hint::spin_loop();
            };
            if with_core1 {
                for _ in 0..frames {
                    let frame = leader.start_frame(&flags);
                    while !flags.done(frame) {
                        std::hint::spin_loop();
                    }
                    handed += 1;
                }
                let stop = leader.stop(&flags, u);
                while !flags.done(stop) {
                    std::hint::spin_loop();
                }
            } else {
                leader.stop(&flags, u);
            }
        }
        finished.store(true, Ordering::Release);
        (core1.join().unwrap_or_default(), handed)
    });
    assert_eq!(served.0, served.1);
}
