use actioncut::{mcp, setup};
use anyhow::{Result, bail};
use std::path::PathBuf;

const HELP: &str = "ActionCut: a video editor that agents drive over MCP

  actioncut mcp [--projects DIR] [MEDIA_DIR ...]   serve MCP on stdin/stdout
  actioncut selftest                               make and render a small edit to prove it works here
  actioncut connect | disconnect                   add to or remove from the Claude desktop app

--pause keeps the window open at the end, for shortcuts.

Without MEDIA_DIR the Videos (Movies on macOS) folder can be read.
Without --projects, projects are kept in ActionCut inside that folder.";

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("mcp") => {
            let videos = dirs::video_dir().or_else(|| dirs::home_dir().map(|h| h.join("Videos")));
            let (mut projects, mut roots) = (None, Vec::<PathBuf>::new());
            let mut rest = args[1..].iter();
            while let Some(a) = rest.next() {
                match a.as_str() {
                    "--projects" => projects = rest.next().filter(|v| !v.is_empty()).map(PathBuf::from),
                    a if a.starts_with("--") => bail!("unknown option {a}\n\n{HELP}"),
                    "" => {}
                    a => roots.push(a.into()),
                }
            }
            if roots.is_empty() {
                roots.extend(videos.clone());
            }
            let Some(projects) = projects.or_else(|| videos.map(|v| v.join("ActionCut"))) else {
                bail!("no home folder was found; give --projects DIR");
            };
            mcp::serve(projects, roots)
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
