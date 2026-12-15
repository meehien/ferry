//! Saved passwords and passphrases in the desktop keyring, through the
//! freedesktop Secret Service D-Bus API (GNOME Keyring, KWallet, KeePassXC…).
//! GIO's D-Bus client does the work, so there is no extra dependency.
//! Passwords are saved per server and prompt ({application: shellship, host,
//! prompt}); key passphrases per key file ({application: shellship, ssh-key}),
//! so one saved passphrase serves every server the key opens.

use std::collections::HashMap;
use std::time::Duration;

use gtk::gio;
use gtk::glib::{Variant, VariantTy, prelude::*, variant::ObjectPath};

const BUS: &str = "org.freedesktop.secrets";
const SERVICE: &str = "/org/freedesktop/secrets";
const DEFAULT: &str = "/org/freedesktop/secrets/aliases/default";

type Res<T> = Result<T, String>;

/// What a saved secret belongs to.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Owner {
    /// A password or similar for one server and prompt.
    Host { host: String, prompt: String },
    /// The passphrase (or FIDO PIN) of one private key file.
    Key(String),
}

impl Owner {
    fn attributes(&self) -> HashMap<String, String> {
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

    fn label(&self) -> String {
        match self {
            Owner::Host { host, .. } => format!("ShellShip: {host}"),
            Owner::Key(path) => format!("ShellShip: SSH key {path}"),
        }
    }
}

async fn call(conn: &gio::DBusConnection, path: &str, iface: &str, method: &str, args: Variant, reply: &str) -> Res<Variant> {
    let ty = VariantTy::new(reply).map_err(|e| e.to_string())?;
    conn.call_future(Some(BUS), path, iface, method, Some(&args), Some(ty), gio::DBusCallFlags::NONE, 30_000)
        .await
        .map_err(|e| e.message().to_string())
}

fn path(s: &str) -> Res<ObjectPath> {
    ObjectPath::try_from(s.to_string()).map_err(|e| e.to_string())
}


/// A bus connection and a "plain" session (secrets travel over the private
/// session bus, as with libsecret's default).
async fn open() -> Res<(gio::DBusConnection, String)> {
    let conn = gio::bus_get_future(gio::BusType::Session).await.map_err(|e| e.message().to_string())?;
    let r = call(&conn, SERVICE, "org.freedesktop.Secret.Service", "OpenSession", ("plain", "".to_variant()).to_variant(), "(vo)").await?;
    let session = r.child_value(1).str().unwrap_or("/").to_string();
    Ok((conn, session))
}

pub async fn available() -> bool {
    open().await.is_ok()
}

/// Run a Secret Service prompt (unlocking a collection) and wait for it.
async fn run_prompt(conn: &gio::DBusConnection, prompt: &str) -> Res<()> {
    if prompt == "/" {
        return Ok(());
    }
    let (tx, rx) = tokio::sync::oneshot::channel::<bool>();
    let tx = std::cell::RefCell::new(Some(tx));
    #[allow(deprecated)]
    let sub = conn.signal_subscribe(Some(BUS), Some("org.freedesktop.Secret.Prompt"), Some("Completed"), Some(prompt), None, gio::DBusSignalFlags::NONE, move |_, _, _, _, _, params| {
        let dismissed = params.child_value(0).get::<bool>().unwrap_or(true);
        if let Some(tx) = tx.borrow_mut().take() {
            let _ = tx.send(!dismissed);
        }
    });
    let started = call(conn, prompt, "org.freedesktop.Secret.Prompt", "Prompt", ("",).to_variant(), "()").await;
    let ok = match started {
        Ok(_) => matches!(tokio::time::timeout(Duration::from_secs(120), rx).await, Ok(Ok(true))),
        Err(_) => false,
    };
    #[allow(deprecated)]
    conn.signal_unsubscribe(sub);
    if ok { Ok(()) } else { Err("keyring prompt dismissed".into()) }
}

/// The saved secret for an owner, if any.
pub async fn lookup(owner: &Owner) -> Option<String> {
    let r: Res<Option<String>> = async {
        let (conn, session) = open().await?;
        let found = call(&conn, SERVICE, "org.freedesktop.Secret.Service", "SearchItems", (owner.attributes(),).to_variant(), "(aoao)").await?;
        let list = |i: usize| -> Vec<String> { found.child_value(i).iter().filter_map(|v| v.str().map(String::from)).collect() };
        let (mut unlocked, locked) = (list(0), list(1));
        if unlocked.is_empty() && !locked.is_empty() {
            let objects: Vec<ObjectPath> = locked.iter().filter_map(|p| path(p).ok()).collect();
            let r = call(&conn, SERVICE, "org.freedesktop.Secret.Service", "Unlock", (objects,).to_variant(), "(aoo)").await?;
            run_prompt(&conn, r.child_value(1).str().unwrap_or("/")).await?;
            unlocked = locked;
        }
        let Some(item) = unlocked.first() else { return Ok(None) };
        let r = call(&conn, item, "org.freedesktop.Secret.Item", "GetSecret", (path(&session)?,).to_variant(), "((oayays))").await?;
        let value = r.child_value(0).child_value(2);
        Ok(Some(String::from_utf8_lossy(value.fixed_array::<u8>().map_err(|e| e.to_string())?).into_owned()))
    }
    .await;
    if let Err(e) = &r
        && std::env::var_os("SHELLSHIP_DEBUG").is_some() {
            eprintln!("shellship: keyring lookup: {e}");
        }
    r.ok().flatten()
}

/// Save (or replace) the secret for an owner in the default collection.
pub async fn store(owner: &Owner, secret: &str) -> Res<()> {
    let (conn, session) = open().await?;
    let props: HashMap<String, Variant> = HashMap::from([
        ("org.freedesktop.Secret.Item.Label".to_string(), owner.label().to_variant()),
        ("org.freedesktop.Secret.Item.Attributes".to_string(), owner.attributes().to_variant()),
    ]);
    let value = (path(&session)?, Vec::<u8>::new(), secret.as_bytes().to_vec(), "text/plain".to_string());
    let args = (props, value, true).to_variant();
    let r = call(&conn, DEFAULT, "org.freedesktop.Secret.Collection", "CreateItem", args.clone(), "(oo)").await?;
    let prompt_path = r.child_value(1).str().unwrap_or("/").to_string();
    if prompt_path != "/" {
        // The collection was locked: unlock it, then create the item.
        run_prompt(&conn, &prompt_path).await?;
        call(&conn, DEFAULT, "org.freedesktop.Secret.Collection", "CreateItem", args, "(oo)").await?;
    }
    Ok(())
}

/// Delete every item whose attributes include `attrs`.
async fn delete_matching(attrs: HashMap<String, String>) -> Res<usize> {
    let (conn, _) = open().await?;
    let found = call(&conn, SERVICE, "org.freedesktop.Secret.Service", "SearchItems", (attrs,).to_variant(), "(aoao)").await?;
    let mut n = 0;
    for i in 0..2 {
        for item in found.child_value(i).iter().filter_map(|v| v.str().map(String::from)) {
            let r = call(&conn, &item, "org.freedesktop.Secret.Item", "Delete", ().to_variant(), "(o)").await?;
            run_prompt(&conn, r.child_value(0).str().unwrap_or("/")).await?;
            n += 1;
        }
    }
    Ok(n)
}

/// Forget every saved secret for a host.
#[allow(dead_code)]
pub async fn forget(host: &str) -> Res<usize> {
    delete_matching(HashMap::from([("application".to_string(), "shellship".to_string()), ("host".to_string(), host.to_string())])).await
}

/// Forget a key's saved passphrase.
pub async fn forget_key(path: &str) -> Res<usize> {
    delete_matching(Owner::Key(path.to_string()).attributes()).await
}

/// Whether a passphrase is saved for this key.
pub async fn has_key(path: &str) -> bool {
    let r: Res<bool> = async {
        let (conn, _) = open().await?;
        let found = call(&conn, SERVICE, "org.freedesktop.Secret.Service", "SearchItems", (Owner::Key(path.to_string()).attributes(),).to_variant(), "(aoao)").await?;
        Ok((0..2).any(|i| found.child_value(i).n_children() > 0))
    }
    .await;
    r.unwrap_or(false)
}
