//! Opt-in native backend smoke test. Never uses the CLI's real service/user pair.
#[path = "../src/credentials/native.rs"]
mod native;

#[test]
#[ignore = "requires an unlocked native keyring session; run explicitly before release"]
fn native_keyring_round_trip() {
    struct Cleanup(keyring_core::Entry);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = self.0.delete_credential();
        }
    }

    let unique = format!(
        "{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let entry = Cleanup(native::entry("togglcli-release-smoke", &unique).unwrap());
    assert!(matches!(
        entry.0.get_password(),
        Err(keyring_core::Error::NoEntry)
    ));
    entry.0.set_password("not-a-real-api-token").unwrap();
    let reopened = native::entry("togglcli-release-smoke", &unique).unwrap();
    assert_eq!(reopened.get_password().unwrap(), "not-a-real-api-token");
    reopened.delete_credential().unwrap();
    assert!(matches!(
        entry.0.get_password(),
        Err(keyring_core::Error::NoEntry)
    ));
}
