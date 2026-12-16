//! Read and write freedesktop.org desktop entries.
//!
//! The editor keeps the original file text so that comments, localized keys,
//! actions, and keys this app does not edit are preserved when a file is saved.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

pub const SYSTEM_APPLICATIONS_DIR: &str = "/usr/share/applications";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Source {
    System,
    Local,
}

impl Source {
    pub const fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Local => "Local",
        }
    }
}

/// The effective desktop-entry values used by the editor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntryFields {
    pub entry_type: String,
    /// Desktop Entry Specification version, e.g. "1.1". Empty = absent.
    pub version: String,
    pub name: String,
    pub generic_name: String,
    pub comment: String,
    /// `OnlyShowIn`. Empty = absent.
    pub only_show_in: String,
    /// `NotShowIn`. Empty = absent. The spec allows only one of the two.
    pub not_show_in: String,
    pub dbus_activatable: bool,
    /// `TryExec`. Empty = absent.
    pub try_exec: String,
    pub exec: String,
    pub icon: String,
    pub categories: String,
    pub keywords: String,
    pub mime_type: String,
    pub actions: String,
    pub working_dir: String,
    pub terminal: bool,
    pub startup_notify: bool,
    /// `StartupWMClass`. Empty = absent.
    pub startup_wm_class: String,
    pub no_display: bool,
    pub hidden: bool,
    /// One item per `[Desktop Action <id>]` group, in file order.
    pub actions_groups: Vec<ActionGroup>,
    /// Localized Name/GenericName/Comment keys, in file order.
    pub localized: Vec<LocalizedText>,
}

/// One localized value such as `Name[de]`. `key` is the full key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalizedText {
    pub key: String,
    pub value: String,
}

/// One `[Desktop Action <id>]` group from the Desktop Entry Specification.
/// `id` is the text after `Desktop Action ` in the group header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionGroup {
    pub id: String,
    pub name: String,
    pub exec: String,
    pub icon: String,
}

impl Default for EntryFields {
    fn default() -> Self {
        Self {
            entry_type: String::new(),
            version: String::new(),
            name: String::new(),
            generic_name: String::new(),
            comment: String::new(),
            only_show_in: String::new(),
            not_show_in: String::new(),
            dbus_activatable: false,
            try_exec: String::new(),
            exec: String::new(),
            icon: String::new(),
            categories: String::new(),
            keywords: String::new(),
            mime_type: String::new(),
            actions: String::new(),
            working_dir: String::new(),
            terminal: false,
            startup_notify: false,
            startup_wm_class: String::new(),
            no_display: false,
            hidden: false,
            actions_groups: Vec::new(),
            localized: Vec::new(),
        }
    }
}

impl EntryFields {
    /// Read the `Actions` list. Each item is one action id.
    pub fn action_list(&self) -> Vec<String> {
        self.actions
            .split(';')
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(ToOwned::to_owned)
            .collect()
    }

    /// Set the `Actions` list from action ids. One `;` ends the value.
    pub fn set_action_list(&mut self, ids: &[String]) {
        self.actions = if ids.is_empty() {
            String::new()
        } else {
            format!("{};", ids.join(";"))
        };
    }

    /// The first action id from `base` that no group uses yet.
    pub fn free_action_id(&self, base: &str) -> String {
        let base = base.trim();
        let base = if base.is_empty() { "new-action" } else { base };
        if !self.actions_groups.iter().any(|group| group.id == base) {
            return base.to_owned();
        }
        for index in 2.. {
            let candidate = format!("{base}-{index}");
            if !self
                .actions_groups
                .iter()
                .any(|group| group.id == candidate)
            {
                return candidate;
            }
        }
        base.to_owned()
    }

    /// Problems where the `Actions` list and the groups do not match.
    pub fn action_mismatches(&self) -> Vec<String> {
        let listed = self.action_list();
        if listed.is_empty() && self.actions_groups.is_empty() {
            return Vec::new();
        }
        let mut problems = Vec::new();
        for id in &listed {
            if !self.actions_groups.iter().any(|group| &group.id == id) {
                problems.push(format!(
                    "Actions list has '{id}' but there is no [Desktop Action {id}] group."
                ));
            }
        }
        for group in &self.actions_groups {
            if !listed.iter().any(|id| id == &group.id) {
                problems.push(format!(
                    "[Desktop Action {}] is not in the Actions list, so the menu will not show it.",
                    group.id
                ));
            }
        }
        problems
    }

    /// An entry is hidden from menus when either hidden flag is set.
    pub fn visible(&self) -> bool {
        !self.no_display && !self.hidden
    }

    /// Simple checks for a broken menu entry. `icon_found` says whether
    /// an icon theme name can be found. Returns one text per problem.
    pub fn problems(&self, icon_found: &mut dyn FnMut(&str) -> bool) -> Vec<String> {
        let mut problems = Vec::new();
        if self.name.trim().is_empty() {
            problems.push("Name is empty.".to_owned());
        }
        if self.exec.trim().is_empty() {
            problems.push("Command is empty.".to_owned());
        } else {
            let program = exec_program(&self.exec);
            if !program_exists(program) {
                problems.push(format!("Command program '{program}' was not found."));
            }
        }
        let test = self.try_exec.trim();
        if !test.is_empty() && !program_exists(exec_program(test)) {
            problems.push(format!("Test command program '{test}' was not found."));
        }
        let icon = self.icon.trim();
        if icon.starts_with('/') || icon.starts_with("~/") || icon.starts_with("file://") {
            if !icon_path_exists(icon) {
                problems.push(format!("Icon file '{icon}' was not found."));
            }
        } else if !icon.is_empty() && !icon_found(icon) {
            problems.push(format!("Icon '{icon}' was not found."));
        }
        for action in &self.actions_groups {
            if action.exec.trim().is_empty() {
                problems.push(format!("Action {} has no command.", action.id));
            } else {
                let program = exec_program(&action.exec);
                if !program_exists(program) {
                    problems.push(format!(
                        "Action {} command program '{program}' was not found.",
                        action.id
                    ));
                }
            }
        }
        problems
    }

