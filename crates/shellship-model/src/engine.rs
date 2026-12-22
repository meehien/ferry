//! The SSH engine chosen in Settings.

use shellship_core::ssh::Engine;

/// (id in the settings, label), in the order shown.
pub const CHOICES: &[(&str, &str)] = &[("auto", "Automatic"), ("openssh", "OpenSSH"), ("builtin", "Built-in")];

/// Shown with the choice.
pub const HINT: &str = "Automatic uses OpenSSH, or the built-in SSH where OpenSSH is not installed. Both use your ~/.ssh files. New connections follow a change";

pub fn current() -> Engine {
    Engine::parse(&crate::settings::get().ssh_engine)
}

pub fn index_of(id: &str) -> usize {
    CHOICES.iter().position(|(c, _)| *c == id).unwrap_or(0)
}
