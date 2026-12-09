//! `mango-launch -p "request"`: Mango Code from a script, the way `claude -p` is used. It finds the running app or
//! starts it without a window, then runs the agent against the app's own agent server (`run --attach`) in the
//! given folder, with the app's models and engine. The answer goes to stdout, what the agent does (the tools it calls)
//! to stderr. The app's configuration asks for no permission; if a project's own rules do, the agent refuses it, as
//! there is nobody to answer.
//!
//! ```text
//! mango-launch -p <request> [--model <key>] [--dir <folder>]
//! ```
//!
//! Exit code: the agent's (0 when the request was answered); 2 for a wrong command line; 3 when Mango Code cannot be
//! used (not installed next to this program, not ready, or it does not start). See docs/INTEGRATION.md.

use anyhow::{Context, Result};
use mango_common::{tr, Paths};
use std::path::PathBuf;
use std::process::Command;

struct Request {
    text: String,
    model: Option<String>,
    dir: PathBuf,
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(request) = parse(&args) else {
        eprintln!("{}", tr!(
            "uso: mango-launch -p <richiesta> [--model <chiave>] [--dir <cartella>]",
            "usage: mango-launch -p <request> [--model <key>] [--dir <folder>]"
        ));
        std::process::exit(2);
    };
    match run(&request) {
        Ok(code) => std::process::exit(code),
        Err(e) => {
            eprintln!("{e:#}");
            std::process::exit(3);
        }
    }
}

fn parse(args: &[String]) -> Option<Request> {
    let value = |names: &[&str]| args.windows(2).find(|w| names.contains(&w[0].as_str())).map(|w| w[1].clone());
    Some(Request {
        text: value(&["-p", "--print"])?,
        model: value(&["--model"]),
        dir: value(&["--dir"]).map(PathBuf::from).or_else(|| std::env::current_dir().ok())?,
    })
}

fn run(request: &Request) -> Result<i32> {
    let paths = Paths::discover()?;
    let agent = engine::launch::ready(&paths.data)?;
    let exe = paths.opencode.join("web").join("mango-code.exe");
    let mut command = Command::new(&exe);
    command.args(["run", "--attach", &agent, "--dir"]).arg(&request.dir);
    if let Some(model) = &request.model {
        command.args(["--model", &format!("mango/{model}")]);
    }
    command.arg("--").arg(&request.text);
    // The agent keeps its state in the app's data, not in the user's home (as the app starts it).
    for (variable, folder) in [("XDG_DATA_HOME", "data"), ("XDG_CONFIG_HOME", "config"), ("XDG_CACHE_HOME", "cache"), ("XDG_STATE_HOME", "state")] {
        command.env(variable, paths.data.join("agent").join(folder));
    }
    let status = command.status().with_context(|| tr!("non riesco ad avviare {}", "cannot start {}", exe.display()))?;
    Ok(status.code().unwrap_or(1))
}
