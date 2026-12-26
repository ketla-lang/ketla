use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, ExitStatus};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use ketla::compile_project;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const USAGE: &str = "Usage:
  ketla run [PROJECT_DIR]
  ketla build [PROJECT_DIR] [-o OUTPUT]
  ketla --help
  ketla --version";

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::from(1)
        }
    }
}

fn run() -> Result<ExitCode, String> {
    let args: Vec<OsString> = env::args_os().skip(1).collect();
    if args.is_empty() {
        print_help();
        return Ok(ExitCode::SUCCESS);
    }

    let command = args[0].to_string_lossy();
    match command.as_ref() {
        "run" => run_command(&args[1..]),
        "build" => build_command(&args[1..]),
        "-h" | "--help" | "help" => {
            print_help();
            Ok(ExitCode::SUCCESS)
        }
        "-V" | "--version" | "version" => {
            println!("Ketla {VERSION}");
            Ok(ExitCode::SUCCESS)
        }
        other => Err(format!("error: unknown command `{other}`\n\n{USAGE}")),
    }
}

fn print_help() {
    println!(
        "Ketla {VERSION}\n\n{USAGE}\n\nA project contains exactly one Main.ketla and optional class .ketla files."
    );
}

fn run_command(args: &[OsString]) -> Result<ExitCode, String> {
    if args.len() > 1 {
        return Err(format!("error: too many arguments\n\n{USAGE}"));
    }

    let project_dir = match args.first() {
        Some(arg) => PathBuf::from(arg.as_os_str()),
        None => PathBuf::from("."),
    };
    let executable = unique_temp_executable()?;

    if let Err(error) = compile_project(&project_dir, &executable) {
        let _ = fs::remove_file(&executable);
        return Err(error.to_string());
    }

    let status = Command::new(&executable).status();
    let _ = fs::remove_file(&executable);
    match status {
        Ok(status) => Ok(exit_code_from_status(status)),
        Err(error) => Err(format!(
            "error: failed to execute `{}`: {error}",
            executable.display()
        )),
    }
}

fn build_command(args: &[OsString]) -> Result<ExitCode, String> {
    let mut project_dir: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;
    let mut index = 0;

    while index < args.len() {
        let arg = &args[index];
        let arg_str = arg.to_string_lossy();
        if arg.as_os_str() == OsStr::new("-o")
            || arg.as_os_str() == OsStr::new("--out")
            || arg.as_os_str() == OsStr::new("--output")
        {
            index += 1;
            if index >= args.len() {
                return Err(format!("error: `{arg_str}` requires a path\n\n{USAGE}"));
            }
            if output.is_some() {
                return Err("error: output path was specified more than once".to_string());
            }
            output = Some(PathBuf::from(args[index].as_os_str()));
        } else if arg_str.starts_with('-') {
            return Err(format!("error: unknown option `{arg_str}`\n\n{USAGE}"));
        } else if project_dir.is_none() {
            project_dir = Some(PathBuf::from(arg.as_os_str()));
        } else {
            return Err(format!(
                "error: unexpected extra argument `{arg_str}`\n\n{USAGE}"
            ));
        }
        index += 1;
    }

    let project_dir = project_dir.unwrap_or_else(|| PathBuf::from("."));
    let output = output.unwrap_or_else(|| default_output(&project_dir));
    compile_project(&project_dir, &output).map_err(|error| error.to_string())?;
    println!("built {}", output.display());
    Ok(ExitCode::SUCCESS)
}

fn default_output(project_dir: &Path) -> PathBuf {
    let name = fs::canonicalize(project_dir)
        .ok()
        .and_then(|path| path.file_name().map(OsStr::to_os_string))
        .unwrap_or_else(|| OsString::from("ketla-out"));
    PathBuf::from(name)
}

fn unique_temp_executable() -> Result<PathBuf, String> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
    Ok(env::temp_dir().join(format!(
        "ketla-run-{}-{}-{}",
        std::process::id(),
        nanos,
        counter
    )))
}

fn exit_code_from_status(status: ExitStatus) -> ExitCode {
    match status.code() {
        Some(code) => ExitCode::from((code & 0xff) as u8),
        None => ExitCode::from(1),
    }
}
