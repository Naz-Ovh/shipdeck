use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::Result;
use shipdeck_protocol::connection::{Connection, Error, Incoming};
use shipdeck_protocol::message::agent::{
    AgentCommandEnded, AgentCommandLease, AgentCommandLeaseStatus, AgentCommandLine,
    AgentCommandStream, AgentHello, AgentHelloResult, AgentRunCommand, AgentRunView, AgentShutdown,
    COMMAND_ENDED, COMMAND_LEASE, COMMAND_LINE, HELLO, PROTOCOL, RUN_COMMAND, SHUTDOWN,
};
use tokio::io::duplex;
use tokio::task::JoinHandle;

use crate::serve::serve;

fn pair() -> (Connection, JoinHandle<Result<()>>) {
    let (client_write, server_read) = duplex(64 * 1024);
    let (server_write, client_read) = duplex(64 * 1024);
    let server = tokio::spawn(serve(server_read, server_write));
    (Connection::start(client_read, client_write), server)
}

async fn hello_without_login_shell(client: &Connection) {
    let answer: AgentHelloResult = client
        .request(
            HELLO,
            &AgentHello {
                protocol: PROTOCOL,
                version: "0.0.0".into(),
                shell_env: false,
            },
        )
        .await
        .expect("hello");
    assert_eq!(answer.protocol, PROTOCOL);
}

async fn shutdown(client: &Connection, server: JoinHandle<Result<()>>) {
    let _: AgentShutdown = client
        .request(SHUTDOWN, &AgentShutdown {})
        .await
        .expect("shutdown");
    server.await.expect("server task").expect("clean exit");
}

fn temp_root(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "shipdeck-run-{label}-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).expect("temp root");
    root
}

fn current_user() -> String {
    crate::identity::current_user().expect("current user")
}

fn request(root: &Path, user: &str, command: &str) -> AgentRunCommand {
    let root = root.to_string_lossy().into_owned();
    AgentRunCommand {
        dir: root.clone(),
        root,
        user: user.to_string(),
        command: command.to_string(),
        process_env: BTreeMap::new(),
        env_file: None,
        vars: BTreeMap::new(),
    }
}

struct RunOutput {
    lines: Vec<AgentCommandLine>,
    ended: AgentCommandEnded,
}

async fn collect(client: &mut Connection, run: u64) -> RunOutput {
    let mut lines = Vec::new();
    loop {
        let incoming = tokio::time::timeout(Duration::from_secs(10), client.recv())
            .await
            .expect("a notification in time");
        match incoming {
            Some(Incoming::Other {
                id: None,
                method,
                params,
            }) if method == COMMAND_LINE => {
                let line: AgentCommandLine = serde_json::from_value(params).expect("command line");
                assert_eq!(line.run, run);
                lines.push(line);
            }
            Some(Incoming::Other {
                id: None,
                method,
                params,
            }) if method == COMMAND_ENDED => {
                let ended: AgentCommandEnded =
                    serde_json::from_value(params).expect("command ended");
                assert_eq!(ended.run, run);
                return RunOutput { lines, ended };
            }
            Some(other) => panic!("unexpected agent message: {other:?}"),
            None => panic!("the agent connection ended before the command finished"),
        }
    }
}

async fn run(client: &mut Connection, asked: &AgentRunCommand) -> RunOutput {
    let view: AgentRunView = client
        .request(RUN_COMMAND, asked)
        .await
        .expect("run command");
    collect(client, view.run).await
}

