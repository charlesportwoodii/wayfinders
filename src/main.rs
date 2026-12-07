use std::io::Read;
use std::process::ExitCode;

fn main() -> ExitCode {
    if std::env::args().nth(1).as_deref() == Some("hash-password") {
        return hash_password();
    }
    if std::env::args().nth(1).as_deref() == Some("import") {
        return import(std::env::args().skip(2).collect());
    }
    if std::env::args().nth(1).as_deref() == Some("run") {
        return run(std::env::args().skip(2).collect());
    }
    if std::env::args().nth(1).as_deref() == Some("compare") {
        return compare(std::env::args().skip(2).collect());
    }
    eprintln!(
        "usage: wayfinder <command>
  run [--config <node.hcl>]
  import --corefile <path> [--config <node.hcl>] [--apply]
  compare --a <addr> --b <addr> --names <file>
  hash-password"
    );
    ExitCode::FAILURE
}

/// Where `run` and `import` look for the node config.
const DEFAULT_CONFIG: &str = "/etc/wayfinder/node.hcl";

/// `wayfinder run [--config <node.hcl>]`: start the node and run until stopped.
fn run(args: Vec<String>) -> ExitCode {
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
    let node = match wayfinder::config::NodeConfig::load(std::path::Path::new(&path)) {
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
    match runtime.block_on(wayfinder::run::serve(node)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

/// `wayfinder compare --a <addr> --b <addr> --names <file>`: print the answers that differ;
/// exit 1 when any differ.
fn compare(args: Vec<String>) -> ExitCode {
    const USAGE: &str = "usage: wayfinder compare --a <addr> --b <addr> --names <file>";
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
{USAGE}"
                );
                return ExitCode::FAILURE;
            }
        }
    }
    let (Some(a), Some(b), Some(names)) = (a, b, names) else {
        eprintln!("{USAGE}");
        return ExitCode::FAILURE;
    };
    // A bare IP means port 53.
    let parse = |s: &str| -> Result<std::net::SocketAddr, String> {
        s.parse()
            .or_else(|_| s.parse::<std::net::IpAddr>().map(|ip| (ip, 53).into()))
            .map_err(|_| format!("`{s}` is not an address like 192.0.2.1:53"))
    };
    let (a, b) = match (parse(&a), parse(&b)) {
        (Ok(a), Ok(b)) => (a, b),
        (Err(e), _) | (_, Err(e)) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    let names = match wayfinder::compare::read_names(std::path::Path::new(&names)) {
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
    let report = runtime.block_on(wayfinder::compare::compare(a, b, &names));
    for diff in &report.diffs {
        print!("{}", diff.render());
    }
    for failure in &report.failures {
        eprintln!("{}", failure.render());
    }
    if report.is_clean() {
        ExitCode::SUCCESS
    } else {
        eprintln!(
            "{} difference(s), {} unanswered question(s)",
            report.diffs.len(),
            report.failures.len()
        );
        ExitCode::FAILURE
    }
}

/// `wayfinder hash-password`: read a password from stdin, print its argon2id hash.
fn hash_password() -> ExitCode {
    let mut input = String::new();
    if let Err(error) = std::io::stdin().read_to_string(&mut input) {
        eprintln!("cannot read the password from stdin: {error}");
        return ExitCode::FAILURE;
    }
    let password = input.trim_end_matches(['\r', '\n']);
    if password.is_empty() {
        eprintln!("the password is empty");
        return ExitCode::FAILURE;
    }
    match wayfinder::http::ui::auth::hash_password(password) {
        Ok(hash) => {
            println!("{hash}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("cannot hash the password: {error}");
            ExitCode::FAILURE
        }
    }
}

/// `wayfinder import --corefile <path> [--config <node.hcl>] [--apply]`: print what a Corefile
/// holds, and with `--apply` write it to Consul KV once.
fn import(args: Vec<String>) -> ExitCode {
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
    let plan = match wayfinder::import::read_corefile(std::path::Path::new(&corefile)) {
        Ok(plan) => plan,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    print!("{}", wayfinder::import::summary(&plan));
    if !apply {
        println!("Dry run: nothing written. Add --apply to write.");
        return if plan.has_errors() {
            ExitCode::FAILURE
        } else {
            ExitCode::SUCCESS
        };
    }
    let node = match wayfinder::config::NodeConfig::load(std::path::Path::new(
        config.as_deref().unwrap_or(DEFAULT_CONFIG),
    )) {
        Ok(node) => node,
        Err(error) => {
            eprintln!("cannot load the node config: {error}");
            return ExitCode::FAILURE;
        }
    };
    wayfinder::install_crypto_provider();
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
    let client = wayfinder::consul::Client::new(node.consul.address, node.consul.token);
    let writer = wayfinder::store::write::Writer::new(client, node.consul.prefix);
    match runtime.block_on(wayfinder::import::apply(&plan, &writer)) {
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
