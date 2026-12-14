//! The `wayfinder` subcommands. Their stdout and stderr are their output.

mod compare_command;
mod hash_password_command;
mod import_command;
mod run_command;
mod usage_command;

pub use compare_command::CompareCommand;
pub use hash_password_command::HashPasswordCommand;
pub use import_command::ImportCommand;
pub use run_command::RunCommand;
pub use usage_command::UsageCommand;

/// Where `run` and `import` look for the node config.
const DEFAULT_CONFIG: &str = "/etc/wayfinder/node.hcl";
