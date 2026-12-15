use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::Path;

use super::{
    Account, Login, capture_command_for, command_for, current_user, find_runuser_in, is_root,
    lookup, safe_user,
};

#[test]
fn user_names_are_plain() {
    assert!(safe_user("deploy"));
    assert!(safe_user("app.user-1_2"));
    assert!(!safe_user(""));
    assert!(!safe_user("-root"));
    assert!(!safe_user("two words"));
    assert!(!safe_user("root;id"));
}

#[test]
fn the_current_user_can_be_looked_up() {
    let name = current_user().expect("current user");
    let account = lookup(&name).expect("account");
    assert_eq!(account.name, name);
    assert!(account.home.starts_with('/'));
    if is_root() {
        assert_eq!(account.uid, 0);
    }
}

#[test]
fn a_missing_user_is_an_error() {
    let err = lookup("shipdeck-no-such-user").expect_err("missing user");
    assert!(err.to_string().contains("does not exist"), "{err}");
}

#[test]
fn the_root_command_keeps_environment_values_out_of_argv() {
    let mut env = BTreeMap::new();
    env.insert("PATH".to_string(), "/opt/bin:/usr/bin".to_string());
    env.insert("API_SECRET".to_string(), "very-secret-value".to_string());
    let login = Login {
        account: Account {
            name: "deploy".to_string(),
            uid: 1000,
            gid: 1000,
            home: "/home/deploy".to_string(),
            shell: "/bin/bash".to_string(),
        },
        env,
        pm2: None,
        fallback: None,
    };
    let command = command_for(true, &login, "/usr/bin/pm2", &["jlist"], &BTreeMap::new())
        .expect("root command");
    let args: Vec<String> = command
        .get_args()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let program = command.get_program().to_string_lossy().into_owned();
    assert!(Path::new(&program).is_absolute(), "{program}");
    assert!(program.ends_with("/runuser"), "{program}");
    assert!(
        args.windows(2).any(|pair| pair == ["-u", "deploy"]),
        "{args:?}"
    );
    assert!(args.contains(&"-m".to_string()), "{args:?}");
    assert!(args.contains(&"--".to_string()), "{args:?}");
    assert!(args.contains(&"/usr/bin/pm2".to_string()), "{args:?}");
    assert!(args.contains(&"jlist".to_string()), "{args:?}");
    assert!(
        !args
            .iter()
            .any(|arg| arg.contains("very-secret-value") || arg.contains('=')),
        "{args:?}"
    );
    assert!(command.get_envs().any(|(key, value)| {
        key == OsStr::new("API_SECRET") && value == Some(OsStr::new("very-secret-value"))
    }));
    assert!(command.get_envs().any(|(key, value)| {
        key == OsStr::new("PATH") && value == Some(OsStr::new("/opt/bin:/usr/bin"))
    }));
}

#[test]
fn runuser_lookup_searches_injected_folders_in_order() {
    let root = std::env::temp_dir().join(format!("shipdeck-runuser-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let first = root.join("first");
    let second = root.join("second");
    std::fs::create_dir_all(&first).expect("first folder");
    std::fs::create_dir_all(&second).expect("second folder");
    let first_tool = first.join("runuser");
    let second_tool = second.join("runuser");
    std::fs::write(&first_tool, b"#!/bin/sh\n").expect("first tool");
    std::fs::write(&second_tool, b"#!/bin/sh\n").expect("second tool");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for tool in [&first_tool, &second_tool] {
            std::fs::set_permissions(tool, std::fs::Permissions::from_mode(0o755)).expect("mode");
        }
    }
    assert_eq!(
        find_runuser_in(&[first.clone(), second.clone()]).expect("first lookup"),
        first_tool
    );
    std::fs::remove_file(&first_tool).expect("remove first tool");
    assert_eq!(
        find_runuser_in(&[first.clone(), second.clone()]).expect("second lookup"),
        second_tool
    );
    std::fs::remove_file(&second_tool).expect("remove second tool");
    let err = find_runuser_in(&[first.clone(), second.clone()]).expect_err("missing runuser");
    for dir in [&first, &second] {
        assert!(
            err.contains(&dir.join("runuser").display().to_string()),
            "{err}"
        );
    }
    std::fs::remove_dir_all(&root).expect("remove scratch folder");
}

#[test]
fn capture_command_uses_absolute_runuser_with_login_shell_args() {
    let account = Account {
        name: "deploy".to_string(),
        uid: 1000,
        gid: 1000,
        home: "/home/deploy".to_string(),
        shell: "/bin/bash".to_string(),
    };
    let command = capture_command_for(true, &account).expect("capture command");
    let program = command.get_program().to_string_lossy().into_owned();
    assert!(Path::new(&program).is_absolute(), "{program}");
    assert!(program.ends_with("/runuser"), "{program}");
    let args: Vec<String> = command
        .get_args()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        &args[..8],
        ["-u", "deploy", "-m", "--", "/bin/bash", "-i", "-l", "-c"]
    );
    assert_eq!(args.len(), 9);
    assert_eq!(args[8], crate::login_env::CAPTURE);
    assert!(command.get_envs().any(|(key, value)| {
        key == OsStr::new("PATH") && value == Some(OsStr::new(crate::login_env::DEFAULT_PATH))
    }));
}
