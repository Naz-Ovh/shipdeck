use super::{
    access_message, binary_path, launch_command, list_script, parse_protocol_probe, probe_script,
    protocol_from_message, protocol_script, version_dir,
};

#[test]
fn versioned_paths_are_fixed_under_var_lib() {
    assert_eq!(version_dir("5.2.1"), "/var/lib/shipdeck/agent/v5.2.1");
    assert_eq!(binary_path("5.2.1"), "/var/lib/shipdeck/agent/v5.2.1/agent");
}

#[test]
fn the_list_looks_only_under_the_agent_root() {
    let script = list_script();
    assert!(script.contains("root='/var/lib/shipdeck/agent'"));
    assert!(!script.contains("/opt"));
}

#[test]
fn the_probe_checks_ownership_before_running_the_binary() {
    let script = probe_script("/var/lib/shipdeck/agent/v5.2.1/agent");
    let owner = script.find("stat -c %U").expect("owner check");
    let run = script.find("--version").expect("version probe");
    assert!(owner < run);
    assert!(script.contains("[ ! -L \"$path\" ]"));
    assert!(script.contains("022"));
    assert!(script.contains("while [ \"$dir\" != / ]"));
}

#[test]
fn the_protocol_probe_checks_ownership_before_running() {
    let script = protocol_script(
        "/var/lib/shipdeck/agent/v0.10.0/agent",
        r#"{"jsonrpc":"2.0","id":1,"method":"agent/hello"}"#,
    );
    let owner = script.find("stat -c %U").expect("owner check");
    let run = script.find("--protocol").expect("protocol probe");
    assert!(owner < run);
    assert!(!script.contains("--version"));
    assert!(script.contains("agent/hello"));
    let output = std::process::Command::new("sh")
        .arg("-n")
        .arg("-c")
        .arg(&script)
        .output()
        .expect("sh runs");
    assert!(
        output.status.success(),
        "{}\n{script}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn the_protocol_probe_reads_a_flag_or_a_hello_refusal() {
    assert_eq!(parse_protocol_probe("4\n"), Some(4));
    assert_eq!(
        parse_protocol_probe(
            r#"{"jsonrpc":"2.0","id":1,"result":{"protocol":4,"version":"0.11.0"}}"#
        ),
        Some(4)
    );
    assert_eq!(
        parse_protocol_probe(
            r#"{"jsonrpc":"2.0","id":1,"error":{"code":-32008,"message":"this agent speaks protocol 3, and the engine speaks 4"}}"#
        ),
        Some(3)
    );
    assert_eq!(protocol_from_message("nothing here"), None);
}

#[test]
fn launch_uses_the_full_path_and_sudo() {
    let command = launch_command(
        "sudo -n -- ",
        "/var/lib/shipdeck/agent/v5.2.1/agent",
        "deploy",
    );
    assert!(command.starts_with("sh -c "));
    assert!(command.contains("exec sudo -n -- env"));
    assert!(command.contains("SHIPDECK_OPERATOR="));
    assert!(command.contains("deploy"));
    assert!(command.contains("/var/lib/shipdeck/agent/v5.2.1/agent"));
}

#[test]
fn launch_writes_nothing_in_the_home_folder() {
    let command = launch_command(
        "sudo -n -- ",
        "/var/lib/shipdeck/agent/v5.2.1/agent",
        "deploy",
    );
    assert!(!command.contains("OPERATOR_HOME"));
    assert!(
        !command.contains(">>"),
        "the agent writes its own log: {command}"
    );
}

#[test]
fn a_root_launch_has_no_sudo_prefix() {
    let command = launch_command("", "/var/lib/shipdeck/agent/v5.2.1/agent", "root");
    assert!(!command.contains("sudo"));
    assert!(command.contains("exec env SHIPDECK_OPERATOR="));
    assert!(command.contains("root"));
}

#[test]
fn the_upload_receiver_runs_with_root_and_the_same_identity() {
    let command = super::receiver_command(
        "sudo -n -- ",
        "/var/lib/shipdeck/agent/v5.2.1/agent",
        "deploy",
        "/tmp/.shipdeck-upload-token/pending",
    );
    assert!(command.contains("exec sudo -n -- env"));
    assert!(command.contains("SHIPDECK_OPERATOR="));
    assert!(command.contains("--receive"));
    assert!(command.contains("/tmp/.shipdeck-upload-token/pending"));
    assert!(!command.contains(">>"));
}

#[test]
fn the_access_error_says_what_is_needed_and_how_to_grant_it() {
    let message = access_message("deploy", "sudo: a password is required");
    assert!(message.starts_with("deploy cannot become root without a password"));
    assert!(message.contains("(sudo: a password is required)"));
    assert!(message.contains("echo 'deploy ALL=(ALL) NOPASSWD: ALL' > /etc/sudoers.d/deploy"));
    assert!(message.contains("visudo -c"));
    assert!(!message.contains("setup"));
    assert!(!access_message("deploy", "").contains("()"));
}

#[test]
fn a_dotted_user_gets_a_sudoers_file_sudo_reads() {
    let message = access_message("john.doe", "");
    assert!(message.contains("echo 'john.doe ALL=(ALL) NOPASSWD: ALL' > /etc/sudoers.d/john_doe"));
    assert!(message.contains("chmod 0440 /etc/sudoers.d/john_doe"));
}
