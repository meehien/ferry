//! Saved passwords and passphrases. The front end stores them in the desktop
//! keyring (freedesktop Secret Service: GNOME Keyring, KWallet, KeePassXC…)
//! under the attributes [`Owner::attributes`] gives.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;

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
    /// The Secret Service attributes: {application: ferry, host, prompt} or
    /// {application: ferry, ssh-key}.
    pub fn attributes(&self) -> HashMap<String, String> {
        let mut a = HashMap::from([("application".to_string(), "ferry".to_string())]);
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

    /// The label the keyring shows.
    pub fn label(&self) -> String {
        match self {
            Owner::Host { host, .. } => format!("Ferry: {host}"),
            Owner::Key(path) => format!("Ferry: SSH key {path}"),
        }
    }
}

/// The desktop keyring, as the front end reaches it.
pub trait SecretStore {
    fn lookup(&self, owner: Owner) -> LocalFuture<Option<String>>;
    fn store(&self, owner: Owner, secret: String) -> LocalFuture<Result<(), String>>;
}
