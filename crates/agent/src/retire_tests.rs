use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use shipdeck_protocol::message::agent::{AgentManager, AgentRetireProcess};

use super::retire;
use crate::host::substituted;

fn folder(name: &str) -> PathBuf {
    let suffix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    std::env::temp_dir().join(format!("shipdeck-{name}-{}-{suffix}", std::process::id()))
}

#[tokio::test]
async fn retire_refuses_a_bad_name_path_or_user() {
    let root = folder("retire-refuse");
    std::fs::create_dir_all(&root).expect("root");
    let root_text = root.to_string_lossy().into_owned();
    let cases = [
        (
            root_text.clone(),
            "my-api",
            AgentManager::Systemd,
            "bad user",
        ),
        (root_text.clone(), "my-api", AgentManager::Pm2, "root;rm"),
        (
            root_text.clone(),
            "../evil",
            AgentManager::Systemd,
            "deploy",
        ),
        (root_text.clone(), "--all", AgentManager::Pm2, "deploy"),
        (
            format!("{}/../outside", root.display()),
            "my-api",
            AgentManager::Systemd,
            "deploy",
        ),
        (
            "relative".to_string(),
            "my-api",
            AgentManager::Systemd,
            "deploy",
        ),
    ];
    for (root, service, manager, user) in cases {
        let result = retire(
            crate::login_env::LoginEnv::default(),
            AgentRetireProcess {
                root,
                service: service.to_string(),
                manager,
                user: user.to_string(),
            },
        )
        .await;
        assert!(
            result.is_err(),
            "{service:?} / {user:?} / {manager:?} was accepted"
        );
    }
    std::fs::remove_dir_all(root).expect("remove");
}

#[test]
fn command_substitution_keeps_what_the_shell_keeps() {
    assert_eq!(substituted(b"not-found\n"), "not-found");
    assert_eq!(substituted(b"not-found\n\n"), "not-found");
    assert_eq!(substituted(b" loaded \n"), " loaded ");
    assert_eq!(substituted(b""), "");
    assert_eq!(substituted(b"\n"), "");
}
