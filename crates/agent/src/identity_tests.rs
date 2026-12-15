use std::collections::BTreeMap;
use std::ffi::OsStr;

use super::{Account, Login, command_for, current_user, is_root, lookup, safe_user};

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
    let command = command_for(true, &login, "/usr/bin/pm2", &["jlist"], &BTreeMap::new());
    let args: Vec<String> = command
        .get_args()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    assert_eq!(command.get_program(), "runuser");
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
