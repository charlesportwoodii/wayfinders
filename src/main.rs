use std::process::ExitCode;

use wayfinder::cli::{
    CompareCommand, HashPasswordCommand, ImportCommand, RunCommand, UsageCommand,
};

fn main() -> ExitCode {
    let rest: Vec<String> = std::env::args().skip(2).collect();
    match std::env::args().nth(1).as_deref() {
        Some("hash-password") => HashPasswordCommand::execute(rest),
        Some("import") => ImportCommand::execute(rest),
        Some("run") => RunCommand::execute(rest),
        Some("compare") => CompareCommand::execute(rest),
        _ => UsageCommand::execute(rest),
    }
}
