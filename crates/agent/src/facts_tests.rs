use std::collections::BTreeMap;

use super::{content, facts_script, memory_bytes, os_name, parse_disk, quote};
use shipdeck_protocol::message::agent::{AgentManager, AgentService};

#[test]
fn parses_linux_facts_and_rejects_bad_values() {
    assert_eq!(
        os_name("ID=ubuntu\nPRETTY_NAME=\"Ubuntu Test\"\n").expect("os"),
        "Ubuntu Test"
    );
    assert!(os_name("ID=linux\n").is_err());
    let memory = "MemTotal: 1024 kB\nMemAvailable: 512 kB\n";
    assert_eq!(memory_bytes(memory, "MemTotal").expect("total"), 1_048_576);
    assert_eq!(
        memory_bytes(memory, "MemAvailable").expect("available"),
        524_288
    );
    assert!(memory_bytes("MemTotal: 9 MB\n", "MemTotal").is_err());
    assert!(memory_bytes("MemTotal: 18446744073709551615 kB\n", "MemTotal").is_err());
    assert_eq!(
        parse_disk(
            "Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/a 200 20 180 10% /\n"
        )
        .expect("disk"),
        (204_800, 184_320)
    );
    assert!(parse_disk("Filesystem\n").is_err());
}

#[test]
fn reads_the_live_content_fingerprint_from_release_json() {
    let json = r#"{"id": "v1",  "version": "1.0.0",  "git": "abc1234",  "dirty": false,  "built_at": "t",  "deployed_by": "me",  "content": "sha256:ab"}"#;
    assert_eq!(content(json).as_deref(), Some("sha256:ab"));
    // A release from before fingerprints, none at all, or a damaged file.
    assert_eq!(
        content(&json.replace(r#",  "content": "sha256:ab""#, "")),
        None
    );
    assert_eq!(content(""), None);
    assert_eq!(content("{\"content\": "), None);
}

#[test]
fn quotes_paths_and_shows_pm2_only_for_pm2() {
    assert_eq!(quote("/opt/my app"), "'/opt/my app'");
    assert_eq!(quote("/opt/it's"), "'/opt/it'\\''s'");
    let service = AgentService {
        root: "/opt/app".into(),
        service: "app".into(),
        manager: AgentManager::Pm2,
        pm2_file: ".shipdeck/app.pm2.json".into(),
        user: "deploy".into(),
        env: BTreeMap::new(),
        env_file: None,
    };
    let script = facts_script("/opt/app", Some(&service));
    assert!(script.contains("dir='/opt/app'"), "{script}");
    assert!(script.contains("pm2 -v"), "{script}");
    let mut systemd = service;
    systemd.manager = AgentManager::Systemd;
    let script = facts_script("/opt/app", Some(&systemd));
    assert!(!script.contains("pm2 -v"), "{script}");
}
