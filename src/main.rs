use std::process::ExitCode;

use x402_wallet::{cli, output};

fn main()  -> ExitCode {
    output::install_panic_hook();
    let response = cli::run(std::env::args_os());
    match output::print(&response) {
        Ok(()) if response.is_ok() => ExitCode::SUCCESS,
        Ok(()) | Err(_) => ExitCode::FAILURE,
    }
}
