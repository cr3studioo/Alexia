// SPDX-License-Identifier: AGPL-3.0-only
//! P7-53: the hub's keychain services come from `ALEXIA_HUB_KEYCHAIN` / `ALEXIA_V2_KEYCHAIN`,
//! read once. Each test runs its body in a child process of this binary, so the variables are
//! set before the first read. The real Windows Credential Manager; every entry written here is
//! under a test-only name and is removed.

use alexia_store::secrets;
use std::process::Command;

/// Set in the child: the test then runs its body instead of spawning.
const CHILD: &str = "ALEXIA_P7_53_CHILD";

/// Runs test `name` again in a child process with `env` set, and asserts it passed.
fn in_child(name: &str, env: &[(&str, &str)]) -> bool {
    if std::env::var_os(CHILD).is_some() {
        return true;
    }
    let out = Command::new(std::env::current_exe().unwrap())
        .args([name, "--exact", "--test-threads=1", "--nocapture"])
        .env(CHILD, "1")
        .env_remove(secrets::MEMORY_BACKEND_ENV)
        .env_remove("ALEXIA_HUB_KEYCHAIN")
        .env_remove("ALEXIA_V2_KEYCHAIN")
        .envs(env.iter().copied())
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{text}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(text.contains("1 passed"), "the child ran no test: {text}");
    false
}

/// An account no other test or person uses: `_core.v3test_p7_53_<pid>`.
fn key() -> String {
    format!("v3test_p7_53_{}", std::process::id())
}

#[test]
fn hub_service_from_env() {
    let pid = std::process::id().to_string();
    let (hub, v2) = (
        format!("alexia-test-{pid}"),
        format!("alexia-test-v2-{pid}"),
    );
    if !in_child(
        "hub_service_from_env",
        &[("ALEXIA_HUB_KEYCHAIN", &hub), ("ALEXIA_V2_KEYCHAIN", &v2)],
    ) {
        return;
    }
    let hub = std::env::var("ALEXIA_HUB_KEYCHAIN").unwrap();
    let v2 = std::env::var("ALEXIA_V2_KEYCHAIN").unwrap();
    assert_eq!(secrets::hub_service(), hub);
    assert_eq!(secrets::v2_service(), v2);

    let key = key();
    let account = format!("_core.{key}");
    let value = format!("{}{}", "not-a-", "secret");
    secrets::set("_core", &key, &value).unwrap();
    let ours = keyring::Entry::new(&hub, &account).unwrap();
    let real = keyring::Entry::new("alexia", &account).unwrap();
    let found = ours.get_password();
    let leaked = real.get_password();
    secrets::delete("_core", &key).unwrap();
    assert_eq!(found.ok().as_deref(), Some(value.as_str()));
    assert!(
        matches!(leaked, Err(keyring::Error::NoEntry)),
        "nothing is written under alexia"
    );
    assert!(matches!(ours.get_password(), Err(keyring::Error::NoEntry)));

    // v2's vault is read from ALEXIA_V2_KEYCHAIN.
    let vault = keyring::Entry::new(&v2, "_core.vault").unwrap();
    vault.set_secret(b"{\0}\0").unwrap();
    let read = secrets::read_v2_vault();
    vault.delete_credential().unwrap();
    assert_eq!(read.unwrap().as_deref(), Some(&b"{\0}\0"[..]));
}

#[test]
fn bad_service_name_falls_back() {
    if !in_child(
        "bad_service_name_falls_back",
        &[
            ("ALEXIA_HUB_KEYCHAIN", "alexia test/../x"),
            ("ALEXIA_V2_KEYCHAIN", ""),
        ],
    ) {
        return;
    }
    assert_eq!(secrets::hub_service(), "alexia");
    assert_eq!(secrets::v2_service(), "dev.alexia.app");

    let key = key();
    let value = format!("{}{}", "not-a-", "secret");
    secrets::set("_core", &key, &value).unwrap();
    let real = keyring::Entry::new("alexia", &format!("_core.{key}")).unwrap();
    let found = real.get_password();
    secrets::delete("_core", &key).unwrap();
    assert_eq!(found.ok().as_deref(), Some(value.as_str()));
    assert!(matches!(real.get_password(), Err(keyring::Error::NoEntry)));
}
