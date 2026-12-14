pub mod adapters;
pub mod browser;
pub mod commands;
pub mod companion;
pub mod computer;
pub mod connector_grants;
pub mod connectors;
pub mod continuation;
pub mod db;
pub mod evidence;
pub mod extensions;
pub mod fleet;
pub mod git;
pub mod github;
pub mod keys;
pub mod mcp_builtin;
pub mod orchestrator;
pub mod passwords;
pub mod plugins;
pub mod pty;
pub mod quota;
pub mod review;
pub mod routing;
pub mod schedules;
pub mod settings;
pub mod vault;
pub mod vectocheck;
pub mod verification;
pub mod voice;
pub mod workbench_atlas;

pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