    /// Set `NoDisplay` from the shown state.
    ///
    /// Hide sets `NoDisplay=true` only. The app leaves the menu, but the
    /// file stays on disk. Show sets `NoDisplay=false` and clears `Hidden`.
    /// A stale `Hidden=true` would keep the app out of some menus even
    /// after Show, so Show must clear it.
    pub fn set_visible(&mut self, visible: bool) {
        self.no_display = !visible;
        if visible {
            self.hidden = false;
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct EntryKey {
    pub source: Source,
    pub file_name: String,
}

#[derive(Clone, Debug)]
pub struct DesktopEntry {
    pub source: Source,
    pub file_name: String,
    pub path: PathBuf,
    pub fields: EntryFields,
}

impl DesktopEntry {
    pub fn key(&self) -> EntryKey {
        EntryKey {
            source: self.source,
            file_name: self.file_name.clone(),
        }
    }

    pub fn id(&self) -> &str {
        self.file_name
            .strip_suffix(".desktop")
            .unwrap_or(&self.file_name)
    }

    pub fn display_name(&self) -> &str {
        let name = self.fields.name.trim();
        if name.is_empty() { self.id() } else { name }
    }
}

#[derive(Clone, Debug, Default)]
pub struct ScanResult {
    pub entries: Vec<DesktopEntry>,
    pub warnings: Vec<String>,
}

/// Directory for system-wide application entries.
///
/// `NEBULA_SYSTEM_DIR` can point to a different directory, which is
/// useful for testing without touching the real system menu.
pub fn system_dir() -> PathBuf {
    std::env::var_os("NEBULA_SYSTEM_DIR")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(SYSTEM_APPLICATIONS_DIR))
}

/// Directory for per-user application entries and local overrides.
///
/// `NEBULA_USER_DIR` takes precedence, then `XDG_DATA_HOME`, then
/// `~/.local/share/applications`.
pub fn user_dir() -> PathBuf {
    if let Some(value) = std::env::var_os("NEBULA_USER_DIR").filter(|v| !v.is_empty()) {
        return PathBuf::from(value);
    }

    if let Some(data_home) = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(data_home).join("applications");
    }

    if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(home).join(".local/share/applications");
    }

    PathBuf::from(".local/share/applications")
}

/// Read application entries from both directories.
///
/// A missing directory is normal and produces no warning. Other directory
/// errors are returned as warnings so the UI can show them.
pub fn scan(system_dir: &Path, user_dir: &Path) -> ScanResult {
    let mut result = ScanResult::default();
    let mut jobs: Vec<(Source, String, PathBuf)> = Vec::new();

    for (source, dir) in [(Source::System, system_dir), (Source::Local, user_dir)] {
        let read_dir = match fs::read_dir(dir) {
            Ok(read_dir) => read_dir,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => {
                result
                    .warnings
                    .push(format!("Could not read {}: {error}", dir.display()));
                continue;
            }
        };

        for dir_entry in read_dir.flatten() {
            let path = dir_entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("desktop") {
                continue;
            }
            let Some(file_name) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            jobs.push((source, file_name.to_owned(), path));
        }
    }

    if !jobs.is_empty() {
        let workers = std::thread::available_parallelism()
            .map(|count| count.get())
            .unwrap_or(1)
            .min(8)
            .min(jobs.len());
        if workers <= 1 {
            for (source, file_name, path) in jobs {
                if let Some(entry) = read_entry(source, file_name, path) {
                    result.entries.push(entry);
                }
            }
        } else {
            // Read and parse the files on a few threads. A cold disk cache
            // makes many small file reads slow one by one.
            let next = std::sync::atomic::AtomicUsize::new(0);
            let collected = std::sync::Mutex::new(Vec::new());
            let jobs = &jobs;
            let next = &next;
            let collected = &collected;
            std::thread::scope(|scope| {
                for _ in 0..workers {
                    scope.spawn(move || {
                        let mut local = Vec::new();
                        loop {
                            let index =
                                next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some((source, file_name, path)) = jobs.get(index) else {
                                break;
                            };
                            if let Some(entry) =
                                read_entry(*source, file_name.clone(), path.clone())
                            {
                                local.push(entry);
                            }
                        }
                        if !local.is_empty() {
                            collected.lock().expect("scan lock").extend(local);
                        }
                    });
                }
            });
            result.entries = std::mem::take(&mut *collected.lock().expect("scan lock"));
        }
    }

    sort_entries(&mut result.entries);
    result
}

/// Read one desktop-entry file. Returns None when it cannot be read, has
/// no `[Desktop Entry]` group, or is not an Application entry.
fn read_entry(source: Source, file_name: String, path: PathBuf) -> Option<DesktopEntry> {
    let raw = fs::read_to_string(&path).ok()?;
    let fields = parse_fields(&raw)?;
    if fields.entry_type != "Application" {
        return None;
    }
    Some(DesktopEntry {
        source,
        file_name,
        path,
        fields,
    })
}

/// The program word of an `Exec` value. Quotes are removed.
/// Leading `env` and `NAME=value` words are skipped.
pub fn exec_program(exec: &str) -> &str {
    let mut rest = exec.trim();
    while !rest.is_empty() {
        let (word, after) = split_first_word(rest);
        let is_assignment = word.contains('=') && !word.starts_with('=');
        if word == "env" || is_assignment {
            rest = after;
            continue;
        }
        return word;
    }
    ""
}

fn split_first_word(text: &str) -> (&str, &str) {
    let text = text.trim_start();
    for quote in ['"', '\''] {
        if let Some(after) = text.strip_prefix(quote) {
            return match after.split_once(quote) {
                Some((word, rest)) => (word, rest.trim_start()),
                None => (after, ""),
            };
        }
    }
    match text.split_once(char::is_whitespace) {
        Some((word, rest)) => (word, rest.trim_start()),
        None => (text, ""),
    }
}

fn icon_path_exists(icon: &str) -> bool {
    let path = if let Some(uri_path) = icon.strip_prefix("file://") {
        PathBuf::from(uri_path)
    } else if let Some(home_path) = icon.strip_prefix("~/") {
        match std::env::var_os("HOME") {
            Some(home) => PathBuf::from(home).join(home_path),
            None => return false,
        }
    } else {
        PathBuf::from(icon)
    };
    path.is_file()
}

fn is_executable_file(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        return path
            .metadata()
            .is_ok_and(|meta| meta.permissions().mode() & 0o111 != 0);
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// True when a program is a file path that exists, or a name in `PATH`.
pub fn program_exists(program: &str) -> bool {
    let program = program.trim();
    if program.is_empty() {
        return false;
    }
    if program.contains('/') || program.starts_with("~/") {
        let path = if let Some(home_path) = program.strip_prefix("~/") {
            match std::env::var_os("HOME") {
                Some(home) => PathBuf::from(home).join(home_path),
                None => return false,
            }
        } else {
            PathBuf::from(program)
        };
        return is_executable_file(&path);
    }
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|dir| is_executable_file(&dir.join(program)))
}

