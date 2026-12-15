use super::*;

#[test]
fn reads_any_pm2_version() {
    for (version, major) in [
        ("2.10.4", 2),
        ("5.4.3", 5),
        ("6.0.14", 6),
        ("7.0.4", 7),
        ("8.0.0", 8),
    ] {
        assert_eq!(
            parse_version(&format!("{version}\n")),
            Ok((version.to_string(), major))
        );
    }
    for odd in ["", "6", "6.0", "6.0.x", "notice\n6.0.8"] {
        let err = parse_version(odd).unwrap_err();
        assert!(err.contains("did not print a version"), "{odd:?}: {err}");
    }
}
