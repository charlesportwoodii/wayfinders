use std::path::Path;
use std::process::ExitCode;

use super::DEFAULT_CONFIG;
use crate::config::NodeConfig;
use crate::run::NodeRuntime;

pub struct RunCommand;

impl RunCommand {
    /// `wayfinder run [--config <node.hcl>]`: start the node and run until stopped.
    pub fn execute(args: Vec<String>) -> ExitCode {
        let mut config = None;
        let mut it = args.into_iter();
        while let Some(arg) = it.next() {
            match arg.as_str() {
                "--config" => config = it.next(),
                other => {
                    eprintln!("unknown argument `{other}`");
                    return ExitCode::FAILURE;
                }
            }
        }
        let path = config.unwrap_or_else(|| DEFAULT_CONFIG.into());
        let node = match NodeConfig::load(Path::new(&path)) {
            Ok(node) => node,
            Err(error) => {
                eprintln!("cannot load the node config `{path}`: {error}");
                return ExitCode::FAILURE;
            }
        };
        let runtime = match tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
        {
            Ok(rt) => rt,
            Err(error) => {
                eprintln!("cannot start the runtime: {error}");
                return ExitCode::FAILURE;
            }
        };
        match runtime.block_on(NodeRuntime::serve(node)) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("{error}");
                ExitCode::FAILURE
            }
        }
    }
}
