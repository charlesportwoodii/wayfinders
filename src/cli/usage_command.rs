use std::process::ExitCode;

pub struct UsageCommand;

impl UsageCommand {
    /// Print the command list to stderr and fail.
    pub fn execute(_args: Vec<String>) -> ExitCode {
        eprintln!(
            "usage: wayfinder <command>
  run [--config <node.hcl>]
  import --corefile <path> [--config <node.hcl>] [--apply]
  compare --a <addr> --b <addr> --names <file>
  hash-password"
        );
        ExitCode::FAILURE
    }
}
