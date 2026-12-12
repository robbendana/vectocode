pub mod adapters;
pub mod browser;
pub mod commands;
pub mod companion;
pub mod computer;
pub mod connectors;
pub mod db;
pub mod extensions;
pub mod git;
pub mod github;
pub mod keys;
pub mod mcp_builtin;
pub mod orchestrator;
pub mod passwords;
pub mod pty;
pub mod quota;
pub mod review;
pub mod schedules;
pub mod settings;
pub mod vault;
pub mod voice;

pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
