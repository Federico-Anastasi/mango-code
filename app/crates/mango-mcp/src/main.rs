//! `mango-mcp`: the MCP server of the companions, on stdio. `mango-mcp wait --client <id> [<name>…] [--timeout <seconds>]` waits
//! for a companion of that client (the id is in `wait_command` of `mango_config`) to write and prints it: run in the background,
//! its end wakes Claude.
//!
//! Exit code of `wait`: 0 a message arrived (on stdout); 1 it cannot wait (the reason is on stderr); 2 wrong command line;
//! 4 the time is over.

use anyhow::Result;
use mango_mcp::hub::Hub;
use mango_mcp::registry::Owner;
use mango_mcp::{server, watch};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

const USAGE: &str = "usage: mango-mcp                                                    the MCP server, on stdio\n       mango-mcp wait --client <id> [<name>...] [--timeout <seconds>]   waits for a companion of that client to write";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let run = match args.first().map(String::as_str) {
        None => Command::Serve,
        Some("wait") => match parse_wait(&args[1..]) {
            Some(wait) => Command::Wait(wait),
            None => return usage(),
        },
        Some(_) => return usage(),
    };
    let outcome = tokio::runtime::Builder::new_multi_thread().enable_all().build().map_err(Into::into).and_then(|runtime| runtime.block_on(run.go()));
    match outcome {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            eprintln!("mango-mcp: {e:#}");
            ExitCode::from(1)
        }
    }
}

enum Command {
    Serve,
    Wait(WaitArgs),
}

#[derive(Debug, PartialEq)]
struct WaitArgs {
    client: String,
    names: Vec<String>,
    timeout: Option<Duration>,
}

impl Command {
    async fn go(self) -> Result<u8> {
        let data = mango_common::data_dir()?;
        match self {
            Command::Serve => server::serve(Arc::new(Hub::new(data, Owner::this_process()?))).await.map(|()| 0),
            Command::Wait(wait) => {
                // Only the client's id matters here: what it owns is read from the companions' records.
                let hub = Arc::new(Hub::new(data, Owner { client: wait.client, pid: 0, started: 0 }));
                let bell = watch::Doorbell::new(hub.data().to_path_buf());
                let found = watch::wait(&hub, &bell, &wait.names, wait.timeout).await?;
                found.problems.iter().for_each(|p| eprintln!("mango-mcp: {p}"));
                found.deliveries.iter().for_each(|d| println!("{}\n", d.text()));
                Ok(if found.deliveries.is_empty() { 4 } else { 0 })
            }
        }
    }
}

fn usage() -> ExitCode {
    eprintln!("{USAGE}");
    ExitCode::from(2)
}

fn parse_wait(args: &[String]) -> Option<WaitArgs> {
    let (mut client, mut names, mut timeout) = (None, Vec::new(), None);
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--timeout" => timeout = Some(Duration::from_secs(rest.next()?.parse().ok()?)),
            "--client" => client = Some(rest.next()?.clone()),
            name if !name.starts_with('-') => names.push(name.to_string()),
            _ => return None,
        }
    }
    Some(WaitArgs { client: client?, names, timeout })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn the_wait_line_names_a_client_companions_and_a_time() {
        let wait = |client: &str, names: &str, timeout: Option<u64>| Some(WaitArgs { client: client.into(), names: words(names), timeout: timeout.map(Duration::from_secs) });
        assert_eq!(parse_wait(&words("--client c1 a b --timeout 30")), wait("c1", "a b", Some(30)));
        assert_eq!(parse_wait(&words("a --client c1")), wait("c1", "a", None));
        assert_eq!(parse_wait(&words("--client c1")), wait("c1", "", None));
        assert_eq!(parse_wait(&[]), None, "a wait without a client could take another session's messages");
        assert_eq!(parse_wait(&words("a b")), None);
        assert_eq!(parse_wait(&words("--client")), None);
        assert_eq!(parse_wait(&words("--client c1 --timeout")), None);
        assert_eq!(parse_wait(&words("--client c1 --timeout soon")), None);
        assert_eq!(parse_wait(&words("--client c1 --now")), None);
    }
}
