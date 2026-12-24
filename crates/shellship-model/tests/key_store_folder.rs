//! The key store goes to another folder by its option, and every `ssh` finds the keys there.
//! It has a home folder of its own. On Windows that can't be, so there nothing is run.
#![cfg(unix)]

use std::path::Path;

use shellship_model::keys::KeyType;
use shellship_model::vfs::Server;
use shellship_model::{keystore, offer, options, rt, sites};

fn text(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap_or_default()
}

/// Not every future can go to another thread.
fn here<T>(f: impl Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(f)
}

#[test]
fn ssh_finds_the_keys_after_a_move() {
    let home = shellship_core::private::new_temp_dir("shellship-key-store").unwrap();
    // SAFETY: the only test here, and nothing else runs yet.
    unsafe {
        std::env::set_var("HOME", &home);
        std::env::set_var("XDG_RUNTIME_DIR", &home);
        std::env::set_var("XDG_DATA_HOME", home.join("data"));
        std::env::set_var("SHELLSHIP_SETTINGS", home.join("settings.ini"));
    }
    let ssh = home.join(".ssh");
    std::fs::create_dir(&ssh).unwrap();
    rt::block_on(keystore::create("one".into())).unwrap();
    rt::block_on(keystore::generate(KeyType::Ed25519, "me".into())).unwrap();
    let (usual, shared) = (home.join("data/shellship/keys"), home.join("data/shellship/ssh-config"));
    let key_line = |dir: &Path| format!("IdentityFile \"{}/id_ed25519\"", dir.display());
    assert!(text(&ssh.join("config")).contains(&format!("Include \"{}\"", shared.display())) && text(&shared).contains(&key_line(&usual)) && !ssh.join("shellship").exists(), "{}", text(&shared));

    let new = home.join("my keys");
    // ShellShip's folder is the one with the settings.
    for (folder, kept, dir) in [("~/my keys", "my keys", &new), ("", "", &usual)] {
        let before = keystore::list().len();
        options::set("key-store-folder", folder).unwrap();
        assert_eq!(options::get("key-store-folder").as_deref(), Some(kept));
        assert!(text(&shared).contains(&key_line(dir)) && dir.join("id_ed25519").exists(), "{}", text(&shared));
        assert!(keystore::state() == keystore::State::Unlocked && keystore::list().len() == before && before == 1);
        // As ssh reads it.
        let out = std::process::Command::new("ssh").arg("-F").arg(&shared).args(["-G", "box"]).output().unwrap();
        let out = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(out.contains(&format!("{}/", dir.display())) || out.contains("identityagent"), "{out}");
    }
    assert!(!new.exists());
    // Beside the settings, and the connections go along.
    let key = usual.join("id_ed25519");
    sites::pin(&Server::new("box"), true);
    let mut site = sites::Draft::load(Some("box"));
    site.set("key-file", &key.display().to_string());
    site.save(true).unwrap();
    // One that is kept for some connections is not for every other ssh.
    offer::set_for_all(&key, false).unwrap();
    assert!(!text(&shared).contains("IdentityFile"), "{}", text(&shared));
    options::set("key-store-folder", "keys").unwrap();
    assert!(home.join("keys/id_ed25519").exists() && !key.exists());
    assert_eq!((options::get("key-store-folder").as_deref(), sites::value("box", "key-file").as_str()), (Some("keys"), "keys/id_ed25519"));
    let moved = home.join("keys/id_ed25519");
    assert!(!offer::for_all(&moved));
    offer::set_for_all(&moved, true).unwrap();
    assert!(text(&shared).contains(&key_line(&home.join("keys"))));

    // Without a master password: a key keeps its passphrase.
    keystore::turn(false).unwrap();
    options::set("key-store-folder", "other").unwrap();
    let file = home.join("work.key");
    shellship_model::keys::generate(KeyType::Ed25519, &file, "at work", "pass").unwrap();
    assert_eq!(keystore::look_at(&file), Ok(true));
    assert!(keystore::look_at(&home.join("settings.ini")).is_err());
    assert!(here(keystore::import(file.clone(), "no".into(), false)).is_err());
    let new = here(keystore::import(file.clone(), "pass".into(), false)).unwrap();
    assert!(new == home.join("other/work.key") && file.exists());
    let own = shellship_model::keys::all_keys().into_iter().find(|k| k.private == new).unwrap();
    assert!(own.own && !own.in_store && own.encrypted == Some(true) && own.comment == "at work");
    std::fs::remove_dir_all(&home).unwrap();
}
