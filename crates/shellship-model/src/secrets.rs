//! Saved passwords and passphrases. The front end stores them in the desktop
//! keyring (freedesktop Secret Service: GNOME Keyring, KWallet, KeePassXC…)
//! under the attributes [`Owner::attributes`] gives.

use std::cell::RefCell;
use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::rc::Rc;

pub type LocalFuture<T> = Pin<Box<dyn Future<Output = T>>>;

/// What a saved secret belongs to.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Owner {
    /// A password or similar for one server and prompt.
    Host { host: String, prompt: String },
    /// The passphrase (or FIDO PIN) of one private key file.
    Key(String),
}

impl Owner {
    /// The Secret Service attributes: {application: shellship, host, prompt} or
    /// {application: shellship, ssh-key}.
    pub fn attributes(&self) -> HashMap<String, String> {
        let mut a = HashMap::from([("application".to_string(), "shellship".to_string())]);
        match self {
            Owner::Host { host, prompt } => {
                a.insert("host".into(), host.clone());
                a.insert("prompt".into(), prompt.clone());
            }
            Owner::Key(path) => {
                a.insert("ssh-key".into(), path.clone());
            }
        }
        a
    }

    /// Those of a secret from when ShellShip was called ShellShip. They are only read and forgotten.
    pub fn old_attributes(&self) -> HashMap<String, String> {
        let mut a = self.attributes();
        a.insert("application".into(), "shellship".into());
        if let Some(path) = a.get_mut("ssh-key") {
            *path = shellship_core::renamed::old_place(path);
        }
        a
    }

    /// The label the keyring shows.
    pub fn label(&self) -> String {
        match self {
            Owner::Host { host, .. } => format!("ShellShip: {host}"),
            Owner::Key(path) => format!("ShellShip: SSH key {path}"),
        }
    }
}

/// The desktop keyring, as the front end reaches it.
pub trait SecretStore {
    fn lookup(&self, owner: Owner) -> LocalFuture<Option<String>>;
    fn store(&self, owner: Owner, secret: String) -> LocalFuture<Result<(), String>>;
}

thread_local! {
    static STORE: RefCell<Option<Rc<dyn SecretStore>>> = const { RefCell::new(None) };
}

/// The front end's, from askpass::start.
pub(crate) fn install(store: Rc<dyn SecretStore>) {
    STORE.with(|s| s.replace(Some(store)));
}

fn store() -> Option<Rc<dyn SecretStore>> {
    STORE.with(|s| s.borrow().clone())
}

/// Save a key's passphrase, so that nobody asks for it.
pub(crate) async fn keep_for_key(key: &Path, passphrase: String) -> Result<(), String> {
    match store() {
        Some(s) => s.store(Owner::Key(key.display().to_string()), passphrase).await,
        None => Err("There is no place for passwords".into()),
    }
}

/// These files have moved: (from, to). What is saved for them goes along.
pub(crate) fn moved(files: Vec<(PathBuf, PathBuf)>) {
    let Some(s) = store() else { return };
    crate::exec::spawn_local(async move {
        for (from, to) in files {
            if let Some(p) = s.lookup(Owner::Key(from.display().to_string())).await {
                let _ = s.store(Owner::Key(to.display().to_string()), p).await;
            }
        }
    });
}