/// Compare two strings by lowercase letters without building new strings.
pub fn cmp_lower(left: &str, right: &str) -> std::cmp::Ordering {
    left.chars()
        .flat_map(char::to_lowercase)
        .cmp(right.chars().flat_map(char::to_lowercase))
}

fn sort_entries(entries: &mut [DesktopEntry]) {
    entries.sort_by(|left, right| {
        cmp_lower(left.display_name(), right.display_name())
            .then_with(|| left.file_name.cmp(&right.file_name))
            .then_with(|| left.source.cmp(&right.source))
    });
}

/// Return the entries shown for a source filter.
///
/// `None` means all effective entries: a local file replaces a system file
/// with the same file name. `Some(Source::System)` returns only the system
/// files, and `Some(Source::Local)` returns only the local files.
pub fn entries_for_source<'a>(
    entries: &'a [DesktopEntry],
    source: Option<Source>,
) -> Vec<&'a DesktopEntry> {
    let mut selected = match source {
        Some(source) => entries
            .iter()
            .filter(|entry| entry.source == source)
            .collect::<Vec<_>>(),
        None => {
            let mut effective: BTreeMap<&str, &DesktopEntry> = BTreeMap::new();
            for entry in entries
                .iter()
                .filter(|entry| entry.source == Source::System)
            {
                effective.insert(&entry.file_name, entry);
            }
            for entry in entries.iter().filter(|entry| entry.source == Source::Local) {
                effective.insert(&entry.file_name, entry);
            }
            effective.into_values().collect()
        }
    };

    selected.sort_by(|left, right| {
        cmp_lower(left.display_name(), right.display_name())
            .then_with(|| left.file_name.cmp(&right.file_name))
            .then_with(|| left.source.cmp(&right.source))
    });
    selected
}

/// Case-insensitive search over names, IDs, and common desktop-entry values.
#[cfg(test)]
pub fn matches_query(entry: &DesktopEntry, query: &str) -> bool {
    let query = query.trim().to_lowercase();
    matches_query_lower(entry, &query)
}

/// Search with a query that is already trimmed and lowercase.
/// ASCII text is compared without building new strings.
pub fn matches_query_lower(entry: &DesktopEntry, query_lower: &str) -> bool {
    if query_lower.is_empty() {
        return true;
    }

    let fields = &entry.fields;
    [
        fields.name.as_str(),
        fields.generic_name.as_str(),
        fields.comment.as_str(),
        fields.exec.as_str(),
        fields.icon.as_str(),
        fields.categories.as_str(),
        fields.keywords.as_str(),
        fields.mime_type.as_str(),
        fields.try_exec.as_str(),
        entry.file_name.as_str(),
    ]
    .into_iter()
    .any(|value| contains_ignore_case(value, query_lower))
}

fn contains_ignore_case(haystack: &str, query_lower: &str) -> bool {
    if query_lower.is_empty() {
        return true;
    }
    if haystack.is_ascii() && query_lower.is_ascii() {
        let needle = query_lower.as_bytes();
        return haystack
            .as_bytes()
            .windows(needle.len())
            .any(|window| window.eq_ignore_ascii_case(needle));
    }
    haystack.to_lowercase().contains(query_lower)
}

/// Parse the `[Desktop Entry]` group. Returns `None` when the group is absent.
pub fn parse_fields(raw: &str) -> Option<EntryFields> {
    let mut fields = EntryFields::default();
    let mut in_desktop_entry = false;
    let mut found_group = false;
    // Index of the current `[Desktop Action <id>]` group, if any.
    let mut current_action: Option<usize> = None;

    for line in raw.lines() {
        let line = line.trim_start_matches('\u{feff}');
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            in_desktop_entry = trimmed == "[Desktop Entry]";
            found_group |= in_desktop_entry;
            current_action = action_id_of_group(trimmed).map(|id| {
                fields.actions_groups.push(ActionGroup {
                    id: id.to_owned(),
                    name: String::new(),
                    exec: String::new(),
                    icon: String::new(),
                });
                fields.actions_groups.len() - 1
            });
            continue;
        }
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }

        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if let Some(index) = current_action {
            let action = &mut fields.actions_groups[index];
            match key {
                "Name" => action.name = decode_string(value),
                // Exec has its own quoting rules. Keep it verbatim.
                "Exec" => action.exec = value.to_owned(),
                "Icon" => action.icon = decode_string(value),
                _ => {}
            }
            continue;
        }
        if !in_desktop_entry {
            continue;
        }
        match key {
            "Type" => fields.entry_type = value.trim().to_owned(),
            "Version" => fields.version = value.trim().to_owned(),
            "Name" => fields.name = decode_string(value),
            "GenericName" => fields.generic_name = decode_string(value),
            "Comment" => fields.comment = decode_string(value),
            // Exec has its own quoting rules. Keep it verbatim.
            "Exec" => fields.exec = value.to_owned(),
            "Icon" => fields.icon = decode_string(value),
            // List values keep their semicolons so the editor can write them back.
            "Categories" => fields.categories = value.to_owned(),
            "Keywords" => fields.keywords = value.to_owned(),
            "Path" => fields.working_dir = decode_string(value),
            "OnlyShowIn" => fields.only_show_in = value.to_owned(),
            "NotShowIn" => fields.not_show_in = value.to_owned(),
            "DBusActivatable" => {
                fields.dbus_activatable = value.trim().eq_ignore_ascii_case("true")
            }
            "TryExec" => fields.try_exec = decode_string(value),
            "MimeType" => fields.mime_type = value.to_owned(),
            "Actions" => fields.actions = value.to_owned(),
            "StartupNotify" => fields.startup_notify = value.trim().eq_ignore_ascii_case("true"),
            "StartupWMClass" => fields.startup_wm_class = decode_string(value),
            "Terminal" => fields.terminal = value.trim().eq_ignore_ascii_case("true"),
            "NoDisplay" => fields.no_display = value.trim().eq_ignore_ascii_case("true"),
            "Hidden" => fields.hidden = value.trim().eq_ignore_ascii_case("true"),
            _ => {
                if localized_base(key).is_some() {
                    fields.localized.push(LocalizedText {
                        key: key.to_owned(),
                        value: decode_string(value),
                    });
                }
            }
        }
    }

    found_group.then_some(fields)
}

