//! Every app lives in its own folder here and is switched on in `client.toml`.

pub mod changes;
pub mod uptime;

use crate::auth::Role;
use crate::config::Config;

/// Menu entries of the enabled apps: address, label and the role that sees it.
/// The first one is the start page.
pub fn menu(config: &Config) -> Vec<(&'static str, &'static str, Role)> {
    let mut menu = Vec::new();
    if config.apps.uptime {
        menu.extend(uptime::MENU);
    }
    if config.apps.changes {
        menu.extend(changes::MENU);
    }
    menu
}
