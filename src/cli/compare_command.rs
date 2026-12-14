use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::process::ExitCode;

use crate::compare::{Comparer, NameList};

pub struct CompareCommand;

impl CompareCommand {
    const USAGE: &str = "usage: wayfinder compare --a <addr> --b <addr> --names <file>";

    /// `wayfinder compare --a <addr> --b <addr> --names <file>`: print the answers that differ;
    /// exit 1 when any differ.
    pub fn execute(args: Vec<String>) -> ExitCode {
        let (mut a, mut b, mut names) = (None, None, None);
        let mut it = args.into_iter();
        while let Some(arg) = it.next() {
            match arg.as_str() {
                "--a" => a = it.next(),
                "--b" => b = it.next(),
                "--names" => names = it.next(),
                other => {
                    eprintln!(
                        "unknown argument `{other}`
{}",
                        Self::USAGE
                    );
                    return ExitCode::FAILURE;
                }
            }
        }
        let (Some(a), Some(b), Some(names)) = (a, b, names) else {
            eprintln!("{}", Self::USAGE);
            return ExitCode::FAILURE;
        };
        let (a, b) = match (Self::parse_addr(&a), Self::parse_addr(&b)) {
            (Ok(a), Ok(b)) => (a, b),
            (Err(e), _) | (_, Err(e)) => {
                eprintln!("{e}");
                return ExitCode::FAILURE;
            }
        };
        let names = match NameList::read(Path::new(&names)) {
            Ok(names) => names,
            Err(error) => {
                eprintln!("{error}");
                return ExitCode::FAILURE;
            }
        };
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
        let report = runtime.block_on(Comparer::compare(a, b, &names));
        for diff in &report.diffs {
            print!("{}", diff.render());
        }
        for failure in &report.failures {
            eprintln!("{}", failure.render());
        }
        if report.is_clean() {
            ExitCode::SUCCESS
        } else {
            eprintln!("{}", report.summary());
            ExitCode::FAILURE
        }
    }

    /// A bare IP means port 53.
    fn parse_addr(s: &str) -> Result<SocketAddr, String> {
        s.parse()
            .or_else(|_| s.parse::<IpAddr>().map(|ip| (ip, 53).into()))
            .map_err(|_| format!("`{s}` is not an address like 192.0.2.1:53"))
    }
}