/// Apply edited fields to the original file text.
///
/// Only fields whose values changed are rewritten. Every other line, including
/// comments, localized keys, and other groups, is kept byte-for-byte apart from
/// the file's line endings being normalized to its existing style.
pub fn render_fields(raw: &str, old: &EntryFields, new: &EntryFields) -> String {
    let mut pending: Vec<(String, String)> = Vec::new();
    // Keys the user cleared. Their line is removed from the file.
    // No empty `Key=` line is written for them.
    let mut removals: Vec<String> = Vec::new();

    macro_rules! update_string {
        ($field:ident, $key:literal) => {
            if new.$field != old.$field {
                pending.push(($key.to_owned(), encode_string(&new.$field)));
            }
        };
    }

    // Optional keys: a cleared value removes the line from the file.
    macro_rules! update_optional_string {
        ($field:ident, $key:literal) => {
            if new.$field != old.$field {
                if new.$field.trim().is_empty() {
                    removals.push($key.to_owned());
                } else {
                    pending.push(($key.to_owned(), encode_string(&new.$field)));
                }
            }
        };
    }

    update_string!(name, "Name");
    update_optional_string!(generic_name, "GenericName");
    update_optional_string!(comment, "Comment");
    update_optional_string!(version, "Version");
    update_optional_string!(try_exec, "TryExec");
    update_string!(exec, "Exec");
    update_optional_string!(icon, "Icon");
    update_optional_string!(categories, "Categories");
    update_optional_string!(keywords, "Keywords");
    update_optional_string!(mime_type, "MimeType");
    update_optional_string!(actions, "Actions");
    update_optional_string!(working_dir, "Path");
    update_optional_string!(startup_wm_class, "StartupWMClass");
    update_optional_string!(only_show_in, "OnlyShowIn");
    update_optional_string!(not_show_in, "NotShowIn");

    if new.terminal != old.terminal {
        pending.push(("Terminal".to_owned(), bool_value(new.terminal).to_owned()));
    }

    if new.dbus_activatable != old.dbus_activatable {
        pending.push((
            "DBusActivatable".to_owned(),
            bool_value(new.dbus_activatable).to_owned(),
        ));
    }

    if new.startup_notify != old.startup_notify {
        pending.push((
            "StartupNotify".to_owned(),
            bool_value(new.startup_notify).to_owned(),
        ));
    }

    if new.no_display != old.no_display || new.hidden != old.hidden {
        pending.push(("NoDisplay".to_owned(), bool_value(new.no_display).to_owned()));
        pending.push(("Hidden".to_owned(), bool_value(new.hidden).to_owned()));
    }

    // Localized values: change lines in place, add new keys at the end of
    // the group, and remove a line when its value is cleared or the row is
    // removed.
    for old_text in &old.localized {
        match new
            .localized
            .iter()
            .find(|text| text.key == old_text.key)
        {
            Some(new_text) if new_text.value != old_text.value => {
                if new_text.value.trim().is_empty() {
                    removals.push(old_text.key.clone());
                } else {
                    pending.push((old_text.key.clone(), encode_string(&new_text.value)));
                }
            }
            None => removals.push(old_text.key.clone()),
            _ => {}
        }
    }
    for new_text in &new.localized {
        if !new_text.value.trim().is_empty()
            && !old
                .localized
                .iter()
                .any(|old_text| old_text.key == new_text.key)
        {
            pending.push((new_text.key.clone(), encode_string(&new_text.value)));
        }
    }

    let newline = if raw.contains("\r\n") { "\r\n" } else { "\n" };
    let had_trailing_newline = raw.ends_with('\n');
    let lines = raw
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line).to_owned())
        .collect::<Vec<_>>();
    // `split` leaves one empty item after a trailing newline. Drop it here and
    // add the terminator back after joining.
    let lines = if had_trailing_newline && lines.last().is_some_and(String::is_empty) {
        &lines[..lines.len() - 1]
    } else {
        &lines[..]
    };

    let mut out: Vec<String> = Vec::with_capacity(lines.len() + pending.len());
    let mut in_desktop_entry = false;
    let mut found_group = false;
    // Pending edits for the current `[Desktop Action <id>]` group.
    let mut action_pending: Vec<(String, String)> = Vec::new();
    let mut action_removals: Vec<String> = Vec::new();
    let mut current_action: Option<usize> = None;
    let mut skipping_action = false;
    let added_actions: Vec<&ActionGroup> = new
        .actions_groups
        .iter()
        .filter(|group| {
            !old.actions_groups
                .iter()
                .any(|old_group| old_group.id == group.id)
        })
        .collect();
    let mut appended_added = false;

    for line in lines {
        let trimmed = line.trim_start_matches('\u{feff}').trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            if in_desktop_entry {
                flush_pending(&mut out, &mut pending);
            }
            if current_action.is_some() && !skipping_action {
                flush_pending(&mut out, &mut action_pending);
            }
            if skipping_action && !in_desktop_entry {
                append_added_actions(&mut out, &added_actions, &mut appended_added);
            }
            skipping_action = false;
            in_desktop_entry = trimmed == "[Desktop Entry]";
            found_group |= in_desktop_entry;
            current_action = action_id_of_group(trimmed)
                .and_then(|id| old.actions_groups.iter().position(|group| group.id == id));
            if let Some(index) = current_action {
                if !new
                    .actions_groups
                    .iter()
                    .any(|group| group.id == old.actions_groups[index].id)
                {
                    skipping_action = true;
                    action_pending.clear();
                    action_removals.clear();
                    continue;
                }
                action_pending.clear();
                action_removals.clear();
                let (old_action, new_action) =
                    (&old.actions_groups[index], &new.actions_groups[index]);
                macro_rules! update_action_string {
                    ($field:ident, $key:literal) => {
                        if new_action.$field != old_action.$field {
                            if new_action.$field.trim().is_empty() {
                                action_removals.push($key.to_owned());
                            } else {
                                action_pending
                                    .push(($key.to_owned(), encode_string(&new_action.$field)));
                            }
                        }
                    };
                }
                update_action_string!(name, "Name");
                update_action_string!(icon, "Icon");
                if new_action.exec != old_action.exec {
                    if new_action.exec.trim().is_empty() {
                        action_removals.push("Exec".to_owned());
                    } else {
                        action_pending.push(("Exec".to_owned(), new_action.exec.clone()));
                    }
                }
            }
            out.push(line.clone());
            continue;
        }

        if skipping_action {
            continue;
        }

        if let Some(_) = current_action
            && let Some((key, _)) = line.split_once('=')
        {
            let key = key.trim();
            if let Some(position) = action_removals
                .iter()
                .position(|removed_key| removed_key == key)
            {
                action_removals.remove(position);
                continue;
            }
            if let Some(position) = action_pending
                .iter()
                .position(|(pending_key, _)| pending_key == key)
            {
                let (_, value) = action_pending.remove(position);
                out.push(format!("{key}={value}"));
                continue;
            }
        }

        if in_desktop_entry && let Some((key, _)) = line.split_once('=') {
            let key = key.trim();
            if let Some(position) = removals.iter().position(|removed_key| removed_key == key) {
                removals.remove(position);
                continue;
            }
            if let Some(position) = pending
                .iter()
                .position(|(pending_key, _)| pending_key == key)
            {
                let (_, value) = pending.remove(position);
                out.push(format!("{key}={value}"));
                continue;
            }
        }

        out.push(line.clone());
    }

    if in_desktop_entry {
        flush_pending(&mut out, &mut pending);
    }

    if current_action.is_some() && !skipping_action {
        flush_pending(&mut out, &mut action_pending);
    }
    append_added_actions(&mut out, &added_actions, &mut appended_added);

    if !found_group {
        if out.iter().any(|line| !line.trim().is_empty()) {
            out.push(String::new());
        }
        out.push("[Desktop Entry]".to_owned());
        flush_pending(&mut out, &mut pending);
    }

    let mut rendered = out.join(newline);
    if had_trailing_newline || raw.is_empty() {
        rendered.push_str(newline);
    }
    rendered
}

