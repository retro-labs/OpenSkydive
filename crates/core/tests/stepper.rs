// SPDX-License-Identifier: GPL-3.0-only

use openskydive_core::{DesktopAction, Progress, Stepper};

const DOWN: DesktopAction = DesktopAction::ScrollDown;
const UP: DesktopAction = DesktopAction::ScrollUp;

#[test]
fn each_step_waits_for_the_previous_one_to_move_the_target() {
    let mut stepper = Stepper::default();
    stepper.start(DOWN, 3);
    let first = stepper.take().unwrap();
    assert_eq!(first.action, DOWN);
    assert_eq!(stepper.take(), None);
    assert_eq!(stepper.finish(first, true), Progress::More);
    let second = stepper.take().unwrap();
    assert_eq!(stepper.finish(second, true), Progress::More);
    let third = stepper.take().unwrap();
    assert_eq!(stepper.finish(third, true), Progress::Done(3));
    assert_eq!(stepper.take(), None);
}

#[test]
fn a_step_that_moves_nothing_ends_the_run() {
    let mut stepper = Stepper::default();
    stepper.start(DOWN, 5);
    let first = stepper.take().unwrap();
    stepper.finish(first, true);
    let second = stepper.take().unwrap();
    assert_eq!(stepper.finish(second, false), Progress::Halted(1));
    assert_eq!(stepper.take(), None);
}

#[test]
fn a_pause_holds_the_next_step_and_lets_the_one_under_way_finish() {
    let mut stepper = Stepper::default();
    stepper.start(DOWN, 3);
    let first = stepper.take().unwrap();
    stepper.pause();
    assert_eq!(stepper.finish(first, true), Progress::More);
    assert!(stepper.held());
    assert_eq!(stepper.take(), None);
    stepper.resume();
    assert!(!stepper.held() && stepper.take().is_some());
}

#[test]
fn a_step_counts_once_and_never_after_its_run_was_cancelled_or_replaced() {
    let mut stepper = Stepper::default();
    stepper.start(DOWN, 3);
    let first = stepper.take().unwrap();
    assert_eq!(stepper.finish(first, true), Progress::More);
    assert_eq!(stepper.finish(first, true), Progress::Stale);

    let second = stepper.take().unwrap();
    assert!(stepper.cancel());
    assert_eq!(stepper.finish(second, true), Progress::Stale);
    assert!(!stepper.cancel());

    stepper.start(DOWN, 2);
    let old = stepper.take().unwrap();
    stepper.start(UP, 2);
    assert_eq!(stepper.finish(old, true), Progress::Stale);
    let new = stepper.take().unwrap();
    assert_eq!((new.action, stepper.finish(new, true)), (UP, Progress::More));
}
