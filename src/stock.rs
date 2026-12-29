//! Stickers and music that come with ActionCut: a folder `kho` beside the program, listed in its
//! `kho.json`. A plan or an agent names one of them as `kho:<id>`.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub const PREFIX: &str = "kho:";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Item {
    /// What comes after `kho:`; also the file's name without its ending.
    pub id: String,
    /// Full path once loaded.
    pub file: PathBuf,
    pub name: String,
    /// The heading it stands under: a theme for stickers, a mood for music.
    pub group: String,
    #[serde(default)]
    pub by: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub license: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Stock {
    pub stickers: Vec<Item>,
    pub music: Vec<Item>,
}

fn load(dir: &Path) -> Option<Stock> {
    let dir = dunce::canonicalize(dir).ok()?;
    let mut s: Stock = serde_json::from_slice(&std::fs::read(dir.join("kho.json")).ok()?).ok()?;
    for list in [&mut s.stickers, &mut s.music] {
        for i in list.iter_mut() {
            i.file = i.file.iter().fold(dir.clone(), |d, part| d.join(part));
        }
        list.retain(|i| i.file.starts_with(&dir) && i.file.is_file());
    }
    Some(s)
}

/// Everything there is; empty when the folder is missing.
pub fn all() -> &'static Stock {
    static CELL: OnceLock<Stock> = OnceLock::new();
    CELL.get_or_init(|| {
        let beside = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf));
        let mut dirs: Vec<PathBuf> = std::env::var_os("ACTIONCUT_STOCK_DIR").into_iter().map(Into::into).collect();
        if let Some(d) = beside {
            dirs.push(d.join("kho"));
            // A build in target/release uses the folder of the source tree.
            dirs.extend(d.ancestors().nth(2).map(|d| d.join("kho")));
        }
        dirs.iter().find_map(|d| load(d)).unwrap_or_default()
    })
}

fn items() -> impl Iterator<Item = &'static Item> {
    all().stickers.iter().chain(&all().music)
}

/// The file behind `kho:<id>`; None when `name` is an ordinary path.
pub fn find(name: &str) -> Option<Result<PathBuf>> {
    let id = name.trim().strip_prefix(PREFIX)?.trim();
    Some(items().find(|i| i.id == id).map(|i| i.file.clone()).with_context(|| format!("kho không có {id:?}, hãy chọn đúng tên trong danh sách kho")))
}

pub fn owns(file: &Path) -> bool {
    items().any(|i| i.file == file)
}

/// The list for whoever writes a plan.
pub fn guide() -> String {
    let s = all();
    if s.stickers.is_empty() && s.music.is_empty() {
        return String::new();
    }
    let mut out = String::from("\n## Kho có sẵn\n\nGhi `\"file\": \"kho:<mã>\"` để dùng. Nhãn dán đặt trong `overlays`, `rect` nhỏ (rộng, cao khoảng 0.12 đến 0.3), `\"fit\": \"fit\"`, `end` 2 đến 4 giây, đừng che mặt hay chủ thể. Nhạc đặt trong `music`. Chỉ dùng khi hợp nội dung.\n");
    for (title, list) in [("Nhãn dán", &s.stickers), ("Nhạc", &s.music)] {
        let mut groups: Vec<&str> = Vec::new();
        for i in list {
            if !groups.contains(&i.group.as_str()) {
                groups.push(&i.group);
            }
        }
        for g in groups {
            let names: Vec<String> = list.iter().filter(|i| i.group == g).map(|i| format!("`{}` ({})", i.id, i.name)).collect();
            out += &format!("\n- {title}, {g}: {}", names.join(", "));
        }
    }
    out + "\n"
}
