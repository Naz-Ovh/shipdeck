use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use shipdeck_protocol::message::agent::{AgentCreateAppDir, AgentStaticStatus};

use super::{create_app_dir, static_status};

fn folder(name: &str) -> PathBuf {
    let suffix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    std::env::temp_dir().join(format!("shipdeck-{name}-{}-{suffix}", std::process::id()))
}

#[tokio::test]
async fn create_app_dir_makes_the_folder_for_the_operator() {
    let root = folder("app-dir");
    let result = create_app_dir(AgentCreateAppDir {
        root: root.to_string_lossy().into_owned(),
    })
    .await
    .expect("create");
    let _ = result;
    let metadata = std::fs::symlink_metadata(&root).expect("metadata");
    assert!(metadata.is_dir());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(metadata.permissions().mode() & 0o777, 0o755);
    }
    std::fs::remove_dir_all(root).expect("remove");
}

#[tokio::test]
async fn create_app_dir_refuses_a_path_outside_the_root_or_a_file() {
    let parent = folder("app-dir-parent");
    std::fs::create_dir_all(&parent).expect("parent");
    let file = parent.join("file");
    std::fs::write(&file, b"x").expect("file");
    for root in [
        "relative/folder".to_string(),
        format!("{}/../outside", parent.display()),
        file.to_string_lossy().into_owned(),
    ] {
        let result = create_app_dir(AgentCreateAppDir { root }).await;
        assert!(result.is_err());
    }
    std::fs::remove_dir_all(parent).expect("remove");
}

#[cfg(unix)]
#[tokio::test]
async fn static_status_reports_the_folder_and_current_release() {
    use std::os::unix::fs::symlink;

    let root = folder("static-status");
    let missing = static_status(AgentStaticStatus {
        root: root.to_string_lossy().into_owned(),
    })
    .await
    .expect("missing status");
    assert!(!missing.dir_exists);
    assert_eq!(missing.current, None);
    assert_eq!(missing.active, "static");

    std::fs::create_dir_all(root.join("releases/v1")).expect("release");
    symlink("releases/v1", root.join("current")).expect("current");
    let status = static_status(AgentStaticStatus {
        root: root.to_string_lossy().into_owned(),
    })
    .await
    .expect("status");
    assert!(status.dir_exists);
    assert_eq!(status.current.as_deref(), Some("v1"));
    assert_eq!(status.active, "static");
    std::fs::remove_dir_all(root).expect("remove");
}

#[tokio::test]
async fn static_status_refuses_a_path_outside_the_root() {
    let root = folder("static-refuse");
    for path in [
        "relative/folder".to_string(),
        format!("{}/../outside", root.display()),
        "/".to_string(),
    ] {
        let result = static_status(AgentStaticStatus { root: path }).await;
        assert!(result.is_err());
    }
}
