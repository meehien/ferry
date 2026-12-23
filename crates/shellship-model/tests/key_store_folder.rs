//! The key store goes to another folder by its option, and every `ssh` finds the keys there.
//! It has a home folder of its own. On Windows that can't be, so there nothing is run.
#![cfg(unix)]

use std::path::Path;

use shellship_model::keys::KeyType;
use shellship_model::{keystore, options, rt};

fn text(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap_or_default()
}

#[test]
fn ssh_finds_the_keys_after_a_move() {
    let home = shellship_core::private::new_temp_dir("shellship-key-store").unwrap();
    // SAFETY: the only test here, and nothing else runs yet.
    unsafe {
        std::env::set_var("HOME", &home);
        std::env::set_var("XDG_RUNTIME_DIR", &home);
        std::env::set_var("SHELLSHIP_SETTINGS", home.join("settings.ini"));
    }
    let ssh = home.join(".ssh");
    std::fs::create_dir(&ssh).unwrap();
    rt::block_on(keystore::create("one".into())).unwrap();
    rt::block_on(keystore::generate(KeyType::Ed25519, "me".into())).unwrap();
    let shared = ssh.join("shellship/config");
    let key = |dir: &Path| format!("IdentityFile \"{}/id_ed25519\"", dir.display());
    assert!(text(&ssh.join("config")).contains("Include shellship/config") && text(&shared).contains(&key(&ssh.join("shellship"))), "{}", text(&shared));

    let new = home.join("my keys");
    for (folder, dir) in [("~/my keys", &new), ("", &ssh.join("shellship"))] {
        let before = keystore::list().len();
        options::set("key-store-folder", folder).unwrap();
        assert_eq!(options::get("key-store-folder").as_deref(), Some(folder));
        assert!(text(&shared).contains(&key(dir)) && dir.join("id_ed25519").exists(), "{}", text(&shared));
        assert!(keystore::state() == keystore::State::Unlocked && keystore::list().len() == before && before == 1);
        // As ssh reads it.
        let out = std::process::Command::new("ssh").arg("-F").arg(&shared).args(["-G", "box"]).output().unwrap();
        let out = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(out.contains(&format!("{}/", dir.display())) || out.contains("identityagent"), "{out}");
    }
    assert!(!new.exists());
    assert!(options::set("key-store-folder", "keys").is_err(), "not a full path");
    std::fs::remove_dir_all(&home).unwrap();
}
