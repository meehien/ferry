//! The SSH engine chosen in Settings.

use shellship_core::ssh::Engine;

/// (id in the settings, label), in the order shown.
pub const CHOICES: &[(&str, &str)] = &[("auto", "Automatic"), ("openssh", "OpenSSH"), ("builtin", "Built-in")];

/// Shown with the choice.
pub const HINT: &str = "Automatic uses OpenSSH, or the built-in SSH where OpenSSH is not installed. Both use your ~/.ssh files. New connections follow a change";

/// For a server: its own choice, or the one for all.
pub fn for_server(label: &str) -> Engine {
    Engine::parse(&crate::options::for_server(label, "ssh-engine"))
}
