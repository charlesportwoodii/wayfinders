use std::io::Read;
use std::process::ExitCode;

use crate::http::ui::Password;

pub struct HashPasswordCommand;

impl HashPasswordCommand {
    /// `wayfinder hash-password`: read a password from stdin, print its argon2id hash.
    pub fn execute(_args: Vec<String>) -> ExitCode {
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
        match Password::hash(password) {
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
}
