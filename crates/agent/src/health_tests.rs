use shipdeck_protocol::message::agent::{
    AgentHealthFetch, AgentHealthProbeRequest, AgentManager, AgentService,
};

use super::{fetch, validate_fetch, validate_probe};

fn temp_root(name: &str) -> std::path::PathBuf {
    let root = std::env::temp_dir().join(format!("shipdeck-health-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("test root");
    root
}

fn service(root: &str) -> AgentService {
    AgentService {
        root: root.to_string(),
        service: "app-api".to_string(),
        manager: AgentManager::Systemd,
        pm2_file: ".shipdeck/app-api.pm2.json".to_string(),
        user: "deploy".to_string(),
        env: std::collections::BTreeMap::new(),
        env_file: None,
    }
}

#[test]
fn fetch_requires_an_absolute_existing_root() {
    let root = temp_root("fetch-root");
    let good = root.to_string_lossy().into_owned();
    assert!(
        validate_fetch(&AgentHealthFetch {
            root: good.clone(),
            user: "deploy".into(),
            url: "http://127.0.0.1:3000/health".into(),
        })
        .is_ok()
    );
    assert!(
        validate_fetch(&AgentHealthFetch {
            root: "relative/path".into(),
            user: "deploy".into(),
            url: "http://127.0.0.1:3000/health".into(),
        })
        .is_err()
    );
    assert!(
        validate_fetch(&AgentHealthFetch {
            root: format!("{good}/../escape"),
            user: "deploy".into(),
            url: "http://127.0.0.1:3000/health".into(),
        })
        .is_err()
    );
    assert!(
        validate_fetch(&AgentHealthFetch {
            root: format!("{good}/missing"),
            user: "deploy".into(),
            url: "http://127.0.0.1:3000/health".into(),
        })
        .is_err()
    );
    std::fs::remove_dir_all(root).expect("remove root");
}

#[test]
fn fetch_checks_the_user_and_url() {
    let root = temp_root("fetch-fields");
    let good = root.to_string_lossy().into_owned();
    for user in ["", "-root", "bad;user", "bad/user"] {
        assert!(
            validate_fetch(&AgentHealthFetch {
                root: good.clone(),
                user: user.into(),
                url: "http://127.0.0.1:3000/health".into(),
            })
            .is_err(),
            "user {user:?} must be refused"
        );
    }
    for url in [
        "",
        "file:///etc/passwd",
        "ftp://example.com",
        "http://example.com/a b",
        "http://example.com/\n",
        "http://example.com/'x'",
    ] {
        assert!(
            validate_fetch(&AgentHealthFetch {
                root: good.clone(),
                user: "deploy".into(),
                url: url.into(),
            })
            .is_err(),
            "url {url:?} must be refused"
        );
    }
    assert!(
        validate_fetch(&AgentHealthFetch {
            root: good,
            user: "deploy".into(),
            url: "https://example.com/health?ready=1".into(),
        })
        .is_ok()
    );
    std::fs::remove_dir_all(root).expect("remove root");
}

#[tokio::test]
async fn fetch_refuses_bad_fields_before_running_a_client() {
    let request = AgentHealthFetch {
        root: "relative".into(),
        user: "deploy".into(),
        url: "http://127.0.0.1:3000/health".into(),
    };
    assert!(
        fetch(crate::login_env::LoginEnv::default(), request)
            .await
            .is_err()
    );
}

#[test]
fn probe_checks_service_names_users_and_paths() {
    let root = temp_root("probe-fields");
    let good = root.to_string_lossy().into_owned();
    assert!(
        validate_probe(&AgentHealthProbeRequest {
            service: service(&good),
            user: "deploy".into(),
            url: Some("http://127.0.0.1:3000/health".into()),
        })
        .is_ok()
    );
    let mut bad_service = service(&good);
    bad_service.service = "--all".into();
    assert!(
        validate_probe(&AgentHealthProbeRequest {
            service: bad_service,
            user: "deploy".into(),
            url: None,
        })
        .is_err()
    );
    let mut bad_user = service(&good);
    bad_user.user = "../root".into();
    assert!(
        validate_probe(&AgentHealthProbeRequest {
            service: bad_user,
            user: "deploy".into(),
            url: None,
        })
        .is_err()
    );
    let mut bad_pm2 = service(&good);
    bad_pm2.pm2_file = "../outside.json".into();
    assert!(
        validate_probe(&AgentHealthProbeRequest {
            service: bad_pm2,
            user: "deploy".into(),
            url: None,
        })
        .is_err()
    );
    let mut bad_env = service(&good);
    bad_env.env_file = Some("/etc/passwd".into());
    assert!(
        validate_probe(&AgentHealthProbeRequest {
            service: bad_env,
            user: "deploy".into(),
            url: None,
        })
        .is_err()
    );
    assert!(
        validate_probe(&AgentHealthProbeRequest {
            service: service(&good),
            user: "bad/user".into(),
            url: None,
        })
        .is_err()
    );
    assert!(
        validate_probe(&AgentHealthProbeRequest {
            service: service(&good),
            user: "deploy".into(),
            url: Some("file:///etc/passwd".into()),
        })
        .is_err()
    );
    std::fs::remove_dir_all(root).expect("remove root");
}

#[test]
fn reads_pm2_restarts_from_jlist() {
    let jlist = r#"[
      {"name":"api","pm2_env":{"restart_time":2}},
      {"name":"api","pm2_env":{"restart_time":3}},
      {"name":"web","pm2_env":{"restart_time":9}}
    ]"#;
    assert_eq!(super::pm2_restarts_from_jlist(jlist, "api"), Some(5));
    assert_eq!(super::pm2_restarts_from_jlist(jlist, "missing"), None);
    assert_eq!(super::pm2_restarts_from_jlist("not json", "api"), None);
}
