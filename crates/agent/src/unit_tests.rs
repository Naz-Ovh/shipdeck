use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use shipdeck_protocol::message::agent::AgentInstallUnit;

use super::{install, safe_unit_name, write_unit};

fn folder(name: &str) -> PathBuf {
    let suffix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    std::env::temp_dir().join(format!("shipdeck-{name}-{}-{suffix}", std::process::id()))
}

#[test]
fn unit_names_follow_the_engine_rule() {
    for good in ["my-api", "api@blue", "web_1.2"] {
        assert!(safe_unit_name(good), "{good} was refused");
    }
    for bad in [
        "",
        "../evil",
        "api;rm",
        "my service",
        "--all",
        ".hidden",
        "123",
    ] {
        assert!(!safe_unit_name(bad), "{bad} was accepted");
    }
}

#[tokio::test]
async fn install_refuses_a_bad_name_or_a_path_outside_the_root() {
    let root = folder("unit-refuse");
    std::fs::create_dir_all(&root).expect("root");
    let root_text = root.to_string_lossy().into_owned();
    for name in ["../evil", "--all", "bad;name", ""] {
        let result = install(AgentInstallUnit {
            root: root_text.clone(),
            name: name.to_string(),
            unit: "[Unit]\n".to_string(),
        })
        .await;
        assert!(result.is_err(), "unit name {name:?} was accepted");
    }
    let result = install(AgentInstallUnit {
        root: format!("{}/../outside", root.display()),
        name: "my-api".to_string(),
        unit: "[Unit]\n".to_string(),
    })
    .await;
    assert!(result.is_err());
    std::fs::remove_dir_all(root).expect("remove");
}

#[test]
fn writes_the_unit_atomically_with_mode_0644() {
    let dir = folder("unit-write");
    std::fs::create_dir_all(&dir).expect("dir");
    write_unit(&dir, "my-api", "[Unit]\nDescription=test\n", "token").expect("write");
    let path = dir.join("my-api.service");
    assert_eq!(
        std::fs::read_to_string(&path).expect("read"),
        "[Unit]\nDescription=test\n"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&path)
                .expect("metadata")
                .permissions()
                .mode()
                & 0o777,
            0o644
        );
    }
    let names: Vec<String> = std::fs::read_dir(&dir)
        .expect("dir")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert_eq!(names, ["my-api.service"]);
    write_unit(&dir, "my-api", "second\n", "another").expect("replace");
    assert_eq!(std::fs::read_to_string(&path).expect("read"), "second\n");
    std::fs::remove_dir_all(dir).expect("remove");
}
