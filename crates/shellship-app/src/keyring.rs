//! Saved passwords and passphrases in the desktop keyring, through the freedesktop Secret Service D-Bus API (GNOME Keyring,
//! KWallet, KeePassXC...). GIO's D-Bus client does the work. Passwords are saved per server and question ({application:
//! shellship, host, prompt}), passphrases per key file ({application: shellship, ssh-key}), so one serves every server that
//! the key opens. All of it waits for answers, and is called beside the main thread.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gtk::glib::{self, Variant, VariantTy, prelude::*, variant::ObjectPath};
use gtk::gio;
use shellship_ui::system::Owner;

const BUS: &str = "org.freedesktop.secrets";
const SERVICE: &str = "/org/freedesktop/secrets";
const DEFAULT: &str = "/org/freedesktop/secrets/aliases/default";

type Res<T> = Result<T, String>;
type Attributes = HashMap<String, String>;

fn plain(prompt: &str) -> &str {
    prompt.trim().trim_end_matches(':')
}

struct Session {
    bus: gio::DBusConnection,
    path: String,
}

fn object(s: &str) -> Res<ObjectPath> {
    ObjectPath::try_from(s.to_string()).map_err(|e| e.to_string())
}

fn paths(v: &Variant) -> Vec<String> {
    v.iter().filter_map(|v| v.str().map(String::from)).collect()
}

impl Session {
    /// A "plain" session: secrets travel over the private session bus, as with libsecret.
    fn open() -> Res<Session> {
        let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).map_err(|e| e.message().to_string())?;
        let mut s = Session { bus, path: String::new() };
        let r = s.call(SERVICE, "Service", "OpenSession", &("plain", "".to_variant()).to_variant(), "(vo)")?;
        s.path = r.child_value(1).str().unwrap_or("/").to_string();
        Ok(s)
    }

    fn call(&self, path: &str, of: &str, method: &str, args: &Variant, reply: &str) -> Res<Variant> {
        self.call_of(path, &format!("org.freedesktop.Secret.{of}"), method, args, reply)
    }

    fn call_of(&self, path: &str, of: &str, method: &str, args: &Variant, reply: &str) -> Res<Variant> {
        let reply = VariantTy::new(reply).map_err(|e| e.to_string())?;
        self.bus.call_sync(Some(BUS), path, of, method, Some(args), Some(reply), gio::DBusCallFlags::NONE, 30_000, gio::Cancellable::NONE).map_err(|e| e.message().to_string())
    }

    /// Let the keyring ask (to unlock it), and wait for the answer.
    fn prompt(&self, prompt: &str) -> Res<()> {
        if prompt == "/" {
            return Ok(());
        }
        let context = glib::MainContext::new();
        let done = context.with_thread_default(|| {
            let (wait, done) = (glib::MainLoop::new(Some(&context), false), Rc::new(Cell::new(false)));
            let (w, d) = (wait.clone(), done.clone());
            let signal = self.bus.subscribe_to_signal(Some(BUS), Some("org.freedesktop.Secret.Prompt"), Some("Completed"), Some(prompt), None, gio::DBusSignalFlags::NONE, move |s| {
                d.set(!s.parameters.child_value(0).get::<bool>().unwrap_or(true));
                w.quit();
            });
            self.call(prompt, "Prompt", "Prompt", &("",).to_variant(), "()")?;
            // Nobody may be there to answer.
            let w = wait.clone();
            let end = glib::timeout_source_new(Duration::from_secs(120), None, glib::Priority::DEFAULT, move || {
                w.quit();
                glib::ControlFlow::Break
            });
            end.attach(Some(&context));
            wait.run();
            end.destroy();
            drop(signal);
            Ok(done.get())
        });
        match done.map_err(|e| e.to_string())? {
            Ok(true) => Ok(()),
            Ok(false) => Err("the keyring stays locked".into()),
            Err(e) => Err(e),
        }
    }

    /// Its entries, unlocked.
    fn find(&self, owner: &Owner) -> Res<Vec<String>> {
        // Older entries have the question without its colon.
        let mut all = owner.attributes();
        let asked = all.remove("prompt");
        let found = self.call(SERVICE, "Service", "SearchItems", &(all,).to_variant(), "(aoao)")?;
        let mine = |item: &String| {
            let Some(prompt) = &asked else { return true };
            let r = self.call_of(item, "org.freedesktop.DBus.Properties", "Get", &("org.freedesktop.Secret.Item", "Attributes").to_variant(), "(v)");
            let all = r.ok().and_then(|r| r.child_value(0).as_variant()?.get::<Attributes>()).unwrap_or_default();
            all.get("prompt").is_some_and(|p| plain(p) == plain(prompt))
        };
        let [mut open, locked] = [0, 1].map(|n| paths(&found.child_value(n)).into_iter().filter(mine).collect::<Vec<_>>());
        if open.is_empty() && !locked.is_empty() {
            let objects = locked.iter().map(|p| object(p)).collect::<Res<Vec<_>>>()?;
            let r = self.call(SERVICE, "Service", "Unlock", &(objects,).to_variant(), "(aoo)")?;
            self.prompt(r.child_value(1).str().unwrap_or("/"))?;
            open = locked;
        }
        Ok(open)
    }
}

pub fn available() -> bool {
    Session::open().is_ok()
}

pub fn get(owner: &Owner) -> Res<Option<String>> {
    let s = Session::open()?;
    let Some(item) = s.find(owner)?.into_iter().next() else { return Ok(None) };
    let r = s.call(&item, "Item", "GetSecret", &(object(&s.path)?,).to_variant(), "((oayays))")?;
    let value = r.child_value(0).child_value(2);
    Ok(Some(String::from_utf8_lossy(value.fixed_array::<u8>().map_err(|e| e.to_string())?).into_owned()))
}

/// Save or replace it in the default keyring; an empty one is removed.
pub fn set(owner: &Owner, secret: &str) -> Res<()> {
    let s = Session::open()?;
    if secret.is_empty() {
        for item in s.find(owner)? {
            let r = s.call(&item, "Item", "Delete", &().to_variant(), "(o)")?;
            s.prompt(r.child_value(0).str().unwrap_or("/"))?;
        }
        return Ok(());
    }
    let of = |name: &str, v: Variant| (format!("org.freedesktop.Secret.Item.{name}"), v);
    let about: HashMap<String, Variant> = HashMap::from([of("Label", owner.label().to_variant()), of("Attributes", owner.attributes().to_variant())]);
    let value = (object(&s.path)?, Vec::<u8>::new(), secret.as_bytes().to_vec(), "text/plain".to_string());
    let args = (about, value, true).to_variant();
    let made = s.call(DEFAULT, "Collection", "CreateItem", &args, "(oo)")?;
    let prompt = made.child_value(1).str().unwrap_or("/").to_string();
    if prompt != "/" {
        // It was locked.
        s.prompt(&prompt)?;
        s.call(DEFAULT, "Collection", "CreateItem", &args, "(oo)")?;
    }
    Ok(())
}
