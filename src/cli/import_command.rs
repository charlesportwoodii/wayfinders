use std::path::Path;
use std::process::ExitCode;

use super::DEFAULT_CONFIG;
use crate::config::NodeConfig;
use crate::consul::Client;
use crate::import::CorefileImporter;
use crate::store::Writer;
use crate::tls::RingProvider;

pub struct ImportCommand;

impl ImportCommand {
    /// `wayfinder import --corefile <path> [--config <node.hcl>] [--apply]`: print what a
    /// Corefile holds, and with `--apply` write it to Consul KV once.
    pub fn execute(args: Vec<String>) -> ExitCode {
        let (mut corefile, mut config, mut apply) = (None, None, false);
        let mut it = args.into_iter();
        while let Some(arg) = it.next() {
            match arg.as_str() {
                "--corefile" => corefile = it.next(),
                "--config" => config = it.next(),
                "--apply" => apply = true,
                other => {
                    eprintln!("unknown argument `{other}`");
                    return ExitCode::FAILURE;
                }
            }
        }
        let Some(corefile) = corefile else {
            eprintln!("usage: wayfinder import --corefile <path> [--config <node.hcl>] [--apply]");
            return ExitCode::FAILURE;
        };
        let plan = match CorefileImporter::read(Path::new(&corefile)) {
            Ok(plan) => plan,
            Err(error) => {
                eprintln!("{error}");
                return ExitCode::FAILURE;
            }
        };
        print!("{}", plan.summary());
        if !apply {
            println!("Dry run: nothing written. Add --apply to write.");
            return if plan.has_errors() {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            };
        }
        let node = match NodeConfig::load(Path::new(config.as_deref().unwrap_or(DEFAULT_CONFIG))) {
            Ok(node) => node,
            Err(error) => {
                eprintln!("cannot load the node config: {error}");
                return ExitCode::FAILURE;
            }
        };
        RingProvider::install();
        let runtime = match tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            Ok(rt) => rt,
            Err(error) => {
                eprintln!("cannot start the runtime: {error}");
                return ExitCode::FAILURE;
            }
        };
        let client = Client::new(node.consul.address, node.consul.token);
        let writer = Writer::new(client, node.consul.prefix);
        match runtime.block_on(plan.apply(&writer)) {
            Ok(()) => {
                println!("Imported.");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("{error}");
                ExitCode::FAILURE
            }
        }
    }
}