/// The base key of a localized value such as `Name[de]`, or `None`.
pub fn localized_base(key: &str) -> Option<&'static str> {
    for base in ["Name", "GenericName", "Comment"] {
        if let Some(rest) = key.strip_prefix(base)
            && rest.starts_with('[')
            && rest.ends_with(']')
            && rest.len() > 2
        {
            return Some(base);
        }
    }
    None
}

/// The action id in a `[Desktop Action <id>]` header, or `None`.
fn action_id_of_group(header: &str) -> Option<&str> {
    let inner = header.trim_start_matches('[').trim_end_matches(']');
    inner.strip_prefix("Desktop Action ")
}

fn append_added_actions(out: &mut Vec<String>, added: &[&ActionGroup], appended: &mut bool) {
    if *appended {
        return;
    }
    *appended = true;
    for group in added {
        if !out.last().is_some_and(|line| line.trim().is_empty()) {
            out.push(String::new());
        }
        out.push(format!("[Desktop Action {}]", group.id));
        if !group.name.trim().is_empty() {
            out.push(format!("Name={}", encode_string(&group.name)));
        }
        if !group.exec.trim().is_empty() {
            out.push(format!("Exec={}", group.exec));
        }
        if !group.icon.trim().is_empty() {
            out.push(format!("Icon={}", encode_string(&group.icon)));
        }
    }
}

fn flush_pending(out: &mut Vec<String>, pending: &mut Vec<(String, String)>) {
    for (key, value) in pending.drain(..) {
        out.push(format!("{key}={value}"));
    }
}

fn bool_value(value: bool) -> &'static str {
    if value { "true" } else { "false" }
}

fn decode_string(value: &str) -> String {
    let mut decoded = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            decoded.push(ch);
            continue;
        }
        match chars.next() {
            Some('s') => decoded.push(' '),
            Some('n') => decoded.push('\n'),
            Some('t') => decoded.push('\t'),
            Some('r') => decoded.push('\r'),
            Some('\\') => decoded.push('\\'),
            Some(other) => {
                decoded.push('\\');
                decoded.push(other);
            }
            None => decoded.push('\\'),
        }
    }
    decoded
}

fn encode_string(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '\\' => encoded.push_str("\\\\"),
            '\n' => encoded.push_str("\\n"),
            '\r' => encoded.push_str("\\r"),
            '\t' => encoded.push_str("\\t"),
            _ => encoded.push(ch),
        }
    }
    encoded
}

/// Run `update-desktop-database` for one applications folder so menus
/// see saved changes at once. Returns `None` on success. Returns a short
/// note when the tool is missing or fails. The menu cache is not needed
/// for the save itself, so the caller does not treat a note as an error.
pub fn update_desktop_database(dir: &Path) -> Option<String> {
    if !dir.is_dir() {
        return None;
    }
    match std::process::Command::new("update-desktop-database")
        .arg(dir)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
    {
        Ok(status) if status.success() => None,
        Ok(_) => Some(format!(
            "Could not update the menu database in {}.",
            dir.display()
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Some(
            "update-desktop-database was not found, so the menu cache was not updated."
                .to_owned(),
        ),
        Err(error) => Some(format!("Could not run update-desktop-database: {error}")),
    }
}

/// Check whether this process can open an existing file for writing.
pub fn is_writable(path: &Path) -> bool {
    fs::OpenOptions::new().write(true).open(path).is_ok()
}

/// Save a backup copy of a file before a save overwrites it.
pub fn backup_entry(path: &Path) -> io::Result<PathBuf> {
    let backup = backup_path(path);
    if let Some(parent) = backup.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::copy(path, &backup)?;
    Ok(backup)
}

/// The backup path for a file.
pub fn backup_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().map(ToOwned::to_owned).unwrap_or_default();
    name.push(".nebula-backup");
    path.with_file_name(name)
}

/// Write an entry file.
///
/// Local files are written through a temporary file in the same directory and
/// renamed into place. System files are written in place so this works when
/// the file itself is writable but its directory is not.
pub fn write_entry(path: &Path, content: &str, atomic: bool) -> io::Result<()> {
    if !atomic {
        return fs::write(path, content);
    }

    let parent = path.parent().ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "path has no parent directory")
    })?;
    fs::create_dir_all(parent)?;

    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no file name"))?;
    let temp_path = parent.join(format!(".{file_name}.tmp-{}", std::process::id()));

    let permissions = match fs::metadata(path) {
        Ok(metadata) => metadata.permissions(),
        Err(_) => default_file_permissions(),
    };

    let write_result = (|| {
        let mut file = fs::File::create(&temp_path)?;
        file.write_all(content.as_bytes())?;
        file.sync_all()?;
        fs::set_permissions(&temp_path, permissions)?;
        fs::rename(&temp_path, path)
    })();

    if write_result.is_err() {
        let _ = fs::remove_file(&temp_path);
    }
    write_result
}

#[cfg(unix)]
fn default_file_permissions() -> fs::Permissions {
    use std::os::unix::fs::PermissionsExt;
    fs::Permissions::from_mode(0o644)
}

