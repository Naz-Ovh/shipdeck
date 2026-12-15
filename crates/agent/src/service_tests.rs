use super::{pm2_state, run_streamed, safe_service};
use std::process::Command;

#[test]
fn reads_pm2_states_in_systemd_words() {
    let jlist = r#"[
      {"name":"api","pm2_env":{"status":"online"}},
      {"name":"api","pm2_env":{"status":"online"}},
      {"name":"web","pm2_env":{"status":"errored"}}
    ]"#;
    assert_eq!(pm2_state(jlist, "api").expect("state"), "active");
    assert_eq!(pm2_state(jlist, "web").expect("state"), "failed");
    assert_eq!(pm2_state(jlist, "none").expect("state"), "missing");
    assert!(pm2_state("not json", "api").is_err());
}

#[test]
fn a_cluster_is_up_only_when_every_instance_is() {
    let cluster = |statuses: &[&str]| {
        let items: Vec<String> = statuses
            .iter()
            .map(|status| format!(r#"{{"name":"web","pm2_env":{{"status":"{status}"}}}}"#))
            .collect();
        format!("[{}]", items.join(","))
    };
    assert_eq!(
        pm2_state(&cluster(&["online", "online"]), "web").unwrap(),
        "active"
    );
    assert_eq!(
        pm2_state(&cluster(&["online", "launching"]), "web").unwrap(),
        "activating"
    );
    assert_eq!(
        pm2_state(&cluster(&["online", "errored"]), "web").unwrap(),
        "failed"
    );
    assert_eq!(
        pm2_state(&cluster(&["stopped"]), "web").unwrap(),
        "inactive"
    );
    assert_eq!(
        pm2_state(&cluster(&["stopping"]), "web").unwrap(),
        "deactivating"
    );
}

#[test]
fn output_that_is_not_json_is_an_error_that_shows_it() {
    let noisy = ">>>> In-memory PM2 is out-of-date, do:\n[{\"name\":\"web\",\"pm2_env\":{\"status\":\"online\"}}]";
    let err = pm2_state(noisy, "web").unwrap_err();
    assert!(err.to_string().contains("did not print JSON"), "{err}");
    assert!(
        err.to_string().contains("In-memory PM2 is out-of-date"),
        "{err}"
    );
}

#[test]
fn streams_command_lines_and_keeps_the_raw_output() {
    let mut command = Command::new("sh");
    command.args(["-c", "printf 'one\\ntwo\\n'; printf 'bad\\n' >&2; exit 3"]);
    let output = run_streamed(command, None, "test").expect("run");
    assert_eq!(output.status.code(), Some(3));
    assert_eq!(String::from_utf8_lossy(&output.stdout), "one\ntwo\n");
    assert_eq!(String::from_utf8_lossy(&output.stderr), "bad\n");
}

#[test]
fn refuses_service_names_that_could_be_options() {
    assert!(safe_service("my-api"));
    assert!(safe_service("api@blue"));
    assert!(!safe_service("--all"));
    assert!(!safe_service("api;rm"));
    assert!(!safe_service(""));
}
