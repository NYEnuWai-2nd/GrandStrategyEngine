//! GrandStrategyEngine 最小ヘッドレス CLI (`gsg-cli`)。

mod args;
mod runner;
mod validate;

use std::path::PathBuf;
use std::process::ExitCode;

use args::{find_assets_dir, parse_cli, usage_text, CliCommand};
use runner::{exit_code, execute_observe, execute_replay, execute_run, CliOutput};
use validate::execute_validate;

fn run_with_args(raw_args: &[String]) -> CliOutput {
    let cmd = match parse_cli(raw_args) {
        Ok(c) => c,
        Err(e) => return CliOutput::err(exit_code::ARG_OR_LOAD_ERROR, e),
    };

    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let exe = std::env::current_exe().ok();

    match cmd {
        CliCommand::Help(target) => CliOutput {
            exit_code: exit_code::SUCCESS,
            stdout: Some(usage_text(target).to_string()),
            stderr: None,
        },
        CliCommand::Run(args) => {
            let assets_dir = match find_assets_dir(args.assets.as_deref(), &cwd, exe.as_deref()) {
                Ok(dir) => dir,
                Err(e) => return CliOutput::err(exit_code::ARG_OR_LOAD_ERROR, e),
            };
            execute_run(&args, &assets_dir)
        }
        CliCommand::Replay(args) => {
            let assets_dir = match find_assets_dir(args.assets.as_deref(), &cwd, exe.as_deref()) {
                Ok(dir) => dir,
                Err(e) => return CliOutput::err(exit_code::ARG_OR_LOAD_ERROR, e),
            };
            execute_replay(&args, &assets_dir)
        }
        CliCommand::Observe(args) => {
            let assets_dir = match find_assets_dir(args.assets.as_deref(), &cwd, exe.as_deref()) {
                Ok(dir) => dir,
                Err(e) => return CliOutput::err(exit_code::ARG_OR_LOAD_ERROR, e),
            };
            execute_observe(&args, &assets_dir)
        }
        CliCommand::Validate(args) => {
            let assets_dir = match find_assets_dir(args.assets.as_deref(), &cwd, exe.as_deref()) {
                Ok(dir) => dir,
                Err(e) => return CliOutput::err(exit_code::ARG_OR_LOAD_ERROR, e),
            };
            execute_validate(&args, &assets_dir)
        }
    }
}

fn main() -> ExitCode {
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    let out = run_with_args(&raw_args);
    if let Some(stdout) = out.stdout {
        println!("{stdout}");
    }
    if let Some(stderr) = out.stderr {
        eprintln!("{stderr}");
    }
    ExitCode::from(out.exit_code as u8)
}
