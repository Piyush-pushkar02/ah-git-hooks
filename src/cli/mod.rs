//! ah-git's own subcommands. One file per subcommand family; `main` dispatches to these.

mod doctor;
mod init;
mod shim;
mod trust_cmd;

pub use doctor::doctor;
pub use init::init;
pub use shim::{install_shim, uninstall_shim};
pub use trust_cmd::{trust_cmd, untrust_cmd};

pub const USAGE: &str = "ah-git: transparent git wrapper that enforces repo-declared hooks

usage:
  ah-git init                         create .ah-git/ in the repo root
  ah-git trust [--yes]               approve this repo's .ah-git/ hooks (required before they run)
  ah-git untrust                     forget the approval for this repo
  ah-git doctor                       show what ah-git would enforce here
  ah-git install-shim [--dir <dir>]   symlink <dir>/git -> ah-git (default ~/.local/bin)
  ah-git uninstall-shim [--dir <dir>]
  ah-git git <args...>                run git through ah-git explicitly (also: ah-git -- <args...>)
  ah-git hook <event> [args...]       internal: called by generated dispatcher scripts
";