#[cfg(not(unix))]
fn default_file_permissions() -> fs::Permissions {
    fs::metadata(".")
        .expect("current directory metadata")
        .permissions()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "# Keep this comment\n[Desktop Entry]\nType=Application\nName=Old Name\nName[de]=Alter Name\nGenericName=Text Editor\nComment=Edit files\nExec=editor --new-window %F\nIcon=editor\nCategories=Utility;TextEditor;\nKeywords=text;editor;\nTerminal=false\nNoDisplay=false\nX-Custom=keep-me\n\n[Desktop Action new]\nName=New Document\nExec=editor --new\n";

    #[test]
    fn parses_desktop_group_and_ignores_actions() {
        let fields = parse_fields(SAMPLE).expect("desktop group");
        assert_eq!(fields.name, "Old Name");
        assert_eq!(fields.generic_name, "Text Editor");
        assert_eq!(fields.comment, "Edit files");
        assert_eq!(fields.exec, "editor --new-window %F");
        assert_eq!(fields.categories, "Utility;TextEditor;");
        assert!(fields.visible());
        assert!(!fields.terminal);
    }

    #[test]
    fn renders_only_changed_fields_and_preserves_the_rest() {
        let old = parse_fields(SAMPLE).unwrap();
        let mut new = old.clone();
        new.name = "New Name".to_owned();
        new.comment = "Line one\nLine two".to_owned();
        new.set_visible(false);

        let rendered = render_fields(SAMPLE, &old, &new);
        assert!(rendered.starts_with("# Keep this comment\n[Desktop Entry]\n"));
        assert!(rendered.contains("\nName=New Name\n"));
        assert!(rendered.contains("\nName[de]=Alter Name\n"));
        assert!(rendered.contains("\nComment=Line one\\nLine two\n"));
        assert!(rendered.contains("\nGenericName=Text Editor\n"));
        assert!(rendered.contains("\nExec=editor --new-window %F\n"));
        assert!(rendered.contains("\nNoDisplay=true\n"));
        assert!(rendered.contains("\nHidden=false\n"));
        assert!(rendered.contains("\nX-Custom=keep-me\n"));
        assert!(rendered.contains("[Desktop Action new]\nName=New Document\nExec=editor --new\n"));

        let reparsed = parse_fields(&rendered).unwrap();
        assert_eq!(reparsed, new);
        // The localized name and action name were not touched.
        assert_eq!(rendered.matches("Name[de]=Alter Name").count(), 1);
        assert_eq!(rendered.matches("Name=New Document").count(), 1);
        assert_eq!(reparsed.actions_groups, new.actions_groups);
    }

    #[test]
    fn action_groups_round_trip_and_edits_stay_in_their_group() {
        let raw = "# Keep this comment\n[Desktop Entry]\nType=Application\nName=App\nExec=app\nActions=NewWindow;OpenFolder;\n\n# First action\n[Desktop Action NewWindow]\n# Keep inner comment\nName=Old Window\nName[de]=Alt\nExec=app --new\nIcon=old-icon\nX-Custom=keep-me\n\n[Desktop Action OpenFolder]\nName=Open Folder\nExec=app --folder\n";
        let old = parse_fields(raw).unwrap();
        assert_eq!(old.actions_groups.len(), 2);
        assert_eq!(old.actions_groups[0].id, "NewWindow");
        assert_eq!(old.actions_groups[0].name, "Old Window");
        assert_eq!(old.actions_groups[0].exec, "app --new");
        assert_eq!(old.actions_groups[0].icon, "old-icon");
        assert_eq!(old.actions_groups[1].id, "OpenFolder");
        let mut new = old.clone();
        new.actions_groups[0].name = "New Window".to_owned();
        new.actions_groups[0].exec = "app --window %U".to_owned();
        new.actions_groups[0].icon.clear();
        new.actions_groups[1].name = "Open the folder".to_owned();
        let rendered = render_fields(raw, &old, &new);
        assert!(rendered.starts_with("# Keep this comment\n"));
        assert!(
            rendered
                .contains("\n# First action\n[Desktop Action NewWindow]\n# Keep inner comment\n")
        );
        assert!(rendered.contains("\nName=New Window\nName[de]=Alt\n"));
        assert!(rendered.contains("\nExec=app --window %U\n"));
        assert!(!rendered.contains("Icon=old-icon"));
        assert!(rendered.contains("\nX-Custom=keep-me\n"));
        assert!(
            rendered
                .contains("[Desktop Action OpenFolder]\nName=Open the folder\nExec=app --folder\n")
        );
        assert_eq!(parse_fields(&rendered).unwrap(), new);
    }

    #[test]
    fn missing_keys_are_added_to_the_desktop_group() {
        let raw = "[Desktop Entry]\nType=Application\nName=Editor\nExec=editor\n\n[Desktop Action new]\nName=New\n";
        let old = parse_fields(raw).unwrap();
        let mut new = old.clone();
        new.icon = "editor-icon".to_owned();
        new.set_visible(false);

        let rendered = render_fields(raw, &old, &new);
        let action_at = rendered.find("[Desktop Action new]").unwrap();
        let icon_at = rendered.find("Icon=editor-icon").unwrap();
        let no_display_at = rendered.find("NoDisplay=true").unwrap();
        assert!(icon_at < action_at);
        assert!(no_display_at < action_at);
        assert_eq!(parse_fields(&rendered).unwrap(), new);
    }

    #[test]
    fn local_entry_overrides_system_entry() {
        let system = DesktopEntry {
            source: Source::System,
            file_name: "editor.desktop".into(),
            path: PathBuf::from("/usr/share/applications/editor.desktop"),
            fields: EntryFields {
                name: "Editor".into(),
                ..EntryFields::default()
            },
        };
        let mut local = system.clone();
        local.source = Source::Local;
        local.path = PathBuf::from("/home/user/.local/share/applications/editor.desktop");
        local.fields.name = "My Editor".into();

        let entries = vec![system, local.clone()];
        let effective = entries_for_source(&entries, None);
        assert_eq!(effective.len(), 1);
        assert_eq!(effective[0].fields.name, "My Editor");
        assert_eq!(entries_for_source(&entries, Some(Source::System)).len(), 1);
        assert_eq!(entries_for_source(&entries, Some(Source::Local)).len(), 1);
        assert!(matches_query(&local, "MY EDITOR"));
        assert!(matches_query(&local, "editor.desktop"));
        assert!(!matches_query(&local, "browser"));
    }

    #[test]
    fn hidden_flag_hides_entries() {
        let mut fields = EntryFields {
            hidden: true,
            ..EntryFields::default()
        };
        assert!(!fields.visible());
        // Showing clears both flags, so the app returns to menus.
        fields.set_visible(true);
        assert!(fields.visible());
        assert!(!fields.no_display);
        assert!(!fields.hidden);
        fields.hidden = true;
        assert!(!fields.visible());
        // Hide sets NoDisplay only. It does not clear Hidden.
        fields.set_visible(false);
        assert!(!fields.visible());
        assert!(fields.no_display);
        assert!(fields.hidden);
    }

    #[test]
    fn spec_1_1_keys_round_trip() {
        let raw = "[Desktop Entry]\nType=Application\nVersion=1.1\nName=App\nExec=app\nTryExec=app-bin\nMimeType=text/plain;\nActions=NewWindow;\nOnlyShowIn=COSMIC;\nDBusActivatable=true\nStartupNotify=true\nStartupWMClass=AppClass\n\n[Desktop Action NewWindow]\nName=New Window\nExec=app --new\n";
        let old = parse_fields(raw).unwrap();
        assert_eq!(old.version, "1.1");
        assert_eq!(old.try_exec, "app-bin");
        assert_eq!(old.mime_type, "text/plain;");
        assert_eq!(old.actions, "NewWindow;");
        assert_eq!(old.only_show_in, "COSMIC;");
        assert!(old.dbus_activatable);
        assert!(old.startup_notify);
        assert_eq!(old.startup_wm_class, "AppClass");
        let mut new = old.clone();
        new.dbus_activatable = false;
        new.startup_notify = false;
        new.version = "1.1".to_owned();
        new.mime_type = "image/png;".to_owned();
        let rendered = render_fields(raw, &old, &new);
        assert!(rendered.contains("\nDBusActivatable=false\n"));
        assert!(rendered.contains("\nStartupNotify=false\n"));
        assert!(rendered.contains("\nMimeType=image/png;\n"));
        assert!(rendered.contains("[Desktop Action NewWindow]\nName=New Window\nExec=app --new\n"));
        assert_eq!(parse_fields(&rendered).unwrap(), new);
    }

    #[test]
    fn cleared_spec_fields_remove_their_line() {
        let raw = "# Keep this comment\n[Desktop Entry]\nType=Application\nVersion=1.1\nName=App\nExec=app\nOnlyShowIn=COSMIC;\nMimeType=text/plain;\n\n[Desktop Action NewWindow]\nName=New Window\nExec=app --new\n";
        let old = parse_fields(raw).unwrap();
        let mut new = old.clone();
        new.version.clear();
        new.only_show_in.clear();
        new.mime_type.clear();
        let rendered = render_fields(raw, &old, &new);
        assert!(!rendered.contains("Version="));
        assert!(!rendered.contains("OnlyShowIn="));
        assert!(!rendered.contains("MimeType="));
        assert!(!rendered.contains("Version=\n"));
        assert!(rendered.starts_with("# Keep this comment\n"));
        assert!(rendered.contains("\nName=App\n"));
        assert!(rendered.contains("[Desktop Action NewWindow]\nName=New Window\nExec=app --new\n"));
        assert_eq!(parse_fields(&rendered).unwrap(), new);
    }

    #[test]
    fn hide_sets_only_no_display_in_file() {
        let raw = "[Desktop Entry]\nType=Application\nName=App\nExec=app\nNoDisplay=false\nHidden=false\n";
        let old = parse_fields(raw).unwrap();
        let mut new = old.clone();
        new.set_visible(false);
        let rendered = render_fields(raw, &old, &new);
        assert!(rendered.contains("\nNoDisplay=true\n"));
        assert!(rendered.contains("\nHidden=false\n"));
        // Show again: only NoDisplay changes back.
        let shown = parse_fields(&rendered).unwrap();
        let mut back = shown.clone();
        back.set_visible(true);
        let rendered2 = render_fields(&rendered, &shown, &back);
        assert!(rendered2.contains("\nNoDisplay=false\n"));
        assert!(rendered2.contains("\nHidden=false\n"));
        assert!(parse_fields(&rendered2).unwrap().visible());
    }

    fn temp_dir(label: &str) -> PathBuf {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("nebula-{label}-{}-{unique}", std::process::id()))
    }

    #[test]
    fn scan_reads_both_directories_and_ignores_non_applications() {
        let root = temp_dir("scan");
        let system = root.join("system");
        let local = root.join("local");
        fs::create_dir_all(&system).unwrap();
        fs::create_dir_all(&local).unwrap();

        fs::write(
            system.join("editor.desktop"),
            "[Desktop Entry]\nType=Application\nName=System Editor\nExec=system-editor\n",
        )
        .unwrap();
        fs::write(
            local.join("editor.desktop"),
            "[Desktop Entry]\nType=Application\nName=Local Editor\nExec=local-editor\nNoDisplay=true\n",
        )
        .unwrap();
        fs::write(
            local.join("link.desktop"),
            "[Desktop Entry]\nType=Link\nName=Website\nURL=https://example.com\n",
        )
        .unwrap();
        fs::write(local.join("notes.txt"), "not an entry").unwrap();

        let result = scan(&system, &local);
        assert!(result.warnings.is_empty());
        assert_eq!(result.entries.len(), 2);
        assert_eq!(result.entries[0].source, Source::Local);
        assert_eq!(result.entries[1].source, Source::System);

        let effective = entries_for_source(&result.entries, None);
        assert_eq!(effective.len(), 1);
        assert_eq!(effective[0].fields.name, "Local Editor");
        assert!(!effective[0].fields.visible());

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn write_entry_creates_and_replaces_local_files() {
        let root = temp_dir("write");
        let path = root.join("override.desktop");

        write_entry(&path, "[Desktop Entry]\nName=First\n", true).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "[Desktop Entry]\nName=First\n"
        );

        write_entry(&path, "[Desktop Entry]\nName=Second\n", true).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "[Desktop Entry]\nName=Second\n"
        );

        let leftovers = fs::read_dir(&root)
            .unwrap()
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().contains(".tmp-"))
            .count();
        assert_eq!(leftovers, 0);

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn added_action_group_is_appended_and_list_mismatch_is_reported() {
        let raw = "[Desktop Entry]\nType=Application\nName=App\nExec=app\nActions=new;\n\n[Desktop Action new]\nName=New\nExec=app --new\n";
        let old = parse_fields(raw).unwrap();
        let mut new = old.clone();
        assert!(new.action_mismatches().is_empty());

        // Add a group the way the editor does: new id, plus list entry.
        let id = new.free_action_id("new-action");
        new.actions_groups.push(ActionGroup {
            id: id.clone(),
            name: "Extra".to_owned(),
            exec: "app --extra".to_owned(),
            icon: String::new(),
        });
        let mut ids = new.action_list();
        ids.push(id);
        new.set_action_list(&ids);
        assert_eq!(new.actions, "new;new-action;");
        assert!(new.action_mismatches().is_empty());

        let rendered = render_fields(raw, &old, &new);
        assert!(rendered.contains("\nActions=new;new-action;\n"));
        assert!(rendered.contains("[Desktop Action new-action]\nName=Extra\nExec=app --extra\n"));
        let back = parse_fields(&rendered).unwrap();
        assert_eq!(back.actions_groups.len(), 2);
        assert!(back.action_mismatches().is_empty());

        // A list name without a group, and a group not in the list, both warn.
        let mut broken = new.clone();
        broken.actions_groups.pop();
        let problems = broken.action_mismatches();
        assert_eq!(problems.len(), 1);
        assert!(problems[0].contains("new-action"));
        let mut orphan = new.clone();
        orphan.set_action_list(&["new".to_owned()]);
        let problems = orphan.action_mismatches();
        assert_eq!(problems.len(), 1);
        assert!(problems[0].contains("new-action"));
        // Ids are unique even when the base name is taken.
        assert_eq!(new.free_action_id("new-action"), "new-action-2");
    }

    #[test]
    fn removed_action_group_lines_are_dropped_when_saved() {
        let raw = "[Desktop Entry]\nType=Application\nName=App\nExec=app\nActions=new;old;\n\n[Desktop Action new]\nName=New\nExec=app --new\n\n[Desktop Action old]\nName=Old\nExec=app --old\nX-Keep=1\n";
        let old = parse_fields(raw).unwrap();
        let mut new = old.clone();
        new.actions_groups.retain(|group| group.id != "old");
        new.set_action_list(&["new".to_owned()]);
        assert!(new.action_mismatches().is_empty());

        let rendered = render_fields(raw, &old, &new);
        assert!(!rendered.contains("[Desktop Action old]"));
        assert!(!rendered.contains("app --old"));
        assert!(!rendered.contains("X-Keep"));
        assert!(rendered.contains("\nActions=new;\n"));
        assert!(rendered.contains("[Desktop Action new]\nName=New\nExec=app --new\n"));
        let back = parse_fields(&rendered).unwrap();
        assert_eq!(back.actions_groups.len(), 1);
        assert_eq!(back.actions_groups[0].id, "new");
    }

    #[test]
    fn problems_find_missing_program_and_fields() {
        let mut fields = EntryFields {
            name: "App".into(),
            exec: "sh -c true".into(),
            icon: "known-icon".into(),
            try_exec: "definitely-not-a-real-program-xyz".into(),
            ..EntryFields::default()
        };
        let mut icon_found = |name: &str| name == "known-icon";
        let problems = fields.problems(&mut icon_found);
        assert_eq!(problems.len(), 1);
        assert!(problems[0].contains("definitely-not-a-real-program-xyz"));

        let empty = EntryFields::default();
        let mut none = |_: &str| false;
        let problems = empty.problems(&mut none);
        assert!(problems.iter().any(|p| p.contains("Name is empty")));
        assert!(problems.iter().any(|p| p.contains("Command is empty")));

        fields.exec = "/no/such/program --flag".into();
        fields.icon = "missing-icon".into();
        fields.try_exec.clear();
        let problems = fields.problems(&mut none);
        assert!(problems.iter().any(|p| p.contains("/no/such/program")));
        assert!(problems.iter().any(|p| p.contains("missing-icon")));
    }

    #[test]
    fn exec_program_skips_env_and_quotes() {
        assert_eq!(exec_program("sh -c true"), "sh");
        assert_eq!(exec_program("\"my app\" --flag"), "my app");
        assert_eq!(exec_program("env FOO=bar app --x"), "app");
        assert_eq!(exec_program("FOO=bar app"), "app");
        assert_eq!(exec_program(""), "");
    }

    #[test]
    fn localized_keys_parse_edit_add_and_remove() {
        let raw = "[Desktop Entry]\nType=Application\nName=App\nName[de]=Alt\nComment[de]=Kommentar\nExec=app\n";
        let old = parse_fields(raw).unwrap();
        assert_eq!(old.localized.len(), 2);
        assert_eq!(old.localized[0].key, "Name[de]");
        assert_eq!(old.localized[0].value, "Alt");
        assert_eq!(old.localized[1].key, "Comment[de]");

        let mut new = old.clone();
        new.localized[0].value = "Neu".to_owned();
        new.localized[1].value.clear();
        new.localized.push(LocalizedText {
            key: "Name[fr]".to_owned(),
            value: "Nouveau".to_owned(),
        });
        // An empty new row is not written.
        new.localized.push(LocalizedText {
            key: "Comment[fr]".to_owned(),
            value: String::new(),
        });
        let rendered = render_fields(raw, &old, &new);
        assert!(rendered.contains("\nName[de]=Neu\n"));
        assert!(!rendered.contains("Comment[de]"));
        assert!(rendered.contains("\nName[fr]=Nouveau\n"));
        assert!(!rendered.contains("Comment[fr]"));
        let back = parse_fields(&rendered).unwrap();
        assert_eq!(back.localized.len(), 2);
        assert_eq!(back.localized[0].key, "Name[de]");
        assert_eq!(back.localized[1].key, "Name[fr]");
        assert_eq!(back.name, "App");
        assert_eq!(localized_base("Name[de]"), Some("Name"));
        assert_eq!(localized_base("Name[]"), None);
        assert_eq!(localized_base("Name"), None);
    }

    #[test]
    fn missing_folder_skips_the_menu_database_step() {
        assert!(update_desktop_database(Path::new("/no/such/folder")).is_none());
    }

    #[test]
    fn backup_entry_copies_the_file_beside_it() {
        let root = temp_dir("backup");
        fs::create_dir_all(&root).unwrap();
        let path = root.join("app.desktop");
        fs::write(&path, "Name=Before\n").unwrap();

        let backup = backup_entry(&path).unwrap();
        assert_eq!(backup, root.join("app.desktop.nebula-backup"));
        assert_eq!(backup_path(&path), backup);
        assert_eq!(fs::read_to_string(&backup).unwrap(), "Name=Before\n");

        // A second backup overwrites the first copy.
        fs::write(&path, "Name=After\n").unwrap();
        backup_entry(&path).unwrap();
        assert_eq!(fs::read_to_string(&backup).unwrap(), "Name=After\n");

        fs::remove_dir_all(&root).unwrap();
    }
}
