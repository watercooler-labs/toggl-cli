use keyring_core::{CredentialStore, Entry, Result};
use std::sync::Arc;

pub fn entry(service: &str, user: &str) -> Result<Entry> {
    Entry::new_in_store(&store()?, service, user)
}

fn store() -> Result<Arc<CredentialStore>> {
    #[cfg(target_os = "linux")]
    {
        // keyring 2 stored tokens under keyring-rs:{user}@{service}. The new
        // store uses keyring: by default, which would hide existing tokens.
        Ok(linux_keyutils_keyring_store::Store::new_with_configuration(
            &[("prefix", "keyring-rs:")].into(),
        )?)
    }
    #[cfg(target_os = "macos")]
    {
        Ok(apple_native_keyring_store::keychain::Store::new()?)
    }
    #[cfg(target_os = "ios")]
    {
        Ok(apple_native_keyring_store::protected::Store::new()?)
    }
    #[cfg(windows)]
    {
        Ok(windows_native_keyring_store::Store::new()?)
    }
    #[cfg(any(target_os = "freebsd", target_os = "openbsd"))]
    {
        Ok(dbus_secret_service_keyring_store::Store::new()?)
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "ios",
        windows,
        target_os = "freebsd",
        target_os = "openbsd"
    )))]
    {
        Err(keyring_core::Error::NoDefaultStore)
    }
}
