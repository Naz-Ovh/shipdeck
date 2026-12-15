use super::{ActivationVerdict, HttpCheck, Probe};

#[test]
fn a_healthy_verdict_says_the_release_is_live_now() {
    let verdict = ActivationVerdict::Healthy {
        release: "v1.0.0-abc-20261216.120000".into(),
    };
    assert!(verdict.healthy());
    assert_eq!(
        verdict.line(),
        "the previous switch to v1.0.0-abc-20261216.120000 was not confirmed; \
         it is live and healthy now"
    );
}

#[test]
fn a_failed_verdict_names_what_failed() {
    let verdict = ActivationVerdict::Failed {
        release: "v2".into(),
        reason: "service app-api is failed".into(),
    };
    assert!(!verdict.healthy());
    assert_eq!(
        verdict.line(),
        "the previous switch to v2 was not confirmed; service app-api is failed"
    );
}

#[test]
fn a_probe_is_healthy_only_when_active_and_answered() {
    let active = |http| Probe {
        state: "active".into(),
        restarts: None,
        http,
    };
    assert!(active(HttpCheck::Ok).healthy());
    assert!(active(HttpCheck::Skipped).healthy());
    assert!(!active(HttpCheck::Failed("503".into())).healthy());
    assert!(!active(HttpCheck::NoClient).healthy());
    assert!(
        !Probe {
            state: "failed".into(),
            restarts: Some(1),
            http: HttpCheck::Ok,
        }
        .healthy()
    );
}