#[tokio::test]
async fn applies_process_env_then_the_env_file_then_vars_without_expansion() {
    let (mut client, server) = pair();
    hello_without_login_shell(&client).await;
    let root = temp_root("env-order");
    let user = current_user();
    let env_file = root.join("app.env");
    std::fs::write(
        &env_file,
        "# comment\n; other\nA=from_file\nexport B=\"two words\"\nC='$HOME'\nD=from_file\n",
    )
    .expect("env file");
    let mut asked = request(
        &root,
        &user,
        "printf '%s|%s|%s|%s|%s|%s\\n' \"$A\" \"$B\" \"$C\" \"$D\" \"$E\" \"$F\"",
    );
    asked.process_env.insert("A".into(), "from_process".into());
    asked.process_env.insert("B".into(), "from_process".into());
    asked.process_env.insert("D".into(), "from_process".into());
    asked.process_env.insert("E".into(), "from_process".into());
    asked.process_env.insert("F".into(), "from_process".into());
    asked.env_file = Some(env_file.to_string_lossy().into_owned());
    asked.vars.insert("D".into(), "from_vars".into());
    asked.vars.insert("E".into(), "from_vars".into());
    let out = run(&mut client, &asked).await;
    assert_eq!(out.ended.code, Some(0), "{:?}", out.ended.error);
    assert!(out.ended.error.is_none());
    let stdout: Vec<&str> = out
        .lines
        .iter()
        .filter(|line| line.stream == AgentCommandStream::Stdout)
        .map(|line| line.line.as_str())
        .collect();
    assert_eq!(
        stdout,
        ["from_file|two words|$HOME|from_vars|from_vars|from_process"]
    );
    shutdown(&client, server).await;
    std::fs::remove_dir_all(root).expect("remove temp root");
}

#[tokio::test]
async fn runs_in_the_requested_folder() {
    let (mut client, server) = pair();
    hello_without_login_shell(&client).await;
    let root = temp_root("work-dir");
    let work = root.join("releases/v1");
    std::fs::create_dir_all(&work).expect("work folder");
    let user = current_user();
    let mut asked = request(&root, &user, "pwd");
    asked.dir = work.to_string_lossy().into_owned();
    let out = run(&mut client, &asked).await;
    assert_eq!(out.ended.code, Some(0));
    let stdout: Vec<&str> = out
        .lines
        .iter()
        .filter(|line| line.stream == AgentCommandStream::Stdout)
        .map(|line| line.line.as_str())
        .collect();
    assert_eq!(
        stdout,
        [std::fs::canonicalize(&work)
            .expect("canonical work folder")
            .to_string_lossy()]
    );
    shutdown(&client, server).await;
    std::fs::remove_dir_all(root).expect("remove temp root");
}

#[tokio::test]
async fn refuses_paths_outside_the_root() {
    let (client, server) = pair();
    hello_without_login_shell(&client).await;
    let root = temp_root("escape-root");
    let outside = temp_root("escape-outside");
    let user = current_user();
    let mut dir_escape = request(&root, &user, "true");
    dir_escape.dir = outside.to_string_lossy().into_owned();
    let err = client
        .request::<_, AgentRunView>(RUN_COMMAND, &dir_escape)
        .await
        .expect_err("a dir outside root");
    assert!(matches!(err, Error::Rpc(_)), "{err}");
    let mut file_escape = request(&root, &user, "true");
    file_escape.env_file = Some(outside.join("secret.env").to_string_lossy().into_owned());
    let err = client
        .request::<_, AgentRunView>(RUN_COMMAND, &file_escape)
        .await
        .expect_err("an env file outside root");
    assert!(matches!(err, Error::Rpc(_)), "{err}");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside, root.join("link")).expect("symlink");
        let mut link_escape = request(&root, &user, "true");
        link_escape.dir = root.join("link").to_string_lossy().into_owned();
        let err = client
            .request::<_, AgentRunView>(RUN_COMMAND, &link_escape)
            .await
            .expect_err("a symlinked dir outside root");
        assert!(matches!(err, Error::Rpc(_)), "{err}");
    }
    shutdown(&client, server).await;
    std::fs::remove_dir_all(root).expect("remove temp root");
    std::fs::remove_dir_all(outside).expect("remove outside");
}

#[tokio::test]
async fn refuses_an_empty_or_bad_user() {
    let (client, server) = pair();
    hello_without_login_shell(&client).await;
    let root = temp_root("bad-user");
    let marker = root.join("ran");
    let command = format!("touch '{}'", marker.display());
    for bad in ["", "-root", "two words", "root;id", "shipdeck-no-such-user"] {
        let asked = request(&root, bad, &command);
        let err = client
            .request::<_, AgentRunView>(RUN_COMMAND, &asked)
            .await
            .expect_err("a bad user");
        assert!(matches!(err, Error::Rpc(_)), "{bad:?}: {err}");
    }
    assert!(!marker.exists());
    shutdown(&client, server).await;
    std::fs::remove_dir_all(root).expect("remove temp root");
}

