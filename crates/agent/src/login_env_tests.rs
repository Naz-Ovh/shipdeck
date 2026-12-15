use super::{DEFAULT_PATH, MARKER, choose, find_program, normalize, parse, plain};
use std::collections::BTreeMap;

#[test]
fn parse_skips_noisy_startup_and_reads_nul_separated_values() {
    let mut raw = Vec::new();
    raw.extend_from_slice(b"\x1b[32mwelcome!\x1b[0m\nnvm: now using node v22\n");
    raw.extend_from_slice(format!("\n{MARKER}\n").as_bytes());
    raw.extend_from_slice(b"HOME=/home/app\0PATH=/opt/nvm/bin:/usr/bin\0");
    raw.extend_from_slice(b"ODD=it's \"quoted\"\nand two lines\0");
    raw.extend_from_slice(b"EMPTY=\0WITH_EQUALS=a=b\0");
    raw.extend_from_slice(b"after=1\0bye=noise without equals");
    let env = parse(&raw).expect("parsed environment");
    assert_eq!(
        env.get("PATH").map(String::as_str),
        Some("/opt/nvm/bin:/usr/bin")
    );
    assert_eq!(
        env.get("ODD").map(String::as_str),
        Some("it's \"quoted\"\nand two lines")
    );
    assert_eq!(env.get("EMPTY").map(String::as_str), Some(""));
    assert_eq!(env.get("WITH_EQUALS").map(String::as_str), Some("a=b"));
    assert_eq!(env.get("after").map(String::as_str), Some("1"));
    assert!(!env.contains_key("bye"));
}

#[test]
fn parse_reports_missing_marker_or_empty_environment() {
    assert!(
        parse(b"only a banner\n")
            .expect_err("no marker")
            .contains("marker")
    );
    let empty = format!("\n{MARKER}\n\0\0trailing noise");
    assert!(
        parse(empty.as_bytes())
            .expect_err("no variables")
            .contains("exported no variables")
    );
    let no_nul = format!("\n{MARKER}\nPATH=/usr/bin");
    assert!(
        parse(no_nul.as_bytes())
            .expect_err("no complete entries")
            .contains("exported no variables")
    );
}

#[test]
fn disabled_or_failed_capture_falls_back_to_the_plain_environment() {
    let base = plain("/home/app", "app", "/bin/bash");
    assert_eq!(base.get("USER").map(String::as_str), Some("app"));
    assert_eq!(base.get("LOGNAME").map(String::as_str), Some("app"));
    assert_eq!(base.get("SHELL").map(String::as_str), Some("/bin/bash"));
    let off = choose("app", "/home/app", "/bin/bash", false, || {
        panic!("the capture must not run when shell_env is off")
    });
    assert_eq!(off.env, base);
    assert_eq!(off.fallback, None);

    let failed = choose("app", "/home/app", "/bin/bash", true, || {
        Err("failed (exit 3)".to_string())
    });
    assert_eq!(failed.env, base);
    assert_eq!(
        failed.fallback.as_deref(),
        Some("the login shell of app failed (exit 3)")
    );
}

#[test]
fn a_captured_environment_is_normalized_for_app_commands() {
    let mut captured = BTreeMap::new();
    captured.insert(
        "PATH".to_string(),
        "/home/app/.nvm/bin:/usr/bin".to_string(),
    );
    captured.insert("PM2_HOME".to_string(), "/srv/pm2".to_string());
    captured.insert("HOME".to_string(), "/elsewhere".to_string());
    captured.insert("USER".to_string(), "someone".to_string());
    captured.insert("LOGNAME".to_string(), "someone".to_string());
    captured.insert("SHELL".to_string(), "/bin/sh".to_string());
    captured.insert("NVM_DIR".to_string(), "/home/app/.nvm".to_string());
    let resolved = choose("app", "/home/app", "/bin/bash", true, move || Ok(captured));
    assert_eq!(resolved.fallback, None);
    assert_eq!(
        resolved.env.get("HOME").map(String::as_str),
        Some("/home/app")
    );
    assert_eq!(resolved.env.get("USER").map(String::as_str), Some("app"));
    assert_eq!(resolved.env.get("LOGNAME").map(String::as_str), Some("app"));
    assert_eq!(
        resolved.env.get("SHELL").map(String::as_str),
        Some("/bin/bash")
    );
    assert_eq!(
        resolved.env.get("PATH").map(String::as_str),
        Some("/home/app/.nvm/bin:/usr/bin")
    );
    assert_eq!(
        resolved.env.get("PM2_HOME").map(String::as_str),
        Some("/srv/pm2")
    );
    assert_eq!(
        resolved.env.get("NVM_DIR").map(String::as_str),
        Some("/home/app/.nvm")
    );

    let mut missing = BTreeMap::new();
    missing.insert("PATH".to_string(), String::new());
    missing.insert("PM2_HOME".to_string(), "relative".to_string());
    let normalized = normalize(missing, "/home/app", "app", "/bin/bash");
    assert_eq!(normalized.get("USER").map(String::as_str), Some("app"));
    assert_eq!(normalized.get("LOGNAME").map(String::as_str), Some("app"));
    assert_eq!(
        normalized.get("SHELL").map(String::as_str),
        Some("/bin/bash")
    );
    assert_eq!(
        normalized.get("PATH").map(String::as_str),
        Some(DEFAULT_PATH)
    );
    assert_eq!(
        normalized.get("PM2_HOME").map(String::as_str),
        Some("/home/app/.pm2")
    );
}

#[test]
fn default_path_contains_the_sbin_folders() {
    assert_eq!(
        DEFAULT_PATH,
        "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"
    );
}

#[test]
fn finds_a_program_on_the_environment_path() {
    let dir = std::env::temp_dir().join(format!("shipdeck-loginenv-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch folder");
    let tool = dir.join("pm2");
    std::fs::write(&tool, b"#!/bin/sh\n").expect("tool file");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).expect("mode");
    }
    let mut env = BTreeMap::new();
    env.insert("PATH".to_string(), dir.to_string_lossy().into_owned());
    assert_eq!(
        find_program(&env, "pm2"),
        Some(tool.to_string_lossy().into_owned())
    );
    assert_eq!(find_program(&env, "missing"), None);
    std::fs::remove_dir_all(&dir).expect("remove scratch folder");
}
