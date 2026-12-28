#![windows_subsystem = "windows"]

fn main() {
    let mut args = std::env::args_os().skip(1);
    let result = actioncut::setup::default_folders().and_then(|(videos, projects)| {
        // Folders can be given for testing: VIDEOS PROJECTS
        let videos = args.next().map_or(videos, Into::into);
        let projects = args.next().map_or(projects, Into::into);
        actioncut::app::run(projects, videos)
    });
    if let Err(e) = result {
        rfd::MessageDialog::new().set_level(rfd::MessageLevel::Error).set_title("ActionCut").set_description(format!("Không mở được cửa sổ: {e:#}")).show();
        std::process::exit(1);
    }
}