#[tokio::test]
async fn reports_stdout_stderr_lines_and_the_exit_code() {
    let (mut client, server) = pair();
    hello_without_login_shell(&client).await;
    let root = temp_root("exit-code");
    let user = current_user();
    let asked = request(
        &root,
        &user,
        "printf 'out-line\\n'; printf 'err-line\\n' >&2; exit 7",
    );
    let out = run(&mut client, &asked).await;
    assert_eq!(out.ended.code, Some(7));
    assert!(out.ended.error.is_none());
    assert!(
        out.lines
            .iter()
            .any(|line| line.stream == AgentCommandStream::Stdout && line.line == "out-line"),
        "{:?}",
        out.lines
    );
    assert!(
        out.lines
            .iter()
            .any(|line| line.stream == AgentCommandStream::Stderr && line.line == "err-line"),
        "{:?}",
        out.lines
    );
    assert!(!root.join(".shipdeck.command").exists());
    shutdown(&client, server).await;
    std::fs::remove_dir_all(root).expect("remove temp root");
}

#[tokio::test]
async fn the_lease_checks_the_token_in_the_process_environment() {
    let (client, server) = pair();
    hello_without_login_shell(&client).await;
    let root = temp_root("lease-token");
    let lease = AgentCommandLease {
        root: root.to_string_lossy().into_owned(),
    };
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let token = format!("shipdeck-test-{}-{nanos}", std::process::id());
    let lease_file = root.join(".shipdeck.command");
    std::fs::write(
        &lease_file,
        format!(
            "4294967295 {token}
"
        ),
    )
    .expect("stale lease");
    let status: AgentCommandLeaseStatus =
        client.request(COMMAND_LEASE, &lease).await.expect("lease");
    assert!(!status.active);
    assert!(!lease_file.exists());

    let mut child = std::process::Command::new("sleep")
        .arg("5")
        .env("SHIPDECK_COMMAND_LEASE", &token)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("sleep child");
    std::fs::write(
        &lease_file,
        format!(
            "4294967295 {token}
"
        ),
    )
    .expect("live lease");
    let status: AgentCommandLeaseStatus =
        client.request(COMMAND_LEASE, &lease).await.expect("lease");
    assert!(status.active);
    assert!(lease_file.exists());

    child.kill().expect("kill sleep");
    child.wait().expect("wait sleep");
    let status: AgentCommandLeaseStatus =
        client.request(COMMAND_LEASE, &lease).await.expect("lease");
    assert!(!status.active);
    assert!(!lease_file.exists());
    shutdown(&client, server).await;
    std::fs::remove_dir_all(root).expect("remove temp root");
}

#[tokio::test]
async fn the_lease_tracks_a_running_command_and_a_stale_file_is_cleared() {
    let (mut client, server) = pair();
    hello_without_login_shell(&client).await;
    let root = temp_root("lease");
    let user = current_user();
    let lease = AgentCommandLease {
        root: root.to_string_lossy().into_owned(),
    };
    let status: AgentCommandLeaseStatus =
        client.request(COMMAND_LEASE, &lease).await.expect("lease");
    assert!(!status.active);
    let asked = request(&root, &user, "sleep 0.4");
    let view: AgentRunView = client
        .request(RUN_COMMAND, &asked)
        .await
        .expect("run command");
    let status: AgentCommandLeaseStatus =
        client.request(COMMAND_LEASE, &lease).await.expect("lease");
    assert!(status.active);
    let out = collect(&mut client, view.run).await;
    assert_eq!(out.ended.code, Some(0));
    let status: AgentCommandLeaseStatus =
        client.request(COMMAND_LEASE, &lease).await.expect("lease");
    assert!(!status.active);
    assert!(!root.join(".shipdeck.command").exists());
    std::fs::write(root.join(".shipdeck.command"), "4294967295 stale\n").expect("stale lease");
    let status: AgentCommandLeaseStatus =
        client.request(COMMAND_LEASE, &lease).await.expect("lease");
    assert!(!status.active);
    assert!(!root.join(".shipdeck.command").exists());
    shutdown(&client, server).await;
    std::fs::remove_dir_all(root).expect("remove temp root");
}
