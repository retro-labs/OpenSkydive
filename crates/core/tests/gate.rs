// SPDX-License-Identifier: GPL-3.0-only

use openskydive_core::{DesktopAction, DesktopGate, DesktopIntent};
use serde::Deserialize;

fn intent(action: DesktopAction) -> DesktopIntent {
    DesktopIntent::new("one", action)
}

#[test]
fn guidance_disallows_input_and_restricts_coordinates() {
    let mut gate = DesktopGate::default();
    gate.bind("one");
    let highlight = DesktopIntent {
        x: Some(0.4),
        y: Some(0.9),
        ..intent(DesktopAction::Highlight)
    };
    assert!(!gate.propose(&intent(DesktopAction::Click)));
    assert!(gate.propose(&highlight));
    assert_eq!(gate.pending(), None);
}

#[test]
fn stop_or_rebinding_invalidates_pending_input_and_sharing() {
    let click = intent(DesktopAction::Click);
    let mut gate = DesktopGate::default();
    gate.bind("one");
    gate.share(true);
    assert!(gate.claim("local"));
    assert!(!gate.claim("other"));
    gate.enable_input(true);
    assert!(gate.propose(&click));
    gate.stop();
    assert!(!gate.authorized("local"));
    assert_eq!(gate.pending(), None);

    gate.bind("two");
    gate.enable_input(true);
    assert!(!gate.propose(&click));
    assert!(!gate.consume(&click));
}

#[test]
fn confirmation_only_consumes_one_unchanged_action() {
    let click = intent(DesktopAction::Click);
    let mut gate = DesktopGate::default();
    gate.bind("one");
    gate.enable_input(true);
    assert!(gate.propose(&click));
    assert!(!gate.propose(&intent(DesktopAction::ScrollDown)));
    assert!(!gate.consume(&intent(DesktopAction::ScrollUp)));
    assert!(gate.consume(&click));
    assert!(!gate.consume(&click));
    assert_eq!(gate.target(), None);
}

#[derive(Deserialize)]
struct Sample {
    valid: bool,
    value: serde_json::Value,
}

#[derive(Deserialize)]
struct Samples {
    intent: Vec<Sample>,
}

/// The same samples are checked against the JSON schema by the Node.js tests.
#[test]
fn intent_validity_agrees_with_the_protocol_samples() {
    let samples: Samples = serde_json::from_str(include_str!("../../../protocol/samples.json")).unwrap();
    assert!(!samples.intent.is_empty());
    for sample in samples.intent {
        let parsed = serde_json::from_value::<DesktopIntent>(sample.value.clone());
        assert_eq!(
            parsed.is_ok_and(|intent| intent.valid()),
            sample.valid,
            "{}",
            sample.value
        );
    }
}
