use actioncut::{mcp, setup};
use anyhow::{Result, bail};
use std::path::PathBuf;

const HELP: &str = "ActionCut: a video editor that agents drive over MCP

  actioncut mcp [--projects DIR] [MEDIA_DIR ...]   serve MCP on stdin/stdout
  actioncut mcp --engine ...                       the same, but it ends when idle; actioncut-mcp runs it
  actioncut selftest                               make and render a small edit to prove it works here
  actioncut connect | disconnect                   add to or remove from the Claude desktop app

--pause keeps the window open at the end, for shortcuts.

Without MEDIA_DIR the Videos (Movies on macOS) folder can be read.
Without --projects, projects are kept in ActionCut inside that folder.";

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("mcp") => {
            let (mut projects, mut roots) = (None, Vec::<PathBuf>::new());
            let mut engine = false;
            let mut rest = args[1..].iter();
            while let Some(a) = rest.next() {
                match a.as_str() {
                    "--projects" => projects = rest.next().filter(|v| !v.is_empty()).map(PathBuf::from),
                    "--engine" => engine = true,
                    a if a.starts_with("--") => bail!("unknown option {a}\n\n{HELP}"),
                    "" => {}
                    a => roots.push(a.into()),
                }
            }
            let (videos, own) = setup::default_folders()?;
            if roots.is_empty() {
                roots.push(videos);
            }
            let projects = projects.unwrap_or(own);
            mcp::serve(projects, roots, engine.then(mcp::idle_time))
        }
        Some("selftest") => pause(&args, setup::selftest()),
        Some("connect") => pause(&args, setup::connect(true)),
        Some("disconnect") => pause(&args, setup::connect(false)),
        _ => {
            println!("{HELP}");
            Ok(())
        }
    }
}

/// Windows opened from a shortcut would close before the result can be read.
fn pause(args: &[String], result: Result<()>) -> Result<()> {
    if !args.iter().any(|a| a == "--pause") {
        return result;
    }
    let code = match result {
        Ok(()) => 0,
        Err(e) => {
            println!("\nLỗi: {e:#}");
            1
        }
    };
    println!("\nNhấn Enter để đóng.");
    let _ = std::io::stdin().read_line(&mut String::new());
    std::process::exit(code);
}
