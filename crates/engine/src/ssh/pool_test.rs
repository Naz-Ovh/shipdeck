use super::*;

#[test]
fn shell_env_reaches_the_agent_for_every_config_and_flag() {
    assert!(shell_env_enabled(true, true));
    assert!(!shell_env_enabled(true, false));
    assert!(!shell_env_enabled(false, true));
    assert!(!shell_env_enabled(false, false));
}
