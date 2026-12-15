use std::cell::Cell;
use std::rc::Rc;

use super::super::version::{
    Action, Attempt, Choice, Connected, Installed, Version, connect_with_one_reinstall,
    release_failure_message, selection_choice,
};

fn version(text: &str) -> Version {
    Version::parse(text).expect("a version")
}

fn installed(text: &str) -> Installed {
    let version = version(text);
    Installed {
        path: format!("/var/lib/shipdeck/agent/v{text}/agent"),
        version,
        label: text.to_string(),
    }
}

#[test]
fn an_explicit_binary_beats_a_same_version_install() {
    let cli = version("0.11.0");
    let found = vec![installed("0.11.0")];
    assert!(matches!(
        selection_choice(false, &cli, &found),
        Choice::Installed(Action::Use(_))
    ));
    assert_eq!(selection_choice(true, &cli, &found), Choice::Explicit);
}

#[tokio::test]
async fn a_hello_refusal_reinstalls_exactly_once() {
    let attempts = Rc::new(Cell::new(0usize));
    let reinstalls = Rc::new(Cell::new(0usize));
    let seen_protocol: Rc<Cell<Option<u32>>> = Rc::new(Cell::new(None));
    let attempts_in = Rc::clone(&attempts);
    let reinstalls_in = Rc::clone(&reinstalls);
    let seen_in = Rc::clone(&seen_protocol);
    let outcome: Connected<&str, u32> = connect_with_one_reinstall(
        0u32,
        true,
        move |_state| {
            let attempts = Rc::clone(&attempts_in);
            async move {
                let count = attempts.get() + 1;
                attempts.set(count);
                if count == 1 {
                    Ok(Attempt::Refused { protocol: Some(3) })
                } else {
                    Ok(Attempt::Ready("connected"))
                }
            }
        },
        move |protocol| {
            let reinstalls = Rc::clone(&reinstalls_in);
            let seen = Rc::clone(&seen_in);
            async move {
                reinstalls.set(reinstalls.get() + 1);
                seen.set(protocol);
                Ok(7u32)
            }
        },
    )
    .await
    .expect("connection");
    match outcome {
        Connected::Ready(value) => assert_eq!(value, "connected"),
        Connected::Refused { .. } => panic!("expected a connection after one reinstall"),
    }
    assert_eq!(attempts.get(), 2);
    assert_eq!(reinstalls.get(), 1);
    assert_eq!(seen_protocol.get(), Some(3));
}

#[tokio::test]
async fn a_second_hello_refusal_does_not_loop() {
    let attempts = Rc::new(Cell::new(0usize));
    let reinstalls = Rc::new(Cell::new(0usize));
    let attempts_in = Rc::clone(&attempts);
    let reinstalls_in = Rc::clone(&reinstalls);
    let outcome: Connected<&str, u32> = connect_with_one_reinstall(
        0u32,
        true,
        move |_state| {
            let attempts = Rc::clone(&attempts_in);
            async move {
                attempts.set(attempts.get() + 1);
                Ok(Attempt::Refused { protocol: Some(3) })
            }
        },
        move |_protocol| {
            let reinstalls = Rc::clone(&reinstalls_in);
            async move {
                reinstalls.set(reinstalls.get() + 1);
                Ok(1u32)
            }
        },
    )
    .await
    .expect("one retry");
    assert!(matches!(
        outcome,
        Connected::Refused {
            protocol: Some(3),
            ..
        }
    ));
    assert_eq!(attempts.get(), 2);
    assert_eq!(reinstalls.get(), 1);
}

#[tokio::test]
async fn a_fresh_install_refusal_does_not_reinstall() {
    let attempts = Rc::new(Cell::new(0usize));
    let reinstalls = Rc::new(Cell::new(0usize));
    let attempts_in = Rc::clone(&attempts);
    let reinstalls_in = Rc::clone(&reinstalls);
    let outcome: Connected<&str, u32> = connect_with_one_reinstall(
        0u32,
        false,
        move |_state| {
            let attempts = Rc::clone(&attempts_in);
            async move {
                attempts.set(attempts.get() + 1);
                Ok(Attempt::Refused { protocol: Some(3) })
            }
        },
        move |_protocol| {
            let reinstalls = Rc::clone(&reinstalls_in);
            async move {
                reinstalls.set(reinstalls.get() + 1);
                Ok(1u32)
            }
        },
    )
    .await
    .expect("no retry");
    assert!(matches!(outcome, Connected::Refused { .. }));
    assert_eq!(attempts.get(), 1);
    assert_eq!(reinstalls.get(), 0);
}

#[test]
fn a_missing_release_names_both_protocols_and_the_fix() {
    let message = release_failure_message(
        Some(3),
        4,
        "0.11.0",
        "the v0.11.0 agent release could not be downloaded",
    );
    assert!(message.contains("protocol 3"), "{message}");
    assert!(message.contains("protocol 4"), "{message}");
    assert!(
        message.contains("set SHIPDECK_AGENT_BINARY to a shipdeck-agent built from this version"),
        "{message}"
    );
}
