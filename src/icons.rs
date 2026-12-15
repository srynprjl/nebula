//! Find icons that the user can pick for an entry, and list image files
//! in a folder for the file chooser. This reads icon theme folders and
//! normal folders only. It does not change any file.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// File name ends that count as an icon image file.
pub const ICON_FILE_EXTENSIONS: [&str; 10] = [
    "png", "svg", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "tif", "tiff",
];

/// Folders in one icon theme, by size name, best size first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeIcons {
    /// Theme folder name, for example `breeze`.
    pub theme: String,
    /// Icon stem to one file path. The stem is the icon name to save.
    pub icons: BTreeMap<String, PathBuf>,
}

/// Every icon theme that has an `index.theme` file in the searched folders.
/// Folders are searched in this order: `~/.icons`, then
/// `$XDG_DATA_HOME/icons`, then `/usr/share/icons`. A theme found in two
/// folders keeps the first folder's files. The result is sorted by theme name.
pub fn scan_icon_themes() -> Vec<ThemeIcons> {
    let mut by_theme: BTreeMap<String, ThemeIcons> = BTreeMap::new();
    for root in icon_theme_roots() {
        let Ok(read_dir) = fs::read_dir(&root) else {
            continue;
        };
        for entry in read_dir.flatten() {
            let theme_dir = entry.path();
            if !theme_dir.is_dir() || !theme_dir.join("index.theme").is_file() {
                continue;
            }
            let Some(theme) = theme_dir.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            let theme = theme.to_owned();
            if by_theme.contains_key(&theme) {
                continue;
            }
            let icons = collect_theme_icons(&theme_dir);
            if !icons.is_empty() {
                by_theme.insert(theme.clone(), ThemeIcons { theme, icons });
            }
        }
    }
    by_theme.into_values().collect()
}

fn icon_theme_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(home) = std::env::var_os("HOME").filter(|value| !value.is_empty()) {
        roots.push(PathBuf::from(home).join(".icons"));
    }
    if let Some(data_home) = std::env::var_os("XDG_DATA_HOME").filter(|value| !value.is_empty()) {
        roots.push(PathBuf::from(data_home).join("icons"));
    } else if let Some(home) = std::env::var_os("HOME").filter(|value| !value.is_empty()) {
        roots.push(PathBuf::from(home).join(".local/share/icons"));
    }
    roots.push(PathBuf::from("/usr/share/icons"));
    roots
}

/// Collect icon files from one theme folder. Size folders are read from
/// large to small, so the largest picture wins for each icon name.
/// Folders whose name has `cursors` or `places` in it are skipped. Symbolic
/// icons (stem ends with `-symbolic`) are kept. Context folders such as
/// `apps`, `actions`, and `devices` are read as well as the theme root.
fn collect_theme_icons(theme_dir: &Path) -> BTreeMap<String, PathBuf> {
    let mut icons: BTreeMap<String, PathBuf> = BTreeMap::new();
    let mut subdirs: Vec<PathBuf> = Vec::new();
    collect_subdirs(theme_dir, &mut subdirs, 0);
    subdirs.sort_by(|left, right| {
        size_rank(right)
            .cmp(&size_rank(left))
            .then_with(|| left.cmp(right))
    });
    for dir in subdirs {
        let Ok(read_dir) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in read_dir.flatten() {
            let path = entry.path();
            if !path.is_file() || !is_icon_file(&path) {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
                continue;
            };
            icons.entry(stem.to_owned()).or_insert(path);
        }
    }
    icons
}

fn collect_subdirs(dir: &Path, out: &mut Vec<PathBuf>, depth: usize) {
    if depth > 2 {
        return;
    }
    let Ok(read_dir) = fs::read_dir(dir) else {
        return;
    };
    for entry in read_dir.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_lowercase();
        if name.contains("cursors") || name.contains("places") {
            continue;
        }
        out.push(path.clone());
        collect_subdirs(&path, out, depth + 1);
    }
}

/// Rank for a size folder name. Larger sizes rank higher. Folder names
/// such as `32x32`, `scalable`, and `256x256@2` are handled too.
fn size_rank(dir: &Path) -> i64 {
    let mut rank = 0i64;
    for part in dir.components() {
        let name = part.as_os_str().to_string_lossy();
        if name.eq_ignore_ascii_case("scalable") {
            rank = rank.max(512);
        } else if let Some(size) = name
            .chars()
            .take_while(|ch| ch.is_ascii_digit())
            .collect::<String>()
            .parse::<i64>()
            .ok()
        {
            rank = rank.max(size);
        }
    }
    rank
}

fn is_icon_file(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ICON_FILE_EXTENSIONS
                .iter()
                .any(|known| known.eq_ignore_ascii_case(ext))
        })
}

/// Image files in one folder, sorted by file name. The folder name itself
/// is not listed. Hidden files are skipped.
pub fn list_image_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(read_dir) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = read_dir
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_file() && is_icon_file(path))
        .filter(|path| {
            !path
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with('.'))
        })
        .collect();
    files.sort();
    files
}

/// The parent folder of a path, or the home folder when there is none.
pub fn parent_or_home(path: &Path) -> PathBuf {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(default_dir)
}

/// The home folder, or the current folder when there is no home.
pub fn default_dir() -> PathBuf {
    std::env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_file(path: &Path) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, b"x").unwrap();
    }

    #[test]
    fn theme_scan_keeps_largest_size_and_skips_cursors() {
        let root = std::env::temp_dir().join(format!("nebula-icons-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let theme = root.join("mytheme");
        write_file(&theme.join("index.theme"));
        write_file(&theme.join("32x32/apps/my-app.png"));
        write_file(&theme.join("256x256/apps/my-app.png"));
        write_file(&theme.join("scalable/apps/my-app.svg"));
        write_file(&theme.join("32x32/apps/skip-me.txt"));
        write_file(&theme.join("cursors/32x32/cursor.png"));
        write_file(&theme.join("32x32/actions/open-symbolic.png"));
        let icons = collect_theme_icons(&theme);
        assert_eq!(icons["my-app"], theme.join("scalable/apps/my-app.svg"));
        assert!(icons.contains_key("open-symbolic"));
        assert!(!icons.contains_key("skip-me"));
        assert!(!icons.contains_key("cursor"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn image_file_list_shows_only_images_sorted() {
        let root = std::env::temp_dir().join(format!("nebula-files-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        write_file(&root.join("b.png"));
        write_file(&root.join("a.svg"));
        write_file(&root.join("notes.txt"));
        write_file(&root.join(".hidden.png"));
        let files = list_image_files(&root);
        assert_eq!(files.len(), 2);
        assert!(files[0].ends_with("a.svg"));
        assert!(files[1].ends_with("b.png"));
        let _ = fs::remove_dir_all(&root);
    }
}
