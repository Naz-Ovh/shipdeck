use super::{download_body, install_script, upload_body};

const PROTOCOL: u32 = 4;

fn download_script(label: &str) -> String {
    install_script(
        &download_body("x86_64-unknown-linux-gnu"),
        Some(label),
        PROTOCOL,
    )
}

fn upload_script() -> String {
    install_script(
        &upload_body("/tmp/private/agent.partial", "abc123"),
        None,
        PROTOCOL,
    )
}

#[test]
fn the_installer_runs_as_root_inside_one_lock() {
    let script = download_script("5.2.1");
    let root = script.find("id -u").expect("root check");
    let lock = script.find("flock -x 9").expect("lock");
    let download = script.find("curl -fsSL").expect("download");
    assert!(root < lock && lock < download);
    assert!(script.contains("umask 022"));
    assert!(script.contains("trap cleanup EXIT"));
    assert!(script.contains(".install.lock.d"));
    assert!(script.contains("holds_dir_lock=yes"));
    assert!(script.contains("secure=no"));
    assert!(script.contains("base=$(dirname \"$parent\")"));
    assert!(script.contains("must not be writable by group or other"));
}

#[test]
fn the_installer_verifies_before_publishing() {
    let script = download_script("5.2.1");
    let checksum = script
        .find("does not match its checksum")
        .expect("checksum");
    let version = script
        .find("does not report version")
        .expect("version check");
    let protocol = script
        .find("the agent speaks protocol")
        .expect("protocol check");
    let rename = script
        .find("mv \"$stage/publish\" \"$target\"")
        .expect("rename");
    assert!(checksum < version && version < protocol && protocol < rename);
    assert!(script.contains("v5.2.1"));
    assert!(script.contains("sha256sum"));
    assert!(script.contains("tar -xzf"));
}

#[test]
fn the_installer_reuses_only_a_matching_version_and_protocol() {
    let script = download_script("5.2.1");
    let reuse = script
        .find("shipdeck-agent $version")
        .expect("version reuse check");
    let protocol = script
        .find("--protocol </dev/null")
        .expect("protocol reuse check");
    assert!(reuse < protocol);
    assert!(script.contains("= \"$protocol\""));
}

#[test]
fn the_installer_replaces_and_cleans_versioned_directories() {
    let script = download_script("5.2.1");
    assert!(script.contains("rm -rf -- \"$target\""));
    assert!(script.contains("for old in \"$root\"/v*"));
    assert!(script.contains("\"$root\"/v*) rm -rf -- \"$old\""));
    assert!(script.contains("root='/var/lib/shipdeck/agent'"));
}

#[test]
fn the_archive_paths_and_links_are_checked() {
    let script = download_body("x86_64-unknown-linux-gnu");
    assert!(script.contains("tar -tzf"));
    assert!(script.contains(r"/^\// || /(^|\/)\.\.(\/|$)/"));
    assert!(script.contains("tar -tvzf"));
    assert!(script.contains("holds a link or special file"));
    assert!(script.contains("find \"$stage/unpack\" -type l"));
}

#[test]
fn the_release_asset_and_its_checksum_are_fixed() {
    let script = download_body("x86_64-unknown-linux-gnu");
    assert!(script.contains("https://github.com/Naz-Ovh/shipdeck/releases/download/v"));
    assert!(script.contains("shipdeck-agent-x86_64-unknown-linux-gnu.tar.gz"));
    assert!(script.contains("shipdeck-agent-x86_64-unknown-linux-gnu.tar.gz.sha256"));
}

#[test]
fn a_development_binary_is_copied_before_it_is_checked_or_run() {
    let script = upload_script();
    let copy = script
        .find("install -m 0755 -o root -g root")
        .expect("copy");
    let hash = script
        .find("sha256sum \"$stage/publish/agent\"")
        .expect("hash");
    let run = script.rfind("--version").expect("version probe");
    assert!(copy < hash && hash < run);
    assert!(!script.contains("\"/tmp/private/agent.partial\" --version"));
    assert!(script.contains("checksum did not match"));
}

#[test]
fn the_installer_scripts_are_valid_sh() {
    for script in [download_script("5.2.1"), upload_script()] {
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
}

#[test]
fn an_explicit_binary_always_replaces_a_same_version_install() {
    let script = upload_script();
    assert!(script.contains("--protocol"));
    assert!(script.contains("the agent speaks protocol"));
    assert!(script.contains("version=${out#shipdeck-agent }"));
    assert!(script.contains("target=\"$root/v$version\""));
    assert!(script.contains("rm -rf -- \"$target\""));
    assert!(
        !script.contains("exit 0"),
        "explicit binary must not reuse an installed agent: {script}"
    );
}
