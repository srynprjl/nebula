use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Mutex, OnceLock};

use cosmic::Application;
use cosmic::app::Core;
use cosmic::iced::alignment::{Horizontal, Vertical};
use cosmic::iced::keyboard::{self, Key, Modifiers};
use cosmic::iced::window;
use cosmic::iced::{Alignment, Length, Size, Subscription};
use cosmic::prelude::*;
use cosmic::widget::icon::Handle;
use cosmic::widget::{self, about::About, icon, menu, nav_bar};

use crate::desktop::{self, DesktopEntry, EntryFields, EntryKey, Source};
use crate::icons::{self, ThemeIcons};
use std::cmp::Ordering;

const APP_ID: &str = "dev.sysnefo.Nebula";
const APP_ICON: &[u8] = include_bytes!("../resources/dev.sysnefo.Nebula.svg");
const WINDOW_TITLE: &str = "Nebula";
/// Config version and key for the saved “Hidden apps last” choice.
const CONFIG_VERSION: u64 = 1;
const GROUP_HIDDEN_KEY: &str = "group_hidden_apps";
const HIDE_HIDDEN_KEY: &str = "hide_hidden_apps";
const SORT_MODE_KEY: &str = "sort_mode";
const VIEW_MODE_KEY: &str = "view_mode";
const WINDOW_WIDTH_KEY: &str = "window_width";
const WINDOW_HEIGHT_KEY: &str = "window_height";
const MIN_WINDOW_WIDTH: f32 = 860.0;
const MIN_WINDOW_HEIGHT: f32 = 600.0;
const MAX_WINDOW_WIDTH: f32 = 7680.0;
const MAX_WINDOW_HEIGHT: f32 = 4320.0;
const SIDEBAR_WIDTH: f32 = 350.0;
// One fixed size for every grid tile. The sidebar text area is
// SIDEBAR_WIDTH minus the panel padding (space_m = 16 on each side):
// 318. Three tiles plus two gaps of 8 fill it: 3 * 100 + 2 * 8 = 316.
// A fixed width stops a long name from stretching its tile.
const GRID_COLUMNS: usize = 3;
const TILE_WIDTH: f32 = 100.0;
// Icon 48 + spacing 4 + name 2 lines * 17 + spacing 4 + badges 12 = 102,
// inside a fixed content height of 104. The button adds its own padding,
// so the total tile height is TILE_HEIGHT + 16 = 120. A fixed height
// stops a one-line name from making a shorter tile than a two-line name.
const TILE_HEIGHT: f32 = 104.0;
// Compact grid: 4 tiles plus 3 gaps of 8 fit the 318px text area:
// 4 * 72 + 3 * 8 = 312. Icon 28 + name 16 + badges 12 + spacing = 60
// fits inside the 70px row height with 4px padding.
const COMPACT_GRID_COLUMNS: usize = 4;
const COMPACT_TILE_WIDTH: f32 = 72.0;
const COMPACT_TILE_HEIGHT: f32 = 60.0;
const COMPACT_ROW_HEIGHT: f32 = 70.0;
// One row per app in the list view.
const LIST_ROW_HEIGHT: f32 = 40.0;
const FALLBACK_APP_ICON: &str = "application-x-executable-symbolic";
/// Widget id of the sidebar search field, for the Ctrl+F shortcut.
const SEARCH_INPUT_ID: &str = "app-search";
/// How many icons the browser shows for one step. More load on demand.
const ICON_PAGE: usize = 120;

static ICON_CACHE: Mutex<Option<HashMap<String, Option<Handle>>>> = Mutex::new(None);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    All,
    System,
    Local,
    Settings,
}

impl Page {
    fn title(self) -> &'static str {
        match self {
            Self::All => "Applications",
            Self::System => "System entries",
            Self::Local => "Local entries",
            Self::Settings => "Settings",
        }
    }

    fn source(self) -> Option<Source> {
        match self {
            Self::System => Some(Source::System),
            Self::Local => Some(Source::Local),
            Self::All | Self::Settings => None,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Field {
    Name,
    GenericName,
    Comment,
    Version,
    Exec,
    TryExec,
    Icon,
    Categories,
    Keywords,
    MimeType,
    Actions,
    OnlyShowIn,
    NotShowIn,
    StartupWMClass,
    WorkingDir,
}

/// Fields of one `[Desktop Action <id>]` group.
#[derive(Clone, Copy, Debug)]
pub enum ActionField {
    Name,
    Exec,
    Icon,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortMode {
    NameAsc,
    NameDesc,
    FileNameAsc,
    FileNameDesc,
    Categories,
    Source,
    HiddenFirst,
}

/// How many saves Undo can step back through.
const MAX_UNDO_STEPS: usize = 20;

/// One saved file and the bytes it had before the save.
/// `before` is None when the save made a new file.
#[derive(Clone, Debug)]
struct SaveHistory {
    path: PathBuf,
    key: EntryKey,
    before: Option<Vec<u8>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewMode {
    Grid,
    Compact,
    List,
}

impl ViewMode {
    const ALL: [Self; 3] = [Self::Grid, Self::Compact, Self::List];

    const ALL_LABELS: [&'static str; 3] = ["Grid (3 columns)", "Compact grid (4 columns)", "List"];

    fn from_index(index: usize) -> Self {
        Self::ALL.get(index).copied().unwrap_or(Self::Grid)
    }

    fn index(self) -> usize {
        Self::ALL.iter().position(|mode| *mode == self).unwrap_or(0)
    }

    fn columns(self) -> usize {
        match self {
            Self::Grid => GRID_COLUMNS,
            Self::Compact => COMPACT_GRID_COLUMNS,
            Self::List => 1,
        }
    }

    /// Height of one row, without the gap between rows.
    fn row_height(self) -> f32 {
        match self {
            Self::Grid => TILE_HEIGHT + 16.0,
            Self::Compact => COMPACT_ROW_HEIGHT,
            Self::List => LIST_ROW_HEIGHT,
        }
    }
}

impl SortMode {
    const ALL: [Self; 7] = [
        Self::NameAsc,
        Self::NameDesc,
        Self::FileNameAsc,
        Self::FileNameDesc,
        Self::Categories,
        Self::Source,
        Self::HiddenFirst,
    ];

    const ALL_LABELS: [&'static str; 7] = [
        "Name (A-Z)",
        "Name (Z-A)",
        "File name (A-Z)",
        "File name (Z-A)",
        "Categories",
        "Source",
        "Hidden first",
    ];

    fn from_index(index: usize) -> Self {
        Self::ALL.get(index).copied().unwrap_or(Self::NameAsc)
    }

    fn index(self) -> usize {
        Self::ALL.iter().position(|mode| *mode == self).unwrap_or(0)
    }

    fn compare(self, left: &DesktopEntry, right: &DesktopEntry) -> Ordering {
        match self {
            Self::NameAsc => desktop::cmp_lower(left.display_name(), right.display_name()),
            Self::NameDesc => desktop::cmp_lower(right.display_name(), left.display_name()),
            Self::FileNameAsc => desktop::cmp_lower(&left.file_name, &right.file_name),
            Self::FileNameDesc => desktop::cmp_lower(&right.file_name, &left.file_name),
            Self::Categories => {
                let left_cats = left.fields.categories.trim_start_matches(';');
                let right_cats = right.fields.categories.trim_start_matches(';');
                desktop::cmp_lower(left_cats, right_cats).then_with(|| {
                    desktop::cmp_lower(left.display_name(), right.display_name())
                })
            }
            Self::Source => left.source.cmp(&right.source).then_with(|| {
                desktop::cmp_lower(left.display_name(), right.display_name())
            }),
            Self::HiddenFirst => (!left.fields.visible())
                .cmp(&(!right.fields.visible()))
                .then_with(|| {
                    desktop::cmp_lower(left.display_name(), right.display_name())
                }),
        }
    }
}

#[derive(Clone, Debug)]
pub enum Message {
    Search(String),
    ClearSearch,
    SortBy(usize),
    ViewModeSelected(usize),
    GroupHiddenApps(bool),
    HideHiddenApps(bool),
    ShowAbout,
    CloseAbout,
    CopyPath,
    WindowResized(Size),
    WindowSizeSettled(Size),
    TextFieldFocused,
    TextFieldBlurred,
    Refresh,
    EntriesLoaded(desktop::ScanResult),
    /// The sidebar list scrolled: top offset and visible height in pixels.
    SidebarScrolled(f32, f32),
    FocusSearch,
    Select(EntryKey),
    Field(Field, String),
    LocalizedField(usize, String),
    LanguageInput(String),
    AddLocalized,
    RemoveLocalized(usize),
    ActionField(usize, ActionField, String),
    BrowseIcons(IconTarget),
    IconThemesLoaded(Vec<ThemeIcons>),
    ShowMoreIcons,
    IconSearchChanged(String),
    IconThemeSelected(usize),
    PickIcon(PickedIconName),
    PreviewIcon(String),
    PreviewIconFile(PathBuf),
    CloseIconBrowser,
    ChooseIconFile(IconTarget),
    IconFileDirChanged(String),
    OpenIconFolder(PathBuf),
    PickIconFile(PathBuf),
    CloseIconFiles,
    SetVisible(bool),
    SetTerminal(bool),
    SetDBusActivatable(bool),
    SetStartupNotify(bool),
    AddAction,
    RemoveAction(usize),
    UndoLastSave,
    RedoLastSave,
    DuplicateApp,
    Save,
    SaveLocal,
    NewApp,
    SaveAll,
    SaveAndClose,
    CloseRequested,
    /// The OS or taskbar closed the window. Fires after the window is gone.
    WindowDestroyed(window::Id),
    /// A new main window was opened after an OS close.
    ReopenedWindow(window::Id),
    CloseWithoutSaving,
    CancelClose,
    /// Escape key: close a picker or cancel a prompt.
    Escape,
    /// A key from the shortcut table was pressed.
    Shortcut(ShortcutAction),
    DiscardAll,
    Revert,
    Delete,
    ConfirmDelete,
    CancelDelete,
    MoveSelection(MoveDir),
    ActivateSelected,
    ToggleSelecting,
    ToggleChecked(EntryKey),
    BulkClear,
    BulkHide,
    BulkShow,
    BulkDelete,
    ConfirmBulkDelete,
    CancelBulkDelete,
    GoTo(Page),
    LaunchUrl(String),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MenuAction {
    Refresh,
    NewApp,
    Save,
    SaveAll,
    Revert,
    ShowAll,
    ShowSystem,
    ShowLocal,
    Settings,
}

impl menu::action::MenuAction for MenuAction {
    type Message = Message;

    fn message(&self) -> Self::Message {
        match self {
            Self::Refresh => Message::Refresh,
            Self::NewApp => Message::NewApp,
            Self::Save => Message::Save,
            Self::SaveAll => Message::SaveAll,
            Self::Revert => Message::Revert,
            Self::ShowAll => Message::GoTo(Page::All),
            Self::ShowSystem => Message::GoTo(Page::System),
            Self::ShowLocal => Message::GoTo(Page::Local),
            Self::Settings => Message::GoTo(Page::Settings),
        }
    }
}

/// What one keyboard shortcut does. Menu actions send their menu message,
/// so a menu item and its shortcut share one action.
/// A move in the app list with the arrow keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoveDir {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShortcutAction {
    Menu(MenuAction),
    UndoLastSave,
    RedoLastSave,
    DuplicateApp,
    FocusSearch,
    Escape,
    Move(MoveDir),
    Activate,
}

impl ShortcutAction {
    fn message(self) -> Message {
        use menu::action::MenuAction as _;
        match self {
            Self::Menu(action) => action.message(),
            Self::UndoLastSave => Message::UndoLastSave,
            Self::RedoLastSave => Message::RedoLastSave,
            Self::DuplicateApp => Message::DuplicateApp,
            Self::FocusSearch => Message::FocusSearch,
            Self::Escape => Message::Escape,
            Self::Move(dir) => Message::MoveSelection(dir),
            Self::Activate => Message::ActivateSelected,
        }
    }

    /// Escape still works while typing or while a picker is open.
    fn always_on(self) -> bool {
        matches!(self, Self::Escape)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StatusKind {
    Info,
    Success,
    Error,
}

#[derive(Clone, Debug)]
struct Status {
    kind: StatusKind,
    text: String,
}

impl Status {
    fn info(text: impl Into<String>) -> Self {
        Self {
            kind: StatusKind::Info,
            text: text.into(),
        }
    }

    fn success(text: impl Into<String>) -> Self {
        Self {
            kind: StatusKind::Success,
            text: text.into(),
        }
    }

    fn error(text: impl Into<String>) -> Self {
        Self {
            kind: StatusKind::Error,
            text: text.into(),
        }
    }

    fn icon_name(&self) -> &'static str {
        match self.kind {
            StatusKind::Info => "dialog-information-symbolic",
            StatusKind::Success => "emblem-ok-symbolic",
            StatusKind::Error => "dialog-error-symbolic",
        }
    }
}

#[derive(Clone, Debug)]
struct Form {
    key: EntryKey,
    path: std::path::PathBuf,
    fields: EntryFields,
    original: EntryFields,
    raw: String,
    /// True for a new local entry that has no file on disk yet.
    is_new: bool,
    /// Language code typed in the "Add language" field. Not saved.
    new_language: String,
}

impl Form {
    fn from_entry(entry: &DesktopEntry) -> Self {
        // Read the file text only for the open entry. Keeping every file
        // text in memory at startup is not needed.
        let raw = fs::read_to_string(&entry.path).unwrap_or_default();
        Self {
            key: entry.key(),
            path: entry.path.clone(),
            fields: entry.fields.clone(),
            original: entry.fields.clone(),
            raw,
            is_new: false,
            new_language: String::new(),
        }
    }

    /// Start a blank local entry. The file is not on disk yet.
    fn new_local(key: EntryKey, path: std::path::PathBuf) -> Self {
        let mut fields = EntryFields::default();
        fields.entry_type = "Application".to_owned();
        Self {
            key,
            path,
            fields: fields.clone(),
            original: fields,
            raw: "[Desktop Entry]\nType=Application\n".to_owned(),
            is_new: true,
            new_language: String::new(),
        }
    }

    /// A blank new entry is not dirty. It becomes dirty only after the
    /// user types or toggles something, so a never-edited new entry does
    /// not block closing and is not saveable content. The Save button
    /// stays disabled for it because dirty() is false, until an edit
    /// makes it dirty.
    fn dirty(&self) -> bool {
        self.fields != self.original
    }

    fn set_field(&mut self, field: Field, value: String) {
        match field {
            Field::Name => self.fields.name = value,
            Field::GenericName => self.fields.generic_name = value,
            Field::Comment => self.fields.comment = value,
            Field::Version => self.fields.version = value,
            Field::Exec => self.fields.exec = value,
            Field::TryExec => self.fields.try_exec = value,
            Field::Icon => self.fields.icon = value,
            Field::Categories => self.fields.categories = value,
            Field::Keywords => self.fields.keywords = value,
            Field::MimeType => self.fields.mime_type = value,
            Field::Actions => self.fields.actions = value,
            Field::OnlyShowIn => self.fields.only_show_in = value,
            Field::NotShowIn => self.fields.not_show_in = value,
            Field::StartupWMClass => self.fields.startup_wm_class = value,
            Field::WorkingDir => self.fields.working_dir = value,
        }
    }
}

pub struct AppModel {
    core: Core,
    nav: nav_bar::Model,
    key_binds: HashMap<menu::KeyBind, MenuAction>,
    about: About,
    entries: Vec<DesktopEntry>,
    system_dir: std::path::PathBuf,
    user_dir: std::path::PathBuf,
    selected: Option<EntryKey>,
    form: Option<Form>,
    query: String,
    /// Move hidden entries after visible entries.
    /// Saved between launches. On by default the first time.
    group_hidden_apps: bool,
    /// Remove hidden entries from the sidebar list.
    /// Saved between launches. Off by default.
    hide_hidden_apps: bool,
    /// True while the About screen is shown from the top bar.
    show_about: bool,
    /// Number of focused text fields. Global shortcuts are off while > 0.
    text_fields_focused: usize,
    /// The list page the user came from before opening Settings.
    settings_from: Option<Page>,
    /// Settings store for the saved choices. None if it cannot be opened.
    config: Option<cosmic::cosmic_config::Config>,
    sort_mode: SortMode,
    view_mode: ViewMode,
    /// Edit drafts kept when the user switches away. Empty after a save.
    drafts: HashMap<EntryKey, Form>,
    confirm_close: bool,
    close_after_save: bool,
    /// True after we choose to close for real. The next window close exits.
    allow_exit: bool,
    status: Option<Status>,
    confirm_delete: bool,
    /// True while clicking a tile checks it instead of opening it.
    selecting: bool,
    /// Entries checked for a bulk action.
    checked: HashSet<EntryKey>,
    confirm_bulk_delete: bool,
    icon_browser: Option<IconBrowser>,
    icon_files: Option<IconFiles>,
    /// Icon themes read once, so later opens of the browser are quick.
    /// Shared with the open browser without cloning the icon lists.
    icon_themes: Option<Rc<Vec<ThemeIcons>>>,
    /// True while the application files are read on a worker thread.
    loading_entries: bool,
    /// Sidebar scroll offset and visible height, for the visible tile rows.
    sidebar_offset: f32,
    sidebar_height: f32,
    /// Current window size, and the size last written to settings.
    window_size: Size,
    saved_window_size: Size,
    /// Saved files that Undo can restore, newest last.
    undo_history: Vec<SaveHistory>,
    /// Saves that Undo moved here. Redo writes them back.
    redo_history: Vec<SaveHistory>,
}

impl cosmic::Application for AppModel {
    type Executor = cosmic::executor::Default;
    type Flags = ();
    type Message = Message;

    const APP_ID: &'static str = APP_ID;

    fn core(&self) -> &Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    fn init(core: Core, _flags: Self::Flags) -> (Self, Task<cosmic::Action<Self::Message>>) {
        let mut nav = nav_bar::Model::builder().text_ellipsize_end().build();
        nav.insert()
            .text(Page::All.title())
            .data::<Page>(Page::All)
            .icon(icon::from_name("view-app-grid-symbolic"))
            .activate();
        nav.insert()
            .text(Page::System.title())
            .data::<Page>(Page::System)
            .icon(icon::from_name("computer-symbolic"));
        nav.insert()
            .text(Page::Local.title())
            .data::<Page>(Page::Local)
            .icon(icon::from_name("user-home-symbolic"));
        nav.insert()
            .text(Page::Settings.title())
            .data::<Page>(Page::Settings)
            .icon(icon::from_name("emblem-system-symbolic"));
        nav.activate_position(0);

        let about = About::default()
            .name(WINDOW_TITLE)
            .comments("Edit application menu entries.")
            .icon(widget::icon::from_svg_bytes(APP_ICON))
            .version(env!("CARGO_PKG_VERSION"))
            .license("MIT")
            .links([
                ("libcosmic", "https://github.com/pop-os/libcosmic"),
                (
                    "Desktop Entry Specification",
                    "https://specifications.freedesktop.org/desktop-entry-spec/latest/",
                ),
            ]);

        let system_dir = desktop::system_dir();
        let user_dir = desktop::user_dir();

        let config = load_config();
        let group_hidden_apps = config
            .as_ref()
            .and_then(|config| {
                use cosmic::cosmic_config::ConfigGet;
                config.get::<bool>(GROUP_HIDDEN_KEY).ok()
            })
            .unwrap_or(true);

        let hide_hidden_apps = config
            .as_ref()
            .and_then(|config| {
                use cosmic::cosmic_config::ConfigGet;
                config.get::<bool>(HIDE_HIDDEN_KEY).ok()
            })
            .unwrap_or(false);

        let sort_mode = config
            .as_ref()
            .and_then(|config| {
                use cosmic::cosmic_config::ConfigGet;
                config.get::<usize>(SORT_MODE_KEY).ok()
            })
            .map(SortMode::from_index)
            .unwrap_or(SortMode::NameAsc);

        let view_mode = config
            .as_ref()
            .and_then(|config| {
                use cosmic::cosmic_config::ConfigGet;
                config.get::<usize>(VIEW_MODE_KEY).ok()
            })
            .map(ViewMode::from_index)
            .unwrap_or(ViewMode::Grid);

        let saved_size = saved_window_size();
        let mut app = AppModel {
            core,
            nav,
            key_binds: build_key_binds(),
            about,
            entries: Vec::new(),
            system_dir,
            user_dir,
            selected: None,
            form: None,
            query: String::new(),
            group_hidden_apps,
            hide_hidden_apps,
            show_about: false,
            text_fields_focused: 0,
            settings_from: None,
            config,
            sort_mode,
            view_mode,
            drafts: HashMap::new(),
            confirm_close: false,
            close_after_save: false,
            allow_exit: false,
            status: None,
            confirm_delete: false,
            selecting: false,
            checked: HashSet::new(),
            confirm_bulk_delete: false,
            icon_browser: None,
            icon_files: None,
            icon_themes: None,
            loading_entries: true,
            sidebar_offset: 0.0,
            sidebar_height: 0.0,
            window_size: saved_size,
            saved_window_size: saved_size,
            undo_history: Vec::new(),
            redo_history: Vec::new(),
        };
        app.set_header_title(WINDOW_TITLE.to_owned());
        let scan_system = app.system_dir.clone();
        let scan_user = app.user_dir.clone();
        let command = app.update_title();
        // Read the application files on a worker thread, so the window
        // shows at once and the first frame draws without waiting.
        let load = cosmic::Task::perform(
            run_blocking(move || desktop::scan(&scan_system, &scan_user)),
            |scan| cosmic::Action::App(Message::EntriesLoaded(scan)),
        );
        (app, cosmic::Task::batch(vec![command, load]))
    }

    fn header_start(&self) -> Vec<Element<'_, Self::Message>> {
        let menu_bar = menu::bar(vec![
            menu::Tree::with_children(
                menu::root("File").apply(Element::from),
                menu::items(
                    &self.key_binds,
                    vec![
                        menu::Item::Button("New application", None, MenuAction::NewApp),
                        menu::Item::Button("Refresh", None, MenuAction::Refresh),
                        menu::Item::Button("Save changes", None, MenuAction::Save),
                        menu::Item::Button("Save all changes", None, MenuAction::SaveAll),
                        menu::Item::Button("Revert changes", None, MenuAction::Revert),
                    ],
                ),
            ),
            menu::Tree::with_children(
                menu::root("View").apply(Element::from),
                menu::items(
                    &self.key_binds,
                    vec![
                        menu::Item::Button("All applications", None, MenuAction::ShowAll),
                        menu::Item::Button("System entries", None, MenuAction::ShowSystem),
                        menu::Item::Button("Local entries", None, MenuAction::ShowLocal),
                        menu::Item::Button("Settings", None, MenuAction::Settings),
                    ],
                ),
            ),
        ]);

        vec![menu_bar.into()]
    }

    fn header_end(&self) -> Vec<Element<'_, Self::Message>> {
        vec![
            widget::button::icon(icon::from_name("help-about-symbolic"))
                .tooltip("About Nebula")
                .on_press(Message::ShowAbout)
                .into(),
        ]
    }

    fn on_app_exit(&mut self) -> Option<Self::Message> {
        self.persist_window_size();
        if self.allow_exit {
            return None;
        }
        if self.has_unsaved() {
            self.confirm_close = true;
            Some(Message::CloseRequested)
        } else {
            None
        }
    }

    // The window close button in the app header goes through on_app_exit.
    // A close from the OS or taskbar does not. On COSMIC it destroys the
    // window first, then calls this hook. We reopen the window when there
    // are unsaved changes, so the prompt can still be shown. Main.rs sets
    // exit_on_close(false), so the app stays alive for the reopen.
    fn on_close_requested(&self, id: window::Id) -> Option<Self::Message> {
        if self.allow_exit {
            return None;
        }
        if self.core.main_window_id() == Some(id) && self.has_unsaved() {
            return Some(Message::WindowDestroyed(id));
        }
        None
    }

    fn subscription(&self) -> Subscription<Self::Message> {
        // On systems where CloseRequested reaches subscriptions (X11 and
        // non-COSMIC Wayland), exit_on_close(false) stops the window from
        // closing and this shows the prompt in the same window. On COSMIC
        // this event does not fire; on_close_requested above handles it.
        // Keyboard events drive the shortcuts.
        cosmic::iced::event::listen_with(|event, _status, _id| match event {
            cosmic::iced::Event::Window(window::Event::CloseRequested) => {
                Some(Message::CloseRequested)
            }
            cosmic::iced::Event::Window(window::Event::Resized(size)) => {
                Some(Message::WindowResized(size))
            }
            cosmic::iced::Event::Keyboard(keyboard::Event::KeyPressed {
                key,
                modifiers,
                physical_key,
                ..
            }) => shortcut_action(&key, modifiers, Some(&physical_key))
                .map(Message::Shortcut),
            _ => None,
        })
    }

    fn nav_model(&self) -> Option<&nav_bar::Model> {
        Some(&self.nav)
    }

    fn on_nav_select(&mut self, id: nav_bar::Id) -> Task<cosmic::Action<Self::Message>> {
        let previous = self.active_page();
        self.nav.activate(id);
        let current = self.active_page();
        if current != previous {
            if current == Page::Settings {
                self.settings_from = Some(previous);
            }
            // Keep the open entry when you visit Settings and come back.
            let keep = current == Page::Settings
                || (previous == Page::Settings && self.settings_from == Some(current));
            if previous == Page::Settings {
                self.settings_from = None;
            }
            if !keep {
                self.on_page_changed();
            }
        }
        self.update_title()
    }

    fn view(&self) -> Element<'_, Self::Message> {
        if let Some(browser) = &self.icon_browser {
            return self.view_icon_browser(browser);
        }
        if let Some(files) = &self.icon_files {
            return self.view_icon_files(files);
        }
        if self.confirm_close {
            return self.view_close_prompt();
        }
        if self.show_about {
            return self.view_about();
        }

        let page = self.active_page();
        if page == Page::Settings {
            return self.view_settings();
        }

        let sidebar = self.view_sidebar(page);
        let editor = self.view_editor(page);
        let space_s = cosmic::theme::spacing().space_s;

        widget::row::with_capacity(2)
            .push(sidebar)
            .push(
                widget::container(editor)
                    .class(cosmic::theme::Container::Background)
                    .padding(space_s)
                    .width(Length::Fill)
                    .height(Length::Fill),
            )
            .spacing(cosmic::theme::spacing().space_xxs)
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    fn update(&mut self, message: Self::Message) -> Task<cosmic::Action<Self::Message>> {
        match message {
            Message::Shortcut(action) => {
                // Escape still works while typing or while a picker is open.
                if !action.always_on()
                    && (self.shortcut_blocked() || self.text_fields_focused > 0)
                {
                    return Task::none();
                }
                return self.update(action.message());
            }
            Message::TextFieldFocused => {
                self.text_fields_focused = self.text_fields_focused.saturating_add(1);
            }
            Message::TextFieldBlurred => {
                self.text_fields_focused = self.text_fields_focused.saturating_sub(1);
            }
            Message::Search(query) => {
                self.query = query;
            }
            Message::ClearSearch => {
                self.query.clear();
            }
            Message::SortBy(index) => {
                self.sort_mode = SortMode::from_index(index);
                if let Some(config) = &self.config {
                    use cosmic::cosmic_config::ConfigSet;
                    let _ = config.set(SORT_MODE_KEY, self.sort_mode.index());
                }
            }
            Message::ViewModeSelected(index) => {
                self.view_mode = ViewMode::from_index(index);
                if let Some(config) = &self.config {
                    use cosmic::cosmic_config::ConfigSet;
                    let _ = config.set(VIEW_MODE_KEY, self.view_mode.index());
                }
            }
            Message::GroupHiddenApps(group) => {
                self.group_hidden_apps = group;
                if let Some(config) = &self.config {
                    use cosmic::cosmic_config::ConfigSet;
                    let _ = config.set(GROUP_HIDDEN_KEY, group);
                }
            }
            Message::HideHiddenApps(hide) => {
                self.hide_hidden_apps = hide;
                if let Some(config) = &self.config {
                    use cosmic::cosmic_config::ConfigSet;
                    let _ = config.set(HIDE_HIDDEN_KEY, hide);
                }
            }
            Message::ShowAbout => {
                self.show_about = true;
                self.text_fields_focused = 0;
            }
            Message::CopyPath => {
                if let Some(form) = &self.form {
                    let path = form.path.display().to_string();
                    self.status = Some(Status::info(format!("Copied the path: {path}")));
                    return cosmic::iced::clipboard::write::<Message>(path)
                        .map(cosmic::Action::App);
                }
            }
            Message::WindowResized(size) => {
                if size.width > 0.0 && size.height > 0.0 && size != self.window_size {
                    self.window_size = size;
                    // Wait until the size stops changing for a moment,
                    // then write it to settings once.
                    return cosmic::Task::perform(
                        async move {
                            let (sender, receiver) = cosmic::iced::futures::channel::oneshot::channel();
                            std::thread::spawn(move || {
                                std::thread::sleep(std::time::Duration::from_millis(600));
                                let _ = sender.send(size);
                            });
                            receiver.await.unwrap_or(size)
                        },
                        |size| cosmic::Action::App(Message::WindowSizeSettled(size)),
                    );
                }
            }
            Message::WindowSizeSettled(size) => {
                if size == self.window_size {
                    self.persist_window_size();
                }
            }
            Message::CloseAbout => {
                self.show_about = false;
                self.text_fields_focused = 0;
            }
            Message::Refresh => self.refresh(true),
            Message::EntriesLoaded(scan) => {
                self.entries = scan.entries;
                self.loading_entries = false;
                if !scan.warnings.is_empty() {
                    self.status = Some(Status::error(scan.warnings.join(" ")));
                }
            }
            Message::SidebarScrolled(offset_y, height) => {
                self.sidebar_offset = offset_y;
                self.sidebar_height = height;
            }
            Message::FocusSearch => {
                if self.active_page() != Page::Settings && !self.show_about {
                    self.text_fields_focused = 1;
                }
                return widget::text_input::focus(widget::Id::new(SEARCH_INPUT_ID))
                    .map(cosmic::Action::App);
            }
            Message::Select(key) => self.select(key),
            Message::AddAction => {
                if let Some(form) = &mut self.form {
                    let id = form.fields.free_action_id("new-action");
                    form.fields.actions_groups.push(desktop::ActionGroup {
                        id: id.clone(),
                        name: String::new(),
                        exec: form.fields.exec.clone(),
                        icon: String::new(),
                    });
                    let mut ids = form.fields.action_list();
                    ids.push(id);
                    form.fields.set_action_list(&ids);
                    self.status = None;
                    self.confirm_delete = false;
                }
                self.sync_draft();
            }
            Message::RemoveAction(index) => {
                if let Some(form) = &mut self.form {
                    if let Some(action) = form.fields.actions_groups.get(index).cloned() {
                        let mut ids = form.fields.action_list();
                        ids.retain(|id| id != &action.id);
                        form.fields.set_action_list(&ids);
                    }
                    if form.fields.actions_groups.get(index).is_some() {
                        form.fields.actions_groups.remove(index);
                    }
                    self.status = None;
                    self.confirm_delete = false;
                }
                self.sync_draft();
            }
            Message::UndoLastSave => self.undo_last_save(),
            Message::RedoLastSave => self.redo_last_undo(),
            Message::DuplicateApp => self.duplicate_app(),
            Message::ActionField(index, field, value) => {
                if let Some(form) = &mut self.form
                    && let Some(action) = form.fields.actions_groups.get_mut(index)
                {
                    match field {
                        ActionField::Name => action.name = value,
                        ActionField::Exec => action.exec = value,
                        ActionField::Icon => action.icon = value,
                    }
                    self.status = None;
                    self.confirm_delete = false;
                }
                self.sync_draft();
            }
            Message::BrowseIcons(target) => {
                self.text_fields_focused = 0;
                let current = match target {
                    IconTarget::Main => self.form.as_ref().map(|form| form.fields.icon.clone()),
                    IconTarget::Action(index) => self
                        .form
                        .as_ref()
                        .and_then(|form| form.fields.actions_groups.get(index))
                        .map(|action| action.icon.clone()),
                }
                .unwrap_or_default();
                self.icon_files = None;
                let mut browser = IconBrowser {
                    target,
                    themes: Rc::new(Vec::new()),
                    theme_names: Vec::new(),
                    theme_index: 0,
                    query: String::new(),
                    current,
                    hovered: None,
                    loading: true,
                    limit: ICON_PAGE,
                };
                if let Some(themes) = self.icon_themes.clone() {
                    apply_browser_themes(&mut browser, themes);
                    self.icon_browser = Some(browser);
                } else {
                    // Scan the icon folders on a worker thread, so the
                    // window shows the picker at once and stays responsive.
                    self.icon_browser = Some(browser);
                    return cosmic::Task::perform(run_blocking(icons::scan_icon_themes), |themes| {
                        cosmic::Action::App(Message::IconThemesLoaded(themes))
                    });
                }
            }
            Message::IconThemesLoaded(themes) => {
                let themes = Rc::new(themes);
                self.icon_themes = Some(Rc::clone(&themes));
                if let Some(browser) = &mut self.icon_browser
                    && browser.loading
                {
                    apply_browser_themes(browser, themes);
                }
            }
            Message::ShowMoreIcons => {
                if let Some(browser) = &mut self.icon_browser {
                    browser.limit += ICON_PAGE;
                }
            }
            Message::IconSearchChanged(value) => {
                if let Some(browser) = &mut self.icon_browser {
                    browser.query = value;
                    browser.limit = ICON_PAGE;
                    browser.hovered = None;
                }
            }
            Message::PreviewIcon(name) => {
                if let Some(browser) = &mut self.icon_browser {
                    browser.hovered = Some(name);
                }
            }
            Message::PreviewIconFile(path) => {
                if let Some(files) = &mut self.icon_files {
                    files.hovered = Some(path);
                }
            }
            Message::IconThemeSelected(index) => {
                if let Some(browser) = &mut self.icon_browser
                    && browser.themes.get(index).is_some()
                {
                    browser.theme_index = index;
                    browser.limit = ICON_PAGE;
                    browser.hovered = None;
                }
            }
            Message::PickIcon(name) => {
                if let Some(browser) = self.icon_browser.take() {
                    self.apply_icon(browser.target, name.0);
                }
            }
            Message::CloseIconBrowser => {
                self.icon_browser = None;
                self.text_fields_focused = 0;
            }
            Message::ChooseIconFile(target) => {
                self.text_fields_focused = 0;
                let current = match target {
                    IconTarget::Main => self.form.as_ref().map(|form| form.fields.icon.clone()),
                    IconTarget::Action(index) => self
                        .form
                        .as_ref()
                        .and_then(|form| form.fields.actions_groups.get(index))
                        .map(|action| action.icon.clone()),
                }
                .unwrap_or_default();
                let dir = icon_path(&current)
                    .map(|path| icons::parent_or_home(&path))
                    .unwrap_or_else(icons::default_dir);
                self.icon_browser = None;
                self.icon_files = Some(IconFiles {
                    target,
                    dir,
                    current,
                    hovered: None,
                });
            }
            Message::IconFileDirChanged(value) => {
                if let Some(files) = &mut self.icon_files {
                    files.dir = PathBuf::from(value);
                }
            }
            Message::OpenIconFolder(dir) => {
                if let Some(files) = &mut self.icon_files {
                    files.dir = dir;
                }
            }
            Message::PickIconFile(path) => {
                if let Some(files) = self.icon_files.take() {
                    self.apply_icon(files.target, path.to_string_lossy().into_owned());
                }
            }
            Message::CloseIconFiles => {
                self.icon_files = None;
                self.text_fields_focused = 0;
            }
            Message::Field(field, value) => {
                if let Some(form) = &mut self.form {
                    form.set_field(field, value);
                    self.status = None;
                    self.confirm_delete = false;
                }
                self.sync_draft();
            }
            Message::LanguageInput(value) => {
                if let Some(form) = &mut self.form {
                    form.new_language = value;
                }
            }
            Message::AddLocalized => {
                if let Some(form) = &mut self.form
                    && let Some(code) = normalize_language_code(&form.new_language)
                {
                    for base in ["Name", "GenericName", "Comment"] {
                        let key = format!("{base}[{code}]");
                        if !form.fields.localized.iter().any(|text| text.key == key) {
                            form.fields.localized.push(desktop::LocalizedText {
                                key,
                                value: String::new(),
                            });
                        }
                    }
                    form.new_language.clear();
                    self.status = None;
                    self.confirm_delete = false;
                }
                self.sync_draft();
            }
            Message::LocalizedField(index, value) => {
                if let Some(form) = &mut self.form
                    && let Some(text) = form.fields.localized.get_mut(index)
                {
                    text.value = value;
                    self.status = None;
                    self.confirm_delete = false;
                }
                self.sync_draft();
            }
            Message::RemoveLocalized(index) => {
                if let Some(form) = &mut self.form
                    && index < form.fields.localized.len()
                {
                    form.fields.localized.remove(index);
                    self.status = None;
                    self.confirm_delete = false;
                }
                self.sync_draft();
            }
            Message::SetVisible(visible) => {
                if let Some(form) = &mut self.form {
                    form.fields.set_visible(visible);
                    self.status = None;
                    self.confirm_delete = false;
                }
                self.sync_draft();
            }
            Message::SetDBusActivatable(value) => {
                if let Some(form) = &mut self.form {
                    form.fields.dbus_activatable = value;
                    self.status = None;
                    self.confirm_delete = false;
                }
                self.sync_draft();
            }
            Message::SetStartupNotify(value) => {
                if let Some(form) = &mut self.form {
                    form.fields.startup_notify = value;
                    self.status = None;
                    self.confirm_delete = false;
                }
                self.sync_draft();
            }
            Message::SetTerminal(terminal) => {
                if let Some(form) = &mut self.form {
                    form.fields.terminal = terminal;
                    self.status = None;
                    self.confirm_delete = false;
                }
                self.sync_draft();
            }
            Message::Save => {
                self.save(false);
                return self.update_title();
            }
            Message::SaveLocal => {
                self.save(true);
                return self.update_title();
            }
            Message::NewApp => {
                self.new_app();
                return self.update_title();
            }
            Message::SaveAll => {
                self.save_all(false);
                return self.update_title();
            }
            Message::SaveAndClose => {
                self.close_after_save = true;
                self.save_all(true);
                if !self.has_unsaved() {
                    self.confirm_close = false;
                    self.allow_exit = true;
                    return cosmic::iced::exit();
                }
                self.close_after_save = false;
                return self.update_title();
            }
            Message::CloseRequested => {
                self.confirm_close = self.has_unsaved();
            }
            Message::WindowDestroyed(_id) => {
                if !self.has_unsaved() {
                    return Task::none();
                }
                self.confirm_close = true;
                return self.reopen_window();
            }
            Message::ReopenedWindow(id) => {
                self.core.set_main_window_id(Some(id));
                return self.update_title();
            }
            Message::CloseWithoutSaving => {
                self.drafts.clear();
                self.confirm_close = false;
                self.close_after_save = false;
                self.allow_exit = true;
                return cosmic::iced::exit();
            }
            Message::CancelClose => {
                self.confirm_close = false;
                self.close_after_save = false;
            }
            Message::Escape => {
                self.text_fields_focused = 0;
                if self.icon_browser.take().is_some() || self.icon_files.take().is_some() {
                    // A picker was open and is now closed.
                } else if self.confirm_bulk_delete {
                    self.confirm_bulk_delete = false;
                } else if self.confirm_delete {
                    self.confirm_delete = false;
                } else if self.selecting {
                    self.selecting = false;
                    self.checked.clear();
                } else if self.confirm_close {
                    self.confirm_close = false;
                    self.close_after_save = false;
                } else if self.show_about {
                    self.show_about = false;
                }
            }
            Message::DiscardAll => {
                self.drafts.clear();
                self.confirm_close = false;
                self.close_after_save = false;
                if let Some(key) = self.selected.clone()
                    && !self.load_entry_fresh(key)
                {
                    self.selected = None;
                    self.form = None;
                }
                self.status = Some(Status::info("All unsaved changes were discarded."));
            }
            Message::Revert => self.revert(),
            Message::Delete => {
                if self
                    .form
                    .as_ref()
                    .is_some_and(|form| form.key.source == Source::Local)
                {
                    self.confirm_delete = true;
                    self.status = None;
                }
            }
            Message::ConfirmDelete => self.delete_local(),
            Message::CancelDelete => {
                self.confirm_delete = false;
            }
            Message::MoveSelection(dir) => self.move_selection(dir),
            Message::ActivateSelected => {
                if self.selecting
                    && let Some(key) = self.selected.clone()
                {
                    return self.update(Message::ToggleChecked(key));
                }
            }
            Message::ToggleSelecting => {
                self.selecting = !self.selecting;
                if !self.selecting {
                    self.checked.clear();
                    self.confirm_bulk_delete = false;
                }
            }
            Message::ToggleChecked(key) => {
                if !self.checked.remove(&key) {
                    self.checked.insert(key);
                }
                self.confirm_bulk_delete = false;
            }
            Message::BulkClear => {
                self.checked.clear();
                self.confirm_bulk_delete = false;
            }
            Message::BulkHide => self.set_checked_visible(false),
            Message::BulkShow => self.set_checked_visible(true),
            Message::BulkDelete => {
                let has_local = self.checked.iter().any(|key| {
                    key.source == Source::Local
                        && self.entries.iter().any(|entry| entry.key() == *key)
                });
                if has_local {
                    self.confirm_bulk_delete = true;
                    self.status = None;
                }
            }
            Message::ConfirmBulkDelete => self.delete_checked_local(),
            Message::CancelBulkDelete => {
                self.confirm_bulk_delete = false;
            }
            Message::GoTo(page) => return self.switch_page(page),
            Message::LaunchUrl(url) => {
                if let Err(error) = open::that_detached(&url) {
                    self.status = Some(Status::error(format!("Could not open link: {error}")));
                }
            }
        }
        Task::none()
    }
}

impl AppModel {
    fn active_page(&self) -> Page {
        self.nav.active_data::<Page>().copied().unwrap_or(Page::All)
    }

    /// Write the current window size to the settings store when it changed.
    fn persist_window_size(&mut self) {
        if self.window_size == self.saved_window_size {
            return;
        }
        let size = clamp_window_size(self.window_size.width, self.window_size.height);
        let width = size.width.round() as usize;
        let height = size.height.round() as usize;
        if let Some(config) = &self.config {
            use cosmic::cosmic_config::ConfigSet;
            let _ = config.set(WINDOW_WIDTH_KEY, width);
            let _ = config.set(WINDOW_HEIGHT_KEY, height);
            self.saved_window_size = Size::new(width as f32, height as f32);
        }
    }

    /// Problems in the open entry: empty fields, a missing program,
    /// or an icon that cannot be found. Icon names use the icon cache.
    fn entry_problems(&self, fields: &EntryFields) -> Vec<String> {
        fields.problems(&mut |icon| cached_icon_handle(icon).is_some())
    }

    fn update_title(&mut self) -> Task<cosmic::Action<Message>> {
        let page = self.active_page();
        self.set_header_title(WINDOW_TITLE.to_owned());
        let window_title = format!("{WINDOW_TITLE} — {}", page.title());
        if let Some(id) = self.core.main_window_id() {
            self.set_window_title(window_title, id)
        } else {
            Task::none()
        }
    }

    fn nav_id_for(&self, page: Page) -> Option<nav_bar::Id> {
        self.nav
            .iter()
            .find(|id| self.nav.data::<Page>(*id) == Some(&page))
    }

    fn switch_page(&mut self, page: Page) -> Task<cosmic::Action<Message>> {
        if self.active_page() == page {
            return Task::none();
        }
        match self.nav_id_for(page) {
            Some(id) => self.on_nav_select(id),
            None => Task::none(),
        }
    }

    fn on_page_changed(&mut self) {
        self.text_fields_focused = 0;
        self.stash_form();
        self.selected = None;
        self.form = None;
        self.status = None;
        self.confirm_delete = false;
        self.selecting = false;
        self.checked.clear();
        self.confirm_bulk_delete = false;
    }

        /// The entries the sidebar shows now, in list order.
    fn entries_for_page(&self, page: Page) -> Vec<&DesktopEntry> {
        let query_lower = self.query.trim().to_lowercase();
        let mut entries = desktop::entries_for_source(&self.entries, page.source())
            .into_iter()
            .filter(|entry| !(self.hide_hidden_apps && !entry.fields.visible()))
            .filter(|entry| desktop::matches_query_lower(entry, &query_lower))
            .collect::<Vec<_>>();
        self.order_entries(&mut entries);
        entries
    }

    /// Move the open entry through the sidebar with the arrow keys.
    /// In a grid, left and right move one tile and up and down move a row.
    fn move_selection(&mut self, dir: MoveDir) {
        if self.active_page() == Page::Settings
            || self.show_about
            || self.confirm_close
            || self.icon_browser.is_some()
            || self.icon_files.is_some()
        {
            return;
        }
        let keys: Vec<EntryKey> = self
            .entries_for_page(self.active_page())
            .into_iter()
            .map(DesktopEntry::key)
            .collect();
        let current = self
            .selected
            .as_ref()
            .and_then(|selected| keys.iter().position(|key| key == selected));
        let columns = self.view_mode.columns();
        let list_mode = self.view_mode == ViewMode::List;
        if let Some(target) = move_index(current, keys.len(), columns, list_mode, dir)
            && current != Some(target)
        {
            self.select(keys[target].clone());
        }
    }

    /// Hide or show every checked entry. Each file is saved on its own.
    /// One failed file does not stop the others.
    fn set_checked_visible(&mut self, visible: bool) {
        let keys: Vec<EntryKey> = self.checked.iter().cloned().collect();
        let mut changed = 0usize;
        let mut errors: Vec<String> = Vec::new();
        let mut saved_paths: Vec<PathBuf> = Vec::new();
        for key in &keys {
            let Some(entry) = self
                .entries
                .iter()
                .find(|entry| entry.key() == *key)
                .cloned()
            else {
                continue;
            };
            if entry.fields.visible() == visible {
                continue;
            }
            let mut form = Form::from_entry(&entry);
            form.fields.set_visible(visible);
            match self.save_form_quiet(&form, false) {
                Ok(path) => {
                    saved_paths.push(path);
                    self.drafts.remove(key);
                    changed += 1;
                }
                Err(error) => errors.push(error),
            }
        }
        self.reload_entries();
        if let Some(selected) = self.selected.clone() {
            self.load_entry(selected);
        }
        self.checked.clear();
        self.confirm_bulk_delete = false;
        let verb = if visible { "Showed" } else { "Hid" };
        let noun = if changed == 1 { "app" } else { "apps" };
        if errors.is_empty() {
            self.status = Some(Status::success(format!("{verb} {changed} {noun}.")));
        } else {
            self.status = Some(Status::error(format!(
                "{verb} {changed} {noun}. Some were not saved: {}",
                errors.join(" ")
            )));
        }
        self.refresh_menu_cache(&saved_paths);
    }

    /// Delete every checked local file. System files are not touched.
    fn delete_checked_local(&mut self) {
        let keys: Vec<EntryKey> = self.checked.iter().cloned().collect();
        let mut deleted = 0usize;
        let mut errors: Vec<String> = Vec::new();
        let mut deleted_paths: Vec<PathBuf> = Vec::new();
        for key in &keys {
            if key.source != Source::Local {
                continue;
            }
            let Some(entry) = self.entries.iter().find(|entry| entry.key() == *key) else {
                continue;
            };
            match fs::remove_file(&entry.path) {
                Ok(()) => {
                    deleted_paths.push(entry.path.clone());
                    self.drafts.remove(key);
                    if self.selected.as_ref() == Some(key) {
                        self.selected = None;
                        self.form = None;
                    }
                    deleted += 1;
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    self.drafts.remove(key);
                }
                Err(error) => errors.push(format!("{}: {error}", entry.path.display())),
            }
        }
        self.reload_entries();
        if let Some(selected) = self.selected.clone() {
            self.load_entry(selected);
        }
        self.checked.clear();
        self.confirm_bulk_delete = false;
        let noun = if deleted == 1 { "file" } else { "files" };
        if errors.is_empty() {
            self.status = Some(Status::success(format!(
                "Deleted {deleted} local {noun}."
            )));
        } else {
            self.status = Some(Status::error(format!(
                "Deleted {deleted} local {noun}. Some were not deleted: {}",
                errors.join(" ")
            )));
        }
        self.refresh_menu_cache(&deleted_paths);
    }

    fn has_unsaved(&self) -> bool {
        self.drafts.values().any(|form| form.dirty())
    }

    fn unsaved_count(&self) -> usize {
        self.drafts.values().filter(|form| form.dirty()).count()
    }

    /// Check the draft state of an entry without building a key.
    fn draft_dirty_entry(&self, entry: &DesktopEntry) -> bool {
        let matches = |key: &EntryKey| {
            key.source == entry.source && key.file_name == entry.file_name
        };
        let open = self
            .form
            .as_ref()
            .is_some_and(|form| matches(&form.key) && form.dirty());
        open || self
            .drafts
            .iter()
            .any(|(key, draft)| matches(key) && draft.dirty())
    }

    /// Store the now-open form in the drafts when it changed.
    /// Call this before you load a different app.
    fn stash_form(&mut self) {
        if let Some(form) = &self.form
            && form.dirty()
        {
            self.drafts.insert(form.key.clone(), form.clone());
        }
    }

    /// Keep only dirty drafts in the map. Clear a draft that is clean.
    fn sync_draft(&mut self) {
        let dirty = self.form.as_ref().is_some_and(|form| form.dirty());
        match (&self.form, dirty) {
            (Some(form), true) => {
                self.drafts.insert(form.key.clone(), form.clone());
            }
            (Some(form), false) => {
                self.drafts.remove(&form.key);
            }
            (None, _) => {}
        }
    }

    /// Open a new main window after the OS destroyed the old one.
    /// The prompt is shown in this window. Cancel keeps the app open.
    fn reopen_window(&mut self) -> Task<cosmic::Action<Message>> {
        let (id, task) = window::open(window::Settings {
            size: self.window_size,
            min_size: Some(Size::new(MIN_WINDOW_WIDTH, MIN_WINDOW_HEIGHT)),
            exit_on_close_request: false,
            ..window::Settings::default()
        });
        self.core.set_main_window_id(Some(id));
        task.map(|id| cosmic::Action::App(Message::ReopenedWindow(id)))
            .chain(self.update_title())
    }

    /// Put hidden entries after visible entries when the option is on.
    /// The sort is stable, so the name order inside each group stays the same.
    fn order_entries(&self, entries: &mut [&DesktopEntry]) {
        order_entries(entries, self.sort_mode, self.group_hidden_apps);
    }

    fn reload_entries(&mut self) {
        let scan = desktop::scan(&self.system_dir, &self.user_dir);
        self.entries = scan.entries;
        self.loading_entries = false;
        if !scan.warnings.is_empty() {
            self.status = Some(Status::error(scan.warnings.join(" ")));
        }
    }

    fn load_entry(&mut self, key: EntryKey) -> bool {
        self.text_fields_focused = 0;
        if let Some(draft) = self.drafts.get(&key).cloned() {
            if draft.is_new || self.entries.iter().any(|entry| entry.key() == key) {
                self.form = Some(draft);
                self.selected = Some(key);
                return true;
            }
            self.drafts.remove(&key);
        }
        let Some(entry) = self
            .entries
            .iter()
            .find(|entry| entry.key() == key)
            .cloned()
        else {
            return false;
        };
        self.form = Some(Form::from_entry(&entry));
        self.selected = Some(key);
        true
    }

    fn load_entry_fresh(&mut self, key: EntryKey) -> bool {
        self.text_fields_focused = 0;
        let Some(entry) = self
            .entries
            .iter()
            .find(|entry| entry.key() == key)
            .cloned()
        else {
            return false;
        };
        self.form = Some(Form::from_entry(&entry));
        self.selected = Some(key);
        true
    }

    fn select(&mut self, key: EntryKey) {
        self.stash_form();
        if self.load_entry(key) {
            self.status = None;
            self.confirm_delete = false;
        }
    }

    fn refresh(&mut self, announce: bool) {
        self.stash_form();
        let selected = self.selected.clone();
        let had_warning = !self.system_dir.exists() && !self.user_dir.exists();
        self.reload_entries();
        self.confirm_delete = false;

        if let Some(key) = selected
            && !self.load_entry(key)
        {
            self.selected = None;
            self.form = None;
            if announce {
                self.status = Some(Status::info("The selected file no longer exists."));
            }
            return;
        }

        if announce
            && self
                .status
                .as_ref()
                .is_none_or(|s| s.kind != StatusKind::Error)
        {
            let warning = if had_warning {
                " No application directories were found."
            } else {
                ""
            };
            self.status = Some(Status::info(format!(
                "Application list refreshed.{warning}"
            )));
        }
    }

    fn revert(&mut self) {
        let Some(key) = self.selected.clone() else {
            return;
        };
        if self.form.as_ref().is_some_and(|form| form.is_new) {
            self.drafts.remove(&key);
            self.selected = None;
            self.form = None;
            self.confirm_delete = false;
            self.status = Some(Status::info("New app discarded."));
            return;
        }
        self.drafts.remove(&key);
        self.confirm_delete = false;
        if self.load_entry_fresh(key) {
            self.status = Some(Status::info("Changes reverted."));
        }
    }

    fn save(&mut self, force_local: bool) {
        let Some(form) = self.form.clone() else {
            return;
        };
        self.drafts.remove(&form.key);
        self.save_form(form, force_local);
        self.sync_draft();
    }

    fn save_all(&mut self, for_close: bool) {
        self.stash_form();
        let keys: Vec<EntryKey> = self.drafts.keys().cloned().collect();
        if keys.is_empty() {
            if for_close {
                self.confirm_close = false;
            }
            self.status = Some(Status::info("No unsaved changes."));
            return;
        }
        let mut errors: Vec<String> = Vec::new();
        let mut saved_files = 0usize;
        let mut saved_paths: Vec<PathBuf> = Vec::new();
        for key in &keys {
            let Some(form) = self.drafts.remove(key) else {
                continue;
            };
            match self.save_form_quiet(&form, false) {
                Ok(path) => {
                    saved_paths.push(path);
                    saved_files += 1;
                }
                Err(error) => {
                    self.drafts.insert(key.clone(), form);
                    errors.push(error);
                }
            }
        }
        self.reload_entries();
        if let Some(selected) = self.selected.clone() {
            self.load_entry(selected);
        }
        self.confirm_delete = false;
        if errors.is_empty() {
            self.status = Some(Status::success(format!(
                "Saved {saved_files} {}. ",
                if saved_files == 1 { "app" } else { "apps" }
            )));
            if for_close {
                self.confirm_close = false;
            }
        } else {
            self.status = Some(Status::error(format!(
                "Saved {saved_files} of {}. Not saved: {}",
                keys.len(),
                errors.join(" ")
            )));
            if for_close {
                self.confirm_close = false;
                self.close_after_save = false;
            }
        }
        self.refresh_menu_cache(&saved_paths);
    }

    /// Start a new local entry. The file is not on disk yet.
    /// Stash the open edit first, so it is not lost.
    fn new_app(&mut self) {
        self.text_fields_focused = 0;
        self.stash_form();
        if self.active_page() == Page::System {
            if let Some(id) = self.nav_id_for(Page::Local) {
                self.nav.activate(id);
            }
        }
        let file_name = self.free_local_file_name();
        let key = EntryKey {
            source: Source::Local,
            file_name: file_name.clone(),
        };
        let form = Form::new_local(key.clone(), self.user_dir.join(&file_name));
        self.form = Some(form);
        self.selected = Some(key);
        self.status = Some(Status::info(
            "New local app. Fill in Name and Command, then click Save.",
        ));
        self.confirm_delete = false;
    }

    fn duplicate_app(&mut self) {
        self.text_fields_focused = 0;
        let Some(source_form) = self.form.clone() else {
            return;
        };
        self.stash_form();
        if self.active_page() == Page::System {
            if let Some(id) = self.nav_id_for(Page::Local) {
                self.nav.activate(id);
            }
        }
        let file_name = self.free_local_file_name();
        let key = EntryKey {
            source: Source::Local,
            file_name: file_name.clone(),
        };
        let mut form = source_form;
        form.key = key.clone();
        form.path = self.user_dir.join(&file_name);
        form.is_new = true;
        form.new_language.clear();
        // The copy is unsaved until Save. Make it dirty so Save is enabled.
        form.original = EntryFields::default();
        form.original.entry_type = "Application".to_owned();
        form.raw = "[Desktop Entry]\nType=Application\n".to_owned();
        if !form.fields.name.trim().is_empty() {
            form.fields.name = format!("{} (copy)", form.fields.name.trim());
        }
        self.form = Some(form);
        self.selected = Some(key);
        self.status = Some(Status::info(
            "Copy made. Click Save to write the new local app.",
        ));
        self.confirm_delete = false;
    }

    /// Add a save to the undo history and drop the redo history.
    fn push_undo(&mut self, record: SaveHistory) {
        self.undo_history.push(record);
        if self.undo_history.len() > MAX_UNDO_STEPS {
            self.undo_history.remove(0);
        }
        self.redo_history.clear();
    }

    /// Reload after Undo or Redo changed a file on disk.
    fn reload_after_history(&mut self, entry_key: &EntryKey) {
        self.reload_entries();
        self.drafts.remove(entry_key);
        if self.selected.as_ref() == Some(entry_key) {
            self.load_entry_fresh(entry_key.clone());
        }
    }

    /// Write the bytes a file had before a save. None removes the file.
    fn write_history_bytes(path: &Path, before: &Option<Vec<u8>>) -> std::io::Result<()> {
        match before {
            Some(bytes) => fs::write(path, bytes),
            None => match fs::remove_file(path) {
                Ok(()) => Ok(()),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(error) => Err(error),
            },
        }
    }

    fn undo_last_save(&mut self) {
        let Some(record) = self.undo_history.pop() else {
            return;
        };
        let current = fs::read(&record.path).ok();
        match Self::write_history_bytes(&record.path, &record.before) {
            Ok(()) => {
                self.redo_history.push(SaveHistory {
                    path: record.path.clone(),
                    key: record.key.clone(),
                    before: current,
                });
                self.reload_after_history(&record.key);
                self.status = Some(Status::success(format!(
                    "Undid the save for {}. Restored the earlier file content.",
                    record.path.display()
                )));
            }
            Err(error) => {
                self.undo_history.push(record);
                self.status = Some(Status::error(format!(
                    "Could not undo the last save: {error}"
                )));
            }
        }
    }

    /// Write back the file content that Undo replaced.
    fn redo_last_undo(&mut self) {
        let Some(record) = self.redo_history.pop() else {
            return;
        };
        let current = fs::read(&record.path).ok();
        match Self::write_history_bytes(&record.path, &record.before) {
            Ok(()) => {
                self.undo_history.push(SaveHistory {
                    path: record.path.clone(),
                    key: record.key.clone(),
                    before: current,
                });
                self.reload_after_history(&record.key);
                self.status = Some(Status::success(format!(
                    "Redid the save for {}.",
                    record.path.display()
                )));
            }
            Err(error) => {
                self.redo_history.push(record);
                self.status = Some(Status::error(format!(
                    "Could not redo the last save: {error}"
                )));
            }
        }
    }

    /// True while a picker or the close prompt is open. Shortcuts for the
    /// editor do not run then.
    fn shortcut_blocked(&self) -> bool {
        self.icon_browser.is_some() || self.icon_files.is_some() || self.confirm_close
    }

    /// Find a local file name that is not in use.
    fn free_local_file_name(&self) -> String {
        let taken: HashSet<&str> = self
            .entries
            .iter()
            .filter(|entry| entry.source == Source::Local)
            .map(|entry| entry.file_name.as_str())
            .collect();
        let draft_names: HashSet<&str> = self
            .drafts
            .keys()
            .filter(|key| key.source == Source::Local)
            .map(|key| key.file_name.as_str())
            .collect();
        for index in 1.. {
            let name = if index == 1 {
                "new-app.desktop".to_owned()
            } else {
                format!("new-app-{index}.desktop")
            };
            let on_disk = self.user_dir.join(&name).exists();
            if name != ""
                && !taken.contains(name.as_str())
                && !draft_names.contains(name.as_str())
                && !on_disk
            {
                return name;
            }
        }
        "new-app.desktop".to_owned()
    }

    /// Save one form and set `status`. Used by the Save button.
    fn save_form(&mut self, form: Form, force_local: bool) {
        let result = self.savewrite(&form, force_local);
        match result {
            Ok((saved_path, before)) => {
                self.push_undo(SaveHistory {
                    path: saved_path.clone(),
                    key: form.key.clone(),
                    before,
                });
                self.finish_save(&form, &saved_path, force_local);
                self.refresh_menu_cache(std::slice::from_ref(&saved_path));
            }
            Err(error) => {
                self.status = Some(Status::error(error));
            }
        }
    }

    /// Save one form without a status line. Used by Save all and group actions.
    fn save_form_quiet(&mut self, form: &Form, force_local: bool) -> Result<PathBuf, String> {
        let (path, before) = self.savewrite(form, force_local)?;
        self.push_undo(SaveHistory {
            path: path.clone(),
            key: form.key.clone(),
            before,
        });
        Ok(path)
    }

    /// Run update-desktop-database for each folder that got a saved file.
    /// Adds a short note to the status line when the tool is missing or fails.
    fn refresh_menu_cache(&mut self, saved_paths: &[PathBuf]) {
        let mut dirs: Vec<PathBuf> = Vec::new();
        for path in saved_paths {
            if let Some(parent) = path.parent() {
                let parent = parent.to_path_buf();
                if !dirs.contains(&parent) {
                    dirs.push(parent);
                }
            }
        }
        let mut notes: Vec<String> = Vec::new();
        for dir in &dirs {
            if let Some(note) = desktop::update_desktop_database(dir)
                && !notes.contains(&note)
            {
                notes.push(note);
            }
        }
        if !notes.is_empty()
            && let Some(status) = &mut self.status
        {
            status.text.push(' ');
            status.text.push_str(&notes.join(" "));
        }
    }

    /// Write one form. Also returns the bytes the target had before the
    /// write, so Undo can put them back. None when the file is new.
    fn savewrite(
        &self,
        form: &Form,
        force_local: bool,
    ) -> Result<(std::path::PathBuf, Option<Vec<u8>>), String> {
        if form.fields.name.trim().is_empty() {
            return Err("Name cannot be empty. Changes were not saved.".to_owned());
        }
        if form.fields.name.contains('\n') || form.fields.name.contains('\r') {
            return Err("Name must be a single line. Changes were not saved.".to_owned());
        }
        if form.is_new && form.fields.exec.trim().is_empty() {
            return Err("Command cannot be empty. Changes were not saved.".to_owned());
        }
        if form.is_new && (form.fields.exec.contains('\n') || form.fields.exec.contains('\r')) {
            return Err("Command must be a single line. Changes were not saved.".to_owned());
        }
        // The spec allows only one of OnlyShowIn and NotShowIn.
        if !form.fields.only_show_in.trim().is_empty() && !form.fields.not_show_in.trim().is_empty()
        {
            return Err(
                "Use Only show in or Not show in, not both. Changes were not saved.".to_owned(),
            );
        }
        for action in &form.fields.actions_groups {
            if action.name.trim().is_empty() {
                return Err(format!(
                    "Action {} needs a name. Changes were not saved.",
                    action.id
                ));
            }
            if action.name.contains('\n') || action.name.contains('\r') {
                return Err(format!(
                    "Action {} name must be a single line. Changes were not saved.",
                    action.id
                ));
            }
            if action.exec.contains('\n') || action.exec.contains('\r') {
                return Err(format!(
                    "Action {} command must be a single line. Changes were not saved.",
                    action.id
                ));
            }
        }
        let problems = form.fields.action_mismatches();
        if !problems.is_empty() {
            return Err(format!(
                "Actions list and action groups do not match. {} Changes were not saved.",
                problems.join(" ")
            ));
        }
        let content = desktop::render_fields(&form.raw, &form.original, &form.fields);
        let save_local = force_local || form.key.source == Source::Local;
        if !save_local {
            let before = fs::read(&form.path).ok();
            if form.path.exists() {
                let _ = desktop::backup_entry(&form.path);
            }
            match desktop::write_entry(&form.path, &content, false) {
                Ok(()) => return Ok((form.path.clone(), before)),
                Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {}
                Err(error) => {
                    return Err(format!("Could not save {}: {error}", form.path.display()));
                }
            }
        }
        let local_path = self.user_dir.join(&form.key.file_name);
        let before = fs::read(&local_path).ok();
        if local_path.exists() {
            let _ = desktop::backup_entry(&local_path);
        }
        match desktop::write_entry(&local_path, &content, true) {
            Ok(()) => Ok((local_path, before)),
            Err(error) => Err(format!("Could not save {}: {error}", local_path.display())),
        }
    }

    fn finish_save(&mut self, form: &Form, saved_path: &Path, force_local: bool) {
        let was_system = form.key.source == Source::System;
        let had_local_override = self
            .entries
            .iter()
            .any(|entry| entry.source == Source::Local && entry.file_name == form.key.file_name);
        let _ = force_local;
        self.reload_entries();
        self.drafts.remove(&form.key);
        let reload_key = if form.is_new {
            form.key.clone()
        } else if was_system && saved_path != form.path {
            EntryKey {
                source: Source::Local,
                file_name: form.key.file_name.clone(),
            }
        } else {
            form.key.clone()
        };
        self.load_entry_fresh(reload_key.clone());
        self.confirm_delete = false;
        if reload_key.source == Source::Local
            && was_system
            && self.active_page() == Page::System
            && let Some(id) = self.nav_id_for(Page::Local)
        {
            self.nav.activate(id);
        }
        let message = if was_system && saved_path != form.path {
            format!(
                "Saved as a local override in {}. The system file was not changed.",
                saved_path.display()
            )
        } else if had_local_override && was_system {
            format!(
                "Saved to {}. A local override still takes precedence.",
                saved_path.display()
            )
        } else {
            format!("Saved to {}.", saved_path.display())
        };
        self.status = Some(Status::success(message));
    }

    fn delete_local(&mut self) {
        let Some(form) = self.form.clone() else {
            return;
        };
        if form.key.source != Source::Local {
            self.confirm_delete = false;
            return;
        }

        self.confirm_delete = false;
        self.drafts.remove(&form.key);
        match fs::remove_file(&form.path) {
            Ok(()) => {
                let was_on_local_page = self.active_page() == Page::Local;
                self.reload_entries();

                let system_key = EntryKey {
                    source: Source::System,
                    file_name: form.key.file_name.clone(),
                };
                self.selected = None;
                self.form = None;

                if was_on_local_page || !self.load_entry(system_key) {
                    self.status = Some(Status::success(format!(
                        "Deleted local file {}.",
                        form.path.display()
                    )));
                } else {
                    self.status = Some(Status::success(format!(
                        "Deleted local file {}. Showing the system entry.",
                        form.path.display()
                    )));
                }
                self.refresh_menu_cache(std::slice::from_ref(&form.path));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                self.reload_entries();
                self.selected = None;
                self.form = None;
                self.status = Some(Status::info("The local file was already removed."));
            }
            Err(error) => {
                self.status = Some(Status::error(format!(
                    "Could not delete {}: {error}",
                    form.path.display()
                )));
            }
        }
    }

    fn apply_icon(&mut self, target: IconTarget, value: String) {
        // Drop the cached handle so the new picture shows at once.
        ICON_CACHE.lock().expect("icon cache lock").take();
        if let Some(form) = &mut self.form {
            match target {
                IconTarget::Main => form.fields.icon = value,
                IconTarget::Action(index) => {
                    if let Some(action) = form.fields.actions_groups.get_mut(index) {
                        action.icon = value;
                    }
                }
            }
            self.status = None;
            self.confirm_delete = false;
        }
        self.sync_draft();
    }

    fn view_icon_browser<'a>(&self, browser: &'a IconBrowser) -> Element<'a, Message> {
        let space = cosmic::theme::spacing();
        let theme = browser.themes.get(browser.theme_index);
        let query = browser.query.trim().to_lowercase();
        let mut grid = widget::column::with_capacity(64)
            .spacing(space.space_xs)
            .width(Length::Fill);
        if browser.loading {
            grid = grid.push(widget::text::body("Reading icon themes. This can take a moment."));
        } else if let Some(theme) = theme {
            let matches = |name: &String| {
                query.is_empty() || name.to_lowercase().contains(&query)
            };
            let total_matches = theme.icons.keys().filter(|name| matches(name)).count();
            let rendered = total_matches.min(browser.limit);
            let mut row = widget::row::with_capacity(6)
                .spacing(space.space_xs)
                .align_y(Alignment::Center);
            let mut count = 0usize;
            for name in theme.icons.keys().filter(|name| matches(name)).take(rendered) {
                let Some(path) = theme.icons.get(name) else {
                    continue;
                };
                count += 1;
                let tile = widget::row::with_capacity(2)
                    .push(app_icon(path.to_string_lossy().as_ref(), 32))
                    .push(
                        widget::text::caption(name.clone())
                            .width(Length::Fixed(110.0))
                            .wrapping(cosmic::iced::widget::text::Wrapping::WordOrGlyph)
                            .ellipsize(cosmic::iced::widget::text::Ellipsize::End(
                                cosmic::iced::advanced::text::EllipsizeHeightLimit::Lines(1),
                            )),
                    )
                    .spacing(space.space_xs)
                    .align_y(Alignment::Center);
                let button = widget::button::custom(tile)
                    .on_press(Message::PickIcon(PickedIconName(name.clone())))
                    .width(Length::Fixed(160.0))
                    .height(Length::Fixed(40.0))
                    .padding(4)
                    .class(cosmic::theme::Button::Text);
                let button =
                    widget::mouse_area(button).on_enter(Message::PreviewIcon(name.clone()));
                row = row.push(widget::tooltip(
                    button,
                    widget::text::caption(name.clone()),
                    widget::tooltip::Position::Top,
                ));
                if count % 4 == 0 {
                    grid = grid.push(row);
                    row = widget::row::with_capacity(6)
                        .spacing(space.space_xs)
                        .align_y(Alignment::Center);
                }
            }
            if count % 4 != 0 {
                grid = grid.push(row);
            }
            if total_matches == 0 {
                grid = grid.push(widget::text::body("No icons match the search."));
            } else if total_matches > rendered {
                grid = grid.push(
                    widget::button::standard(format!(
                        "Show more icons ({} left)",
                        total_matches - rendered
                    ))
                    .on_press(Message::ShowMoreIcons),
                );
            }
        } else {
            grid = grid.push(widget::text::body("No icon themes were found."));
        }
        let preview = match (theme, browser_preview_name(browser)) {
            (Some(theme), Some(name)) if theme.icons.contains_key(&name) => {
                let path = &theme.icons[&name];
                large_icon_preview(
                    cached_icon_handle(path.to_string_lossy().as_ref()),
                    &name,
                    &format!("From the {} theme", theme.theme),
                    "Move the mouse over an icon to see it here.",
                )
            }
            _ => large_icon_preview(None, "", "", "Move the mouse over an icon to see it here."),
        };
        let content = widget::column::with_capacity(5)
            .push(widget::text::title2("Choose an icon"))
            .push(
                widget::row::with_capacity(3)
                    .push(
                        widget::text_input::search_input("Search icons", &browser.query)
                            .on_input(Message::IconSearchChanged).on_focus(Message::TextFieldFocused).on_unfocus(Message::TextFieldBlurred)
                            .width(Length::Fill),
                    )
                    .push(
                        widget::dropdown::dropdown(
                            &browser.theme_names[..],
                            Some(browser.theme_index),
                            Message::IconThemeSelected,
                        )
                        .width(Length::Fixed(190.0)),
                    )
                    .spacing(space.space_xs)
                    .align_y(Alignment::Center)
                    .width(Length::Fill),
            )
            .push(preview)
            .push(widget::scrollable::vertical(grid).height(Length::Fill))
            .push(
                widget::row::with_capacity(2)
                    .push(widget::space::horizontal())
                    .push(widget::button::standard("Cancel").on_press(Message::CloseIconBrowser))
                    .spacing(space.space_xs)
                    .align_y(Alignment::Center),
            )
            .spacing(space.space_s)
            .width(Length::Fill);
        widget::container(
            widget::container(content)
                .class(cosmic::theme::Container::Card)
                .padding(space.space_l)
                .width(Length::Fixed(720.0))
                .height(Length::Fixed(620.0)),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center)
        .into()
    }

    fn view_icon_files(&self, files: &IconFiles) -> Element<'_, Message> {
        let space = cosmic::theme::spacing();
        let images = icons::list_image_files(&files.dir);
        let mut list = widget::column::with_capacity(images.len() + 2)
            .spacing(space.space_xxs)
            .width(Length::Fill);
        if let Some(parent) = files.dir.parent() {
            list = list.push(
                widget::button::text("Up one folder")
                    .on_press(Message::OpenIconFolder(parent.to_owned()))
                    .width(Length::Fill),
            );
        }
        for path in &images {
            let label = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string());
            let row = widget::row::with_capacity(2)
                .push(app_icon(path.to_string_lossy().as_ref(), 24))
                .push(widget::text::body(label).width(Length::Fill))
                .spacing(space.space_xs)
                .align_y(Alignment::Center);
            let row = widget::mouse_area(
                widget::button::custom(row)
                    .on_press(Message::PickIconFile(path.clone()))
                    .width(Length::Fill),
            )
            .on_enter(Message::PreviewIconFile(path.clone()));
            list = list.push(row);
        }
        if images.is_empty() {
            list = list.push(widget::text::body("No image files in this folder."));
        }
        let preview = match files_preview_path(files, &images) {
            Some(path) if path.is_file() => large_icon_preview(
                cached_icon_handle(path.to_string_lossy().as_ref()),
                &path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string()),
                &path.display().to_string(),
                "Move the mouse over a file to see it here.",
            ),
            _ => large_icon_preview(None, "", "", "Move the mouse over a file to see it here."),
        };
        let content = widget::column::with_capacity(5)
            .push(widget::text::title2("Choose an image file"))
            .push(widget::text::caption(
                "PNG, SVG, JPG, GIF, WebP, BMP, ICO, and TIFF files are shown.",
            ))
            .push(
                widget::text_input::text_input(
                    "Folder path",
                    files.dir.to_string_lossy().into_owned(),
                )
                .on_input(Message::IconFileDirChanged).on_focus(Message::TextFieldFocused).on_unfocus(Message::TextFieldBlurred)
                .width(Length::Fill),
            )
            .push(preview)
            .push(widget::scrollable::vertical(list).height(Length::Fill))
            .push(
                widget::row::with_capacity(2)
                    .push(widget::space::horizontal())
                    .push(widget::button::standard("Cancel").on_press(Message::CloseIconFiles))
                    .spacing(space.space_xs)
                    .align_y(Alignment::Center),
            )
            .spacing(space.space_s)
            .width(Length::Fill);
        widget::container(
            widget::container(content)
                .class(cosmic::theme::Container::Card)
                .padding(space.space_l)
                .width(Length::Fixed(620.0))
                .height(Length::Fixed(580.0)),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center)
        .into()
    }

    fn view_close_prompt(&self) -> Element<'_, Message> {
        let space = cosmic::theme::spacing();
        let count = self.unsaved_count();
        let names = self.unsaved_names();
        let detail = if names.is_empty() {
            format!(
                "You have {count} unsaved change{}.",
                if count == 1 { "" } else { "s" }
            )
        } else {
            format!(
                "You have unsaved changes in {} app{}: {}.",
                count,
                if count == 1 { "" } else { "s" },
                names
            )
        };
        let card = widget::column::with_capacity(4)
            .push(widget::icon::from_name("dialog-warning-symbolic").size(48))
            .push(widget::text::title2("Close without saving?"))
            .push(widget::text::body(detail))
            .push(
                widget::row::with_capacity(3)
                    .push(widget::button::standard("Cancel").on_press(Message::CancelClose))
                    .push(
                        widget::button::destructive("Discard all and close")
                            .on_press(Message::CloseWithoutSaving),
                    )
                    .push(
                        widget::button::suggested("Save all and close")
                            .on_press(Message::SaveAndClose),
                    )
                    .spacing(space.space_xs)
                    .align_y(Alignment::Center),
            )
            .spacing(space.space_s)
            .align_x(Alignment::Center)
            .width(Length::Fill);
        widget::container(
            widget::container(card)
                .class(cosmic::theme::Container::Card)
                .padding(space.space_l)
                .width(Length::Fixed(520.0)),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center)
        .into()
    }

    fn unsaved_names(&self) -> String {
        let mut names: Vec<String> = self
            .drafts
            .values()
            .filter(|form| form.dirty())
            .map(|form| {
                let name = form.fields.name.trim();
                if name.is_empty() {
                    form.key.file_name.clone()
                } else {
                    format!("{} ({})", name, form.key.file_name)
                }
            })
            .collect();
        names.sort_by_key(|name| name.to_lowercase());
        names.join(", ")
    }

    fn view_about(&self) -> Element<'_, Message> {
        let space = cosmic::theme::spacing();
        let about = widget::about(&self.about, |url| Message::LaunchUrl(url.to_string()));
        let content = widget::column::with_capacity(2)
            .push(about)
            .push(widget::button::standard("Close").on_press(Message::CloseAbout))
            .spacing(space.space_s)
            .align_x(Alignment::Center);

        widget::container(content)
            .class(cosmic::theme::Container::Background)
            .padding(space.space_xl)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Horizontal::Center)
            .align_y(Vertical::Center)
            .into()
    }

    fn view_settings(&self) -> Element<'_, Message> {
        let space = cosmic::theme::spacing();
        let hidden_count = self
            .entries
            .iter()
            .filter(|entry| !entry.fields.visible())
            .count();
        let view_section = widget::settings::section::<Message>()
            .title("View")
            .add(
                widget::settings::item::builder("Application view")
                    .description(
                        "Grid shows 3 columns of large tiles. Compact grid shows 4 columns of small tiles. List shows one app on each line. The choice is saved between launches.",
                    )
                    .control(
                        widget::dropdown::dropdown(
                            &ViewMode::ALL_LABELS[..],
                            Some(self.view_mode.index()),
                            Message::ViewModeSelected,
                        )
                        .width(Length::Fixed(200.0)),
                    ),
            );
        let hidden_section = widget::settings::section::<Message>()
            .title("Hidden apps")
            .add(
                widget::settings::item::builder("Hidden apps last")
                    .description(
                        "On: hidden apps show after the other apps in the list. Off: they sort with the other apps. Hidden apps have NoDisplay=true or Hidden=true.",
                    )
                    .control(
                        widget::toggler(self.group_hidden_apps)
                            .on_toggle(Message::GroupHiddenApps),
                    ),
            )
            .add(
                widget::settings::item::builder("Hide hidden apps")
                    .description(
                        "On: hidden apps do not show in the app list. Off: they show with a Hidden mark. The files stay on disk.",
                    )
                    .control(
                        widget::toggler(self.hide_hidden_apps)
                            .on_toggle(Message::HideHiddenApps),
                    ),
            );
        let sort_section = widget::settings::section::<Message>()
            .title("Sorting")
            .add(
                widget::settings::item::builder("Sort applications")
                    .description(
                        "Choose the order of apps in the list. The choice is saved between launches.",
                    )
                    .control(
                        widget::dropdown::dropdown(
                            &SortMode::ALL_LABELS[..],
                            Some(self.sort_mode.index()),
                            Message::SortBy,
                        )
                        .width(Length::Fixed(200.0)),
                    ),
            );
        let count = widget::text::caption(format!(
            "{} hidden {} right now.",
            hidden_count,
            if hidden_count == 1 { "app" } else { "apps" }
        ));
        let content = widget::column::with_capacity(5)
            .push(widget::text::title2("Settings"))
            .push(view_section)
            .push(sort_section)
            .push(hidden_section)
            .push(count)
            .spacing(space.space_s)
            .width(Length::Fixed(720.0));

        widget::container(content)
            .class(cosmic::theme::Container::Background)
            .padding(space.space_xl)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Horizontal::Center)
            .align_y(Vertical::Top)
            .into()
    }

    fn view_sidebar(&self, page: Page) -> Element<'_, Message> {
        let space = cosmic::theme::spacing();
        let all_for_page: Vec<&DesktopEntry> =
            desktop::entries_for_source(&self.entries, page.source())
                .into_iter()
                .filter(|entry| !(self.hide_hidden_apps && !entry.fields.visible()))
                .collect();
        let total = all_for_page.len();
        let query_lower = self.query.trim().to_lowercase();
        let mut entries = all_for_page
            .into_iter()
            .filter(|entry| desktop::matches_query_lower(entry, &query_lower))
            .collect::<Vec<_>>();
        self.order_entries(&mut entries);

        let system_ids = self
            .entries
            .iter()
            .filter(|entry| entry.source == Source::System)
            .map(|entry| entry.file_name.as_str())
            .collect::<HashSet<_>>();
        let local_ids = self
            .entries
            .iter()
            .filter(|entry| entry.source == Source::Local)
            .map(|entry| entry.file_name.as_str())
            .collect::<HashSet<_>>();

        let search = widget::text_input::search_input("Search applications", &self.query)
            .id(widget::Id::new(SEARCH_INPUT_ID))
            .on_input(Message::Search).on_focus(Message::TextFieldFocused).on_unfocus(Message::TextFieldBlurred)
            .on_clear(Message::ClearSearch);

        let count_text = if self.loading_entries {
            "Reading applications…".to_owned()
        } else if self.query.trim().is_empty() {
            format!("{total} {}", if total == 1 { "entry" } else { "entries" })
        } else {
            format!("{} of {total} entries", entries.len())
        };

        let refresh_button = widget::button::icon(icon::from_name("view-refresh-symbolic"))
            .tooltip("Refresh the application list")
            .on_press(Message::Refresh);

        let new_button = widget::button::standard("New")
            .on_press(Message::NewApp)
            .tooltip("Create a new local application");
        let select_button = widget::button::text(if self.selecting { "Done" } else { "Select" })
            .on_press(Message::ToggleSelecting)
            .tooltip("Check apps to hide, show, or delete them together");

        let count_row = widget::row::with_capacity(5)
            .push(widget::text::caption(count_text))
            .push(widget::space::horizontal())
            .push(new_button)
            .push(select_button)
            .push(refresh_button)
            .spacing(space.space_xs)
            .align_y(Alignment::Center)
            .width(Length::Fill);

        // The sidebar is a fixed 350px wide panel. Only the visible rows
        // are built. Spacers keep the full scroll height, so a long list
        // does not make hundreds of tiles or load hundreds of icons at
        // once. The chosen view mode sets the columns and row sizes.
        let mode = self.view_mode;
        let columns = mode.columns();
        let row_height = mode.row_height();
        let gap = space.space_xs as f32;
        let pitch = row_height + gap;
        let total_rows = entries.len().div_ceil(columns);
        let view_height = if self.sidebar_height > 0.0 {
            self.sidebar_height
        } else {
            900.0
        };
        let offset = self.sidebar_offset.max(0.0);
        let first_row = ((offset / pitch).floor() as usize)
            .saturating_sub(1)
            .min(total_rows);
        let last_row = ((((offset + view_height) / pitch).ceil() as usize) + 2).min(total_rows);
        let mut grid = widget::column::with_capacity(last_row - first_row + 2)
            .spacing(space.space_xs)
            .width(Length::Fill);
        if first_row > 0 {
            grid = grid.push(
                widget::space::vertical()
                    .height(Length::Fixed((first_row as f32 * pitch - gap).max(0.0))),
            );
        }

        for row_index in first_row..last_row {
            let start = row_index * columns;
            let end = (start + columns).min(entries.len());
            let chunk = &entries[start..end];
            let mut row = widget::row::with_capacity(columns)
                .spacing(space.space_xs)
                .width(Length::Fill);

            for entry in chunk {
                let selected = self.selected.as_ref().is_some_and(|key| {
                    key.source == entry.source && key.file_name == entry.file_name
                });
                let kind = source_kind(entry, &system_ids, &local_ids);
                // Use the open draft fields when there is one. The tile
                // must show a Hide click at once, before the user saves.
                let visible = if selected {
                    self.form
                        .as_ref()
                        .map(|form| form.fields.visible())
                        .unwrap_or_else(|| entry.fields.visible())
                } else {
                    self.drafts
                        .iter()
                        .find(|(key, _)| {
                            key.source == entry.source && key.file_name == entry.file_name
                        })
                        .map(|(_, draft)| draft.fields.visible())
                        .unwrap_or_else(|| entry.fields.visible())
                };
                let dirty = self.draft_dirty_entry(entry);
                let checked = self.checked.contains(&entry.key());
                let tile = match mode {
                    ViewMode::Grid => {
                        grid_tile(entry, selected, kind, visible, dirty, checked, self.selecting)
                    }
                    ViewMode::Compact => {
                        compact_tile(entry, selected, kind, visible, dirty, checked, self.selecting)
                    }
                    ViewMode::List => {
                        list_row(entry, selected, kind, visible, dirty, checked, self.selecting)
                    }
                };
                row = row.push(tile);
            }

            if columns > 1 {
                let tile_width = if mode == ViewMode::Compact {
                    COMPACT_TILE_WIDTH
                } else {
                    TILE_WIDTH
                };
                for _ in chunk.len()..columns {
                    row = row.push(
                        widget::space::horizontal()
                            .width(Length::Fixed(tile_width))
                            .height(Length::Fixed(row_height)),
                    );
                }
            }

            grid = grid.push(row);
        }

        if last_row < total_rows {
            let bottom = (total_rows - last_row) as f32 * pitch - gap;
            grid = grid.push(
                widget::space::vertical()
                    .height(Length::Fixed(bottom.max(0.0))),
            );
        }

        let list_area: Element<'_, Message> = if self.loading_entries {
            widget::container(
                widget::column::with_capacity(2)
                    .push(widget::text::title3("Reading applications…"))
                    .push(widget::text::caption("This can take a moment."))
                    .spacing(space.space_xs)
                    .align_x(Alignment::Center),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Horizontal::Center)
            .align_y(Vertical::Center)
            .into()
        } else if entries.is_empty() {
            let (title, detail) = if self.query.trim().is_empty() {
                (
                    "No applications found",
                    format!(
                        "No desktop entries were found in {}.",
                        self.directory_for(page)
                    ),
                )
            } else {
                ("No matches", "Try a different search word.".to_owned())
            };

            widget::container(
                widget::column::with_capacity(3)
                    .push(widget::icon::from_name(FALLBACK_APP_ICON).size(48))
                    .push(widget::text::title3(title))
                    .push(widget::text::caption(detail))
                    .spacing(space.space_xs)
                    .align_x(Alignment::Center),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Horizontal::Center)
            .align_y(Vertical::Center)
            .into()
        } else {
            widget::scrollable::vertical(grid)
                .height(Length::Fill)
                .on_scroll(|viewport| {
                    Message::SidebarScrolled(
                        viewport.absolute_offset().y,
                        viewport.bounds().height,
                    )
                })
                .into()
        };
        let unsaved = self.unsaved_count();
        let bulk_row: Element<'_, Message> = if self.selecting {
            let count = self.checked.len();
            let local_checked = self
                .checked
                .iter()
                .filter(|key| {
                    key.source == Source::Local
                        && self.entries.iter().any(|entry| entry.key() == **key)
                })
                .count();
            let mut bar = widget::column::with_capacity(2)
                .push(
                    widget::row::with_capacity(3)
                        .push(widget::text::caption(format!("{count} selected")))
                        .push(widget::space::horizontal())
                        .push(widget::button::text("Clear").on_press(Message::BulkClear))
                        .spacing(space.space_xs)
                        .align_y(Alignment::Center)
                        .width(Length::Fill),
                )
                .push(
                    widget::row::with_capacity(3)
                        .push(
                            widget::button::text("Hide")
                                .on_press_maybe((count > 0).then_some(Message::BulkHide)),
                        )
                        .push(
                            widget::button::text("Show")
                                .on_press_maybe((count > 0).then_some(Message::BulkShow)),
                        )
                        .push(
                            widget::button::text("Delete local")
                                .on_press_maybe((local_checked > 0).then_some(Message::BulkDelete)),
                        )
                        .spacing(space.space_xs)
                        .align_y(Alignment::Center)
                        .width(Length::Fill),
                )
                .spacing(space.space_xxs)
                .width(Length::Fill);
            if self.confirm_bulk_delete {
                let noun = if local_checked == 1 { "file" } else { "files" };
                bar = bar.push(
                    widget::row::with_capacity(3)
                        .push(
                            widget::text::caption(format!(
                                "Delete {local_checked} local {noun}? This removes only local files."
                            ))
                            .width(Length::Fill),
                        )
                        .push(
                            widget::button::destructive("Delete")
                                .on_press(Message::ConfirmBulkDelete),
                        )
                        .push(
                            widget::button::standard("Cancel")
                                .on_press(Message::CancelBulkDelete),
                        )
                        .spacing(space.space_xs)
                        .align_y(Alignment::Center)
                        .width(Length::Fill),
                );
            }
            bar.into()
        } else if unsaved > 0 {
            let label = format!(
                "{} unsaved change{}",
                unsaved,
                if unsaved == 1 { "" } else { "s" }
            );
            widget::row::with_capacity(4)
                .push(widget::text::caption(format!(
                    "{label}. They stay open when you switch apps."
                )))
                .push(widget::space::horizontal())
                .push(widget::button::text("Save all").on_press(Message::SaveAll))
                .push(widget::button::text("Discard all").on_press(Message::DiscardAll))
                .spacing(space.space_xs)
                .align_y(Alignment::Center)
                .width(Length::Fill)
                .into()
        } else {
            widget::row::with_capacity(0).width(Length::Fill).into()
        };

        let sidebar = widget::column::with_capacity(8)
            .push(widget::text::title3(page.title()))
            .push(search)
            .push(count_row)
            .push(bulk_row)
            .push(list_area)
            .spacing(space.space_s)
            .width(Length::Fill)
            .height(Length::Fill);

        widget::container(sidebar)
            .class(cosmic::theme::Container::Background)
            .padding(space.space_m)
            .width(Length::Fixed(SIDEBAR_WIDTH))
            .height(Length::Fill)
            .into()
    }

    fn directory_for(&self, page: Page) -> String {
        match page.source() {
            Some(Source::System) => self.system_dir.display().to_string(),
            Some(Source::Local) => self.user_dir.display().to_string(),
            None => format!(
                "{} or {}",
                self.system_dir.display(),
                self.user_dir.display()
            ),
        }
    }

    fn view_editor(&self, page: Page) -> Element<'_, Message> {
        let Some(form) = &self.form else {
            return self.empty_editor(page);
        };

        let space = cosmic::theme::spacing();
        let has_system_copy = self
            .entries
            .iter()
            .any(|entry| entry.source == Source::System && entry.file_name == form.key.file_name);
        let has_local_copy = self
            .entries
            .iter()
            .any(|entry| entry.source == Source::Local && entry.file_name == form.key.file_name);

        let kind = if form.is_new {
            SourceKind::New
        } else {
            match form.key.source {
                Source::System => SourceKind::System,
                Source::Local => {
                    if has_system_copy {
                        SourceKind::Override
                    } else {
                        SourceKind::Local
                    }
                }
            }
        };

        let display_name = if form.fields.name.trim().is_empty() {
            form.key.file_name.as_str()
        } else {
            form.fields.name.as_str()
        };

        let mut title_row = widget::row::with_capacity(4)
            .push(widget::text::title2(display_name))
            .spacing(space.space_xs)
            .align_y(Alignment::Center);
        if !form.fields.visible() {
            title_row = title_row.push(
                widget::container(widget::text::caption("Hidden"))
                    .class(cosmic::theme::Container::Secondary)
                    .padding([2, 8]),
            );
        }
        if form.dirty() {
            title_row = title_row.push(
                widget::container(widget::text::caption("Unsaved changes"))
                    .class(cosmic::theme::Container::Secondary)
                    .padding([2, 8]),
            );
        }

        let meta = widget::column::with_capacity(3)
            .push(title_row)
            .push(
                widget::row::with_capacity(3)
                    .push(kind.badge(16))
                    .push(widget::text::caption(format!(
                        "{} · {}",
                        form.key.file_name,
                        form.key.source.label()
                    )))
                    .spacing(space.space_xs)
                    .align_y(Alignment::Center)
                    .width(Length::Fill),
            )
            .push(
                widget::row::with_capacity(2)
                    .push(
                        widget::text::caption(form.path.display().to_string())
                            .width(Length::Fill)
                            .wrapping(cosmic::iced::widget::text::Wrapping::WordOrGlyph),
                    )
                    .push(
                        widget::button::icon(icon::from_name("edit-copy-symbolic"))
                            .tooltip("Copy the file path")
                            .on_press(Message::CopyPath),
                    )
                    .spacing(space.space_xs)
                    .align_y(Alignment::Center)
                    .width(Length::Fill),
            )
            .spacing(2)
            .width(Length::Fill);

        let header = widget::row::with_capacity(2)
            .push(app_icon(&form.fields.icon, 48))
            .push(meta)
            .spacing(space.space_s)
            .align_y(Alignment::Center)
            .width(Length::Fill);

        let mut editor = widget::column::with_capacity(8)
            .push(header)
            .spacing(space.space_s)
            .width(Length::Fill)
            .height(Length::Fill);

        if let Some(status) = &self.status {
            let status_row = widget::row::with_capacity(2)
                .push(widget::icon::from_name(status.icon_name()).size(16))
                .push(widget::text::body(&status.text))
                .spacing(space.space_xs)
                .align_y(Alignment::Center)
                .width(Length::Fill);
            editor = editor.push(
                widget::container(status_row)
                    .class(cosmic::theme::Container::Card)
                    .padding(space.space_xs)
                    .width(Length::Fill),
            );
        }

        let problems = self.entry_problems(&form.fields);
        let check_row = if problems.is_empty() {
            widget::row::with_capacity(2)
                .push(widget::icon::from_name("emblem-ok-symbolic").size(16))
                .push(widget::text::caption("Check: no problems found."))
                .spacing(space.space_xs)
                .align_y(Alignment::Center)
                .width(Length::Fill)
        } else {
            let mut list = widget::column::with_capacity(problems.len() + 1)
                .push(widget::text::body("Check found problems:"))
                .spacing(2);
            for problem in &problems {
                list = list.push(widget::text::caption(format!("• {problem}")));
            }
            widget::row::with_capacity(2)
                .push(widget::icon::from_name("dialog-warning-symbolic").size(16))
                .push(list)
                .spacing(space.space_xs)
                .align_y(Alignment::Center)
                .width(Length::Fill)
        };
        editor = editor.push(
            widget::container(check_row)
                .class(cosmic::theme::Container::Card)
                .padding(space.space_xs)
                .width(Length::Fill),
        );

        if form.key.source == Source::System && !desktop::is_writable(&form.path) {
            let banner_row = widget::row::with_capacity(2)
                .push(widget::icon::from_name("dialog-information-symbolic").size(16))
                .push(widget::text::caption(format!(
                    "This system file is read-only for your user. Save creates a local override in {}.",
                    self.user_dir.display()
                )))
                .spacing(space.space_xs)
                .align_y(Alignment::Center)
                .width(Length::Fill);
            editor = editor.push(
                widget::container(banner_row)
                    .class(cosmic::theme::Container::Card)
                    .padding(space.space_xs)
                    .width(Length::Fill),
            );
        }

        let form_view = self.view_form(form, has_local_copy);
        editor = editor
            .push(widget::scrollable::vertical(form_view).height(Length::Fill))
            .push(self.view_footer(form, has_local_copy));

        editor.into()
    }

    fn empty_editor(&self, page: Page) -> Element<'_, Message> {
        let space = cosmic::theme::spacing();
        let detail = match page {
            Page::System => "Pick a system entry from the list to view or edit it.",
            Page::Local => "Pick a local entry from the list to view or edit it.",
            _ => "Pick an application from the list to view or edit its menu entry.",
        };

        widget::container(
            widget::column::with_capacity(3)
                .push(widget::icon::from_name(FALLBACK_APP_ICON).size(64))
                .push(widget::text::title2("Select an application"))
                .push(widget::text::body(detail))
                .spacing(space.space_xs)
                .align_x(Alignment::Center),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center)
        .into()
    }

    fn view_form<'a>(&'a self, form: &'a Form, has_local_copy: bool) -> Element<'a, Message> {
        let space = cosmic::theme::spacing();

        let identity = widget::settings::section::<Message>()
            .title("Application")
            .add(field_column(
                "Name",
                Some("Required. This name is shown in the application menu."),
                widget::text_input::text_input("Application name", &form.fields.name)
                    .on_input(|value| Message::Field(Field::Name, value)).on_focus(Message::TextFieldFocused).on_unfocus(Message::TextFieldBlurred),
            ))
            .add(field_column(
                "Generic name",
                Some("A short description of the kind of application, like \"Web Browser\"."),
                widget::text_input::text_input("Generic name", &form.fields.generic_name)
                    .on_input(|value| Message::Field(Field::GenericName, value)).on_focus(Message::TextFieldFocused).on_unfocus(Message::TextFieldBlurred),
            ))
            .add(field_column(
                "Comment",
                Some("A short description shown as a tooltip in menus."),
                widget::text_input::text_input("Description", &form.fields.comment)
                    .on_input(|value| Message::Field(Field::Comment, value)).on_focus(Message::TextFieldFocused).on_unfocus(Message::TextFieldBlurred),
            ))
            .add(field_column(
                "Icon",
                Some("An icon theme name or a path to an image file. Use Browse to pick from icon themes, or Choose file for a PNG or other image file."),
                widget::column::with_capacity(2)
                    .push(
                        widget::row::with_capacity(3)
                            .push(
                                widget::text_input::text_input("Icon name", &form.fields.icon)
                                    .on_input(|value| Message::Field(Field::Icon, value)).on_focus(Message::TextFieldFocused).on_unfocus(Message::TextFieldBlurred)
                                    .width(Length::Fill),
                            )
                            .push(widget::button::standard("Browse").on_press(Message::BrowseIcons(IconTarget::Main)))
                            .push(widget::button::standard("Choose file").on_press(Message::ChooseIconFile(IconTarget::Main)))
                            .spacing(8)
                            .align_y(Alignment::Center)
                            .width(Length::Fill),
                    )
                    .push(icon_field_preview(&form.fields.icon))
                    .spacing(4)
                    .width(Length::Fill),
            ))
            .add(field_column(
                "Spec version",
                Some("Desktop Entry Specification version this file follows, for example 1.1. Leave empty to omit it."),
                widget::text_input::text_input("Optional, for example 1.1", &form.fields.version)
                    .on_input(|value| Message::Field(Field::Version, value)).on_focus(Message::TextFieldFocused).on_unfocus(Message::TextFieldBlurred),
            ));

        let menu = widget::settings::section::<Message>()
            .title("Menu")
            .add(field_column(
                "Categories",
                Some("Separate categories with semicolons, for example: Development;Utility;"),
                widget::text_input::text_input("Category;Another;", &form.fields.categories)
                    .on_input(|value| Message::Field(Field::Categories, value)).on_focus(Message::TextFieldFocused).on_unfocus(Message::TextFieldBlurred),
            ))
            .add(field_column(
                "Keywords",
                Some("Extra search words, separated by semicolons."),
                widget::text_input::text_input("keyword;another;", &form.fields.keywords)
                    .on_input(|value| Message::Field(Field::Keywords, value)).on_focus(Message::TextFieldFocused).on_unfocus(Message::TextFieldBlurred),
            ))
            .add(field_column(
                "MIME types",
                Some("File types this app can open, separated by semicolons, for example text/plain;"),
                widget::text_input::text_input("text/plain;image/png;", &form.fields.mime_type)
                    .on_input(|value| Message::Field(Field::MimeType, value)).on_focus(Message::TextFieldFocused).on_unfocus(Message::TextFieldBlurred),
            ))
            .add(field_column(
                "Actions",
                Some("Action names, separated by semicolons. Each name needs its own [Desktop Action name] group below."),
                widget::text_input::text_input("NewWindow;OpenFolder;", &form.fields.actions)
                    .on_input(|value| Message::Field(Field::Actions, value)).on_focus(Message::TextFieldFocused).on_unfocus(Message::TextFieldBlurred),
            ))
            .add(field_column(
                "Only show in",
                Some("Show only in these desktops, separated by semicolons, for example COSMIC;. Leave empty if you do not use it. Use this or Not show in, not both."),
                widget::text_input::text_input("COSMIC;", &form.fields.only_show_in)
                    .on_input(|value| Message::Field(Field::OnlyShowIn, value)).on_focus(Message::TextFieldFocused).on_unfocus(Message::TextFieldBlurred),
            ))
            .add(field_column(
                "Not show in",
                Some("Hide in these desktops, separated by semicolons, for example GNOME;. Leave empty if you do not use it. Use this or Only show in, not both."),
                widget::text_input::text_input("GNOME;", &form.fields.not_show_in)
                    .on_input(|value| Message::Field(Field::NotShowIn, value)).on_focus(Message::TextFieldFocused).on_unfocus(Message::TextFieldBlurred),
            ))
            .add(
                widget::settings::item::builder("Hide app")
                    .description(
                        "On: hide this app from the application menu. This sets NoDisplay=true. Off: show it in the menu. Save to keep the change.",
                    )
                    .control(
                        widget::toggler(!form.fields.visible())
                            .on_toggle(|hide| Message::SetVisible(!hide)),
                    ),
            );

        let launch = widget::settings::section::<Message>()
            .title("Launch")
            .add(field_column(
                "Command",
                Some("The executable and arguments. Field codes like %U or %F are allowed."),
                widget::text_input::text_input("command %U", &form.fields.exec)
                    .on_input(|value| Message::Field(Field::Exec, value)).on_focus(Message::TextFieldFocused).on_unfocus(Message::TextFieldBlurred),
            ))
            .add(field_column(
                "Test command",
                Some("Optional path or name of the program. The menu shows this app only if the program exists."),
                widget::text_input::text_input("Optional", &form.fields.try_exec)
                    .on_input(|value| Message::Field(Field::TryExec, value)).on_focus(Message::TextFieldFocused).on_unfocus(Message::TextFieldBlurred),
            ))
            .add(field_column(
                "Working directory",
                Some("Optional directory to start the application in."),
                widget::text_input::text_input("Optional", &form.fields.working_dir)
                    .on_input(|value| Message::Field(Field::WorkingDir, value)).on_focus(Message::TextFieldFocused).on_unfocus(Message::TextFieldBlurred),
            ))
            .add(
                widget::settings::item::builder("Run in terminal")
                    .description("Open a terminal window when this application starts.")
                    .control(widget::toggler(form.fields.terminal).on_toggle(Message::SetTerminal)),
            )
            .add(
                widget::settings::item::builder("Start with D-Bus")
                    .description("Let the system start this app with D-Bus. The Command line is still kept for other systems.")
                    .control(
                        widget::toggler(form.fields.dbus_activatable)
                            .on_toggle(Message::SetDBusActivatable),
                    ),
            )
            .add(
                widget::settings::item::builder("Startup warning")
                    .description("Know that the app shows a start icon while it starts.")
                    .control(
                        widget::toggler(form.fields.startup_notify)
                            .on_toggle(Message::SetStartupNotify),
                    ),
            )
            .add(field_column(
                "Window class",
                Some("Optional window class name for the start icon."),
                widget::text_input::text_input("Optional", &form.fields.startup_wm_class)
                    .on_input(|value| Message::Field(Field::StartupWMClass, value)).on_focus(Message::TextFieldFocused).on_unfocus(Message::TextFieldBlurred),
            ));

        let mut translations = widget::settings::section::<Message>()
            .title("Localized names and comments")
            .add(field_column(
                "Add language",
                Some("Type a language code such as de or pt_BR. Add language creates Name[code], GenericName[code], and Comment[code] rows."),
                widget::row::with_capacity(2)
                    .push(
                        widget::text_input::text_input("Language code, for example de", &form.new_language)
                            .on_input(Message::LanguageInput).on_focus(Message::TextFieldFocused).on_unfocus(Message::TextFieldBlurred)
                            .width(Length::Fill),
                    )
                    .push(widget::button::standard("Add language").on_press(Message::AddLocalized))
                    .spacing(8)
                    .align_y(Alignment::Center)
                    .width(Length::Fill),
            ));
        for (index, text) in form.fields.localized.iter().enumerate() {
            translations = translations.add(field_column(
                &text.key,
                None,
                widget::row::with_capacity(2)
                    .push(
                        widget::text_input::text_input("Value", &text.value)
                            .on_input(move |value| Message::LocalizedField(index, value))
                            .on_focus(Message::TextFieldFocused)
                            .on_unfocus(Message::TextFieldBlurred)
                            .width(Length::Fill),
                    )
                    .push(widget::button::text("Remove").on_press(Message::RemoveLocalized(index)))
                    .spacing(8)
                    .align_y(Alignment::Center)
                    .width(Length::Fill),
            ));
        }

        let mut column = widget::column::with_capacity(5 + form.fields.actions_groups.len() * 2)
            .push(identity)
            .push(menu)
            .push(launch)
            .push(translations)
            .spacing(space.space_l)
            .width(Length::Fill);

        let mismatches = form.fields.action_mismatches();
        if !mismatches.is_empty() {
            column = column.push(
                widget::text::body(format!("Warning: {}", mismatches.join(" ")))
                    .width(Length::Fill),
            );
        }
        column =
            column.push(widget::button::standard("Add action group").on_press(Message::AddAction));

        for (index, action) in form.fields.actions_groups.iter().enumerate() {
            let section = widget::settings::section::<Message>()
                .title(format!("Action: {}", action.id))
                .add(field_column(
                    "Name",
                    Some("Required. The label shown for this action."),
                    widget::text_input::text_input("Action name", &action.name)
                        .on_input(move |value| Message::ActionField(index, ActionField::Name, value)).on_focus(Message::TextFieldFocused).on_unfocus(Message::TextFieldBlurred),
                ))
                .add(field_column(
                    "Command",
                    Some("The executable and arguments for this action. Field codes like %U or %F are allowed."),
                    widget::text_input::text_input("command %U", &action.exec)
                        .on_input(move |value| Message::ActionField(index, ActionField::Exec, value)).on_focus(Message::TextFieldFocused).on_unfocus(Message::TextFieldBlurred),
                ))
                .add(field_column(
                    "Icon",
                    Some("Optional icon name or path for this action. Leave empty to omit it. Use Browse or Choose file to pick one."),
                    widget::column::with_capacity(2)
                        .push(widget::row::with_capacity(3)
                            .push(widget::text_input::text_input("Optional", &action.icon).on_input(move |value| Message::ActionField(index, ActionField::Icon, value)).on_focus(Message::TextFieldFocused).on_unfocus(Message::TextFieldBlurred).width(Length::Fill))
                            .push(widget::button::standard("Browse").on_press(Message::BrowseIcons(IconTarget::Action(index))))
                            .push(widget::button::standard("Choose file").on_press(Message::ChooseIconFile(IconTarget::Action(index))))
                            .spacing(8)
                            .align_y(Alignment::Center)
                            .width(Length::Fill))
                        .push(icon_field_preview(&action.icon))
                        .spacing(4)
                        .width(Length::Fill),
                ));
            column = column.push(section);
            column = column.push(
                widget::button::text("Remove this action group")
                    .on_press(Message::RemoveAction(index)),
            );
        }

        if form.key.source == Source::Local && has_local_copy {
            column = column.push(
                widget::text::caption(
                    "This local file takes precedence over a system entry with the same file name.",
                )
                .width(Length::Fill),
            );
        }

        column.into()
    }

    fn view_footer(&self, form: &Form, has_local_copy: bool) -> Element<'_, Message> {
        let space = cosmic::theme::spacing();

        let save_button =
            widget::button::suggested("Save").on_press_maybe(form.dirty().then_some(Message::Save));

        let mut actions = widget::row::with_capacity(5)
            .push(save_button)
            .spacing(space.space_xs)
            .align_y(Alignment::Center)
            .width(Length::Fill);

        if form.dirty() {
            actions = actions.push(widget::button::standard("Revert").on_press(Message::Revert));
        }

        if form.key.source == Source::System {
            let label = if has_local_copy {
                "Overwrite local override"
            } else {
                "Save local override"
            };
            actions = actions.push(widget::button::standard(label).on_press(Message::SaveLocal));
        }

        if !form.is_new {
            actions = actions
                .push(widget::button::standard("Duplicate app").on_press(Message::DuplicateApp));
        }

        actions = actions.push(widget::space::horizontal());

        let undo_button = widget::button::standard("Undo last save")
            .on_press_maybe((!self.undo_history.is_empty()).then_some(Message::UndoLastSave));
        actions = actions.push(undo_button);
        let redo_button = widget::button::standard("Redo last save")
            .on_press_maybe((!self.redo_history.is_empty()).then_some(Message::RedoLastSave));
        actions = actions.push(redo_button);

        if form.key.source == Source::Local && !form.is_new && !self.confirm_delete {
            actions =
                actions.push(widget::button::text("Delete local file").on_press(Message::Delete));
        }

        let mut footer = widget::column::with_capacity(2)
            .push(widget::divider::horizontal::light())
            .push(actions)
            .spacing(space.space_xs)
            .width(Length::Fill);

        if form.key.source == Source::Local && self.confirm_delete {
            let confirm_row = widget::row::with_capacity(5)
                .push(widget::icon::from_name("dialog-warning-symbolic").size(16))
                .push(
                    widget::text::body(format!(
                        "Delete {}? This removes only the local file.",
                        form.path.display()
                    ))
                    .width(Length::Fill),
                )
                .push(widget::button::destructive("Delete").on_press(Message::ConfirmDelete))
                .push(widget::button::standard("Cancel").on_press(Message::CancelDelete))
                .spacing(space.space_xs)
                .align_y(Alignment::Center)
                .width(Length::Fill);
            footer = footer.push(confirm_row);
        }

        footer.into()
    }
}

/// Build an icon widget from a desktop entry's `Icon` value.
///
/// The value can be an image path, a `file://` URI, or an icon theme name.
/// PNG, JPEG, GIF, WebP, TIFF, BMP, ICO, and SVG files are supported.
fn app_icon(icon: &str, size: u16) -> Element<'static, Message> {
    if let Some(handle) = cached_icon_handle(icon) {
        widget::icon::icon(handle).size(size).into()
    } else {
        fallback_icon(size)
    }
}

/// The preview next to a typed icon value. It shows the picture and
/// says if the value was found. `value` is the field text.
fn icon_field_preview(value: &str) -> Element<'static, Message> {
    let space = cosmic::theme::spacing();
    let handle = cached_icon_handle(value);
    let status = icon_preview_status(value, handle.is_some());
    let picture: Element<'static, Message> = match (handle, status) {
        (Some(handle), _) => widget::icon::icon(handle).size(48).into(),
        (None, IconPreviewStatus::MissingPath | IconPreviewStatus::MissingName) => {
            widget::icon::from_name("dialog-error-symbolic")
                .size(48)
                .into()
        }
        (None, _) => fallback_icon(48),
    };
    let mut texts = widget::column::with_capacity(2)
        .push(widget::text::caption(icon_preview_text(status).to_owned()))
        .spacing(2)
        .width(Length::Fill);
    let shown = value.trim();
    if !shown.is_empty() && status != IconPreviewStatus::Empty {
        texts = texts.push(widget::text::caption(shown.to_owned()));
    }
    widget::row::with_capacity(2)
        .push(picture)
        .push(texts)
        .spacing(space.space_xs)
        .align_y(Alignment::Center)
        .width(Length::Fill)
        .into()
}

/// Cache resolved icon handles so icon theme and file lookups do not run on
/// every redraw.
fn cached_icon_handle(icon: &str) -> Option<Handle> {
    let trimmed = icon.trim();
    if trimmed.is_empty() {
        return None;
    }

    let mut cache = ICON_CACHE.lock().expect("icon cache lock");
    let cache = cache.get_or_insert_with(HashMap::new);
    if let Some(cached) = cache.get(trimmed) {
        return cached.clone();
    }

    let resolved = resolve_icon_handle(trimmed);
    cache.insert(trimmed.to_owned(), resolved.clone());
    resolved
}

fn resolve_icon_handle(icon: &str) -> Option<Handle> {
    if let Some(path) = icon_path(icon) {
        if is_renderable_icon_file(&path) {
            return Some(widget::icon::from_path(path));
        }
        return None;
    }

    let named = widget::icon::from_name(icon);
    if named.clone().path().is_none() {
        return None;
    }
    Some(named.handle())
}

fn fallback_icon(size: u16) -> Element<'static, Message> {
    widget::icon::from_name(FALLBACK_APP_ICON).size(size).into()
}

fn icon_path(icon: &str) -> Option<PathBuf> {
    if let Some(uri_path) = icon.strip_prefix("file://") {
        return Some(PathBuf::from(percent_decode(uri_path)));
    }
    if let Some(home_path) = icon.strip_prefix("~/") {
        let home = std::env::var_os("HOME")?;
        return Some(PathBuf::from(home).join(home_path));
    }
    if icon.starts_with('/') {
        return Some(PathBuf::from(icon));
    }
    None
}

fn is_renderable_icon_file(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    if path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("svg"))
    {
        return true;
    }

    image::ImageReader::open(path)
        .and_then(image::ImageReader::with_guessed_format)
        .is_ok_and(|reader| reader.format().is_some())
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let Ok(byte) = u8::from_str_radix(&value[index + 1..index + 3], 16)
        {
            decoded.push(byte);
            index += 3;
            continue;
        }
        decoded.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

/// Which icon field a picker writes to.
#[derive(Clone, Copy, Debug)]
pub enum IconTarget {
    Main,
    Action(usize),
}

/// A picked icon name from a theme.
#[derive(Clone, Debug)]
pub struct PickedIconName(String);

/// State for the icon browser window.
#[derive(Clone, Debug)]
struct IconBrowser {
    target: IconTarget,
    themes: Rc<Vec<ThemeIcons>>,
    /// Theme names for the dropdown. Kept here, so the view does not
    /// build or leak strings on every redraw.
    theme_names: Vec<String>,
    theme_index: usize,
    query: String,
    /// Icon name the field had when the browser opened.
    current: String,
    /// Icon name under the mouse. It drives the large preview.
    hovered: Option<String>,
    /// True while the icon folders are still being read.
    loading: bool,
    /// How many matching icons to show now.
    limit: usize,
}

/// Put a finished theme list into the browser and select the theme
/// that holds the opening icon, when there is one.
fn apply_browser_themes(browser: &mut IconBrowser, themes: Rc<Vec<ThemeIcons>>) {
    let current = browser.current.trim();
    browser.theme_index = themes
        .iter()
        .position(|theme| theme.icons.contains_key(current))
        .unwrap_or(0);
    browser.theme_names = themes.iter().map(|theme| theme.theme.clone()).collect();
    browser.themes = themes;
    browser.loading = false;
}

/// The icon to show in the large preview of the icon browser.
/// The icon under the mouse wins. Else the opening icon wins.
/// Else the first icon that matches the search wins.
fn browser_preview_name(browser: &IconBrowser) -> Option<String> {
    let theme = browser.themes.get(browser.theme_index)?;
    let query = browser.query.trim().to_lowercase();
    let matches = |name: &str| query.is_empty() || name.to_lowercase().contains(&query);
    if let Some(name) = &browser.hovered
        && theme.icons.contains_key(name)
        && matches(name)
    {
        return Some(name.clone());
    }
    let current = browser.current.trim();
    if theme.icons.contains_key(current) && matches(current) {
        return Some(current.to_owned());
    }
    theme.icons.keys().find(|name| matches(name)).cloned()
}

/// State for the image file chooser window.
#[derive(Clone, Debug)]
struct IconFiles {
    target: IconTarget,
    dir: PathBuf,
    /// Icon value the field had when the chooser opened.
    current: String,
    /// File under the mouse. It drives the large preview.
    hovered: Option<PathBuf>,
}

/// The file to show in the large preview of the file chooser.
/// The file under the mouse wins. Else the opening file wins.
/// Else no file is shown.
fn files_preview_path(files: &IconFiles, images: &[PathBuf]) -> Option<PathBuf> {
    if let Some(path) = &files.hovered
        && images.contains(path)
    {
        return Some(path.clone());
    }
    let current = icon_path(files.current.trim())?;
    images.contains(&current).then_some(current)
}

/// What the preview next to a typed icon value should say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum IconPreviewStatus {
    Empty,
    Found,
    MissingPath,
    MissingName,
}

/// Classify a typed icon value. A path is a value that starts with
/// `/`, `~/`, or `file://`. Every other value is an icon theme name.
fn icon_preview_status(value: &str, found: bool) -> IconPreviewStatus {
    let value = value.trim();
    if value.is_empty() {
        IconPreviewStatus::Empty
    } else if found {
        IconPreviewStatus::Found
    } else if icon_path(value).is_some() {
        IconPreviewStatus::MissingPath
    } else {
        IconPreviewStatus::MissingName
    }
}

/// Short text for the preview next to a typed icon value.
fn icon_preview_text(status: IconPreviewStatus) -> &'static str {
    match status {
        IconPreviewStatus::Empty => "No icon set.",
        IconPreviewStatus::Found => "Icon found.",
        IconPreviewStatus::MissingPath => {
            "This file was not found, or it is not a supported image."
        }
        IconPreviewStatus::MissingName => "No icon with this name was found.",
    }
}

/// The large picture in a picker. `handle` is None when the picture
/// cannot be shown. `name` and `detail` are the text next to it.
fn large_icon_preview(
    handle: Option<Handle>,
    name: &str,
    detail: &str,
    empty_text: &str,
) -> Element<'static, Message> {
    let space = cosmic::theme::spacing();
    let has_picture = handle.is_some();
    let picture: Element<'static, Message> = match handle {
        Some(handle) => widget::icon::icon(handle).size(96).into(),
        None if name.is_empty() => widget::icon::from_name(FALLBACK_APP_ICON).size(96).into(),
        None => widget::icon::from_name("dialog-error-symbolic")
            .size(96)
            .into(),
    };
    let text: Element<'static, Message> = if name.is_empty() {
        widget::text::body(empty_text.to_owned()).into()
    } else if !has_picture {
        widget::column::with_capacity(2)
            .push(widget::text::body(name.to_owned()))
            .push(widget::text::caption("This picture cannot be shown."))
            .spacing(2)
            .into()
    } else {
        widget::column::with_capacity(2)
            .push(widget::text::body(name.to_owned()))
            .push(widget::text::caption(detail.to_owned()))
            .spacing(2)
            .into()
    };
    widget::row::with_capacity(2)
        .push(picture)
        .push(text)
        .spacing(space.space_s)
        .align_y(Alignment::Center)
        .width(Length::Fill)
        .into()
}

/// The kind of file behind an entry.
#[derive(Clone, Copy)]
enum SourceKind {
    /// A system file in `/usr/share/applications`.
    System,
    /// A local file with no system file of the same name.
    Local,
    /// A local file that replaces a system file of the same name.
    Override,
    /// A system file that has a local file of the same name.
    Overridden,
    /// A new local file that has no file on disk yet.
    New,
}

impl SourceKind {
    /// Icon name for this kind (COSMIC/Adwaita symbolic icons).
    fn icon_name(self) -> &'static str {
        match self {
            Self::System | Self::Overridden => "computer-symbolic",
            Self::Local => "user-home-symbolic",
            Self::Override => "document-edit-symbolic",
            Self::New => "document-new-symbolic",
        }
    }

    /// Words for this kind. Shown as a tooltip only.
    fn label(self) -> &'static str {
        match self {
            Self::System => "System file",
            Self::Local => "Local file",
            Self::Override => "Local override",
            Self::Overridden => "System file, overridden locally",
            Self::New => "New local file",
        }
    }

    /// Small symbol for this kind, with the label as a tooltip.
    fn badge(self, size: u16) -> Element<'static, Message> {
        widget::tooltip(
            widget::icon::from_name(self.icon_name()).size(size),
            widget::text::caption(self.label()),
            widget::tooltip::Position::Top,
        )
        .into()
    }
}

/// Small symbol with a word as a tooltip.
fn badge_icon(name: &'static str, label: &'static str, size: u16) -> Element<'static, Message> {
    widget::tooltip(
        widget::icon::from_name(name).size(size),
        widget::text::caption(label),
        widget::tooltip::Position::Top,
    )
    .into()
}

/// The badge row for one list tile: source kind, then checked, hidden,
/// and unsaved.
fn tile_badges(
    kind: SourceKind,
    visible: bool,
    dirty: bool,
    checked: bool,
    icon_size: u16,
    centered: bool,
) -> Element<'static, Message> {
    let mut badges = widget::row::with_capacity(4)
        .push(kind.badge(icon_size))
        .spacing(4)
        .align_y(Alignment::Center);
    if checked {
        badges = badges.push(badge_icon(
            "object-select-symbolic",
            "Checked for a group action",
            icon_size,
        ));
    }
    if !visible {
        badges = badges.push(badge_icon("view-hidden-symbolic", "Hidden app", icon_size));
    }
    if dirty {
        badges = badges.push(badge_icon("emblem-ok-symbolic", "Unsaved changes", icon_size));
    }
    if centered {
        widget::container(badges.width(Length::Fill))
            .width(Length::Fill)
            .align_x(Horizontal::Center)
            .into()
    } else {
        badges.into()
    }
}

/// The message a tile click sends: check it in select mode, else open it.
fn tile_press(entry: &DesktopEntry, selecting: bool) -> Message {
    if selecting {
        Message::ToggleChecked(entry.key())
    } else {
        Message::Select(entry.key())
    }
}

/// The 3-column grid tile.
#[allow(clippy::too_many_arguments)]
fn grid_tile<'a>(
    entry: &'a DesktopEntry,
    selected: bool,
    kind: SourceKind,
    visible: bool,
    dirty: bool,
    checked: bool,
    selecting: bool,
) -> Element<'a, Message> {
    let space = cosmic::theme::spacing();
    let cell = widget::column::with_capacity(3)
        .push(app_icon(&entry.fields.icon, 48))
        .push(
            widget::text::caption(entry.display_name())
                .width(Length::Fill)
                .height(Length::Fixed(34.0))
                .align_x(Horizontal::Center)
                .align_y(Vertical::Top)
                .wrapping(cosmic::iced::widget::text::Wrapping::WordOrGlyph)
                .ellipsize(cosmic::iced::widget::text::Ellipsize::End(
                    cosmic::iced::advanced::text::EllipsizeHeightLimit::Lines(2),
                )),
        )
        .push(tile_badges(kind, visible, dirty, checked, 12, true))
        .spacing(4)
        .align_x(Horizontal::Center)
        .width(Length::Fill)
        .height(Length::Fixed(TILE_HEIGHT));
    let button = widget::button::custom(cell)
        .on_press(tile_press(entry, selecting))
        .selected(selected || checked)
        .padding(space.space_xs)
        .width(Length::Fixed(TILE_WIDTH))
        .height(Length::Fixed(TILE_HEIGHT + 16.0));
    widget::tooltip(
        button,
        widget::text::caption(format!("{} ({})", entry.display_name(), entry.file_name)),
        widget::tooltip::Position::Top,
    )
    .into()
}

/// The 4-column compact grid tile.
#[allow(clippy::too_many_arguments)]
fn compact_tile<'a>(
    entry: &'a DesktopEntry,
    selected: bool,
    kind: SourceKind,
    visible: bool,
    dirty: bool,
    checked: bool,
    selecting: bool,
) -> Element<'a, Message> {
    let cell = widget::column::with_capacity(3)
        .push(app_icon(&entry.fields.icon, 28))
        .push(
            widget::text::caption(entry.display_name())
                .width(Length::Fill)
                .height(Length::Fixed(16.0))
                .align_x(Horizontal::Center)
                .align_y(Vertical::Top)
                .wrapping(cosmic::iced::widget::text::Wrapping::WordOrGlyph)
                .ellipsize(cosmic::iced::widget::text::Ellipsize::End(
                    cosmic::iced::advanced::text::EllipsizeHeightLimit::Lines(1),
                )),
        )
        .push(tile_badges(kind, visible, dirty, checked, 10, true))
        .spacing(2)
        .align_x(Horizontal::Center)
        .width(Length::Fill)
        .height(Length::Fixed(COMPACT_TILE_HEIGHT));
    let button = widget::button::custom(cell)
        .on_press(tile_press(entry, selecting))
        .selected(selected || checked)
        .padding(4)
        .width(Length::Fixed(COMPACT_TILE_WIDTH))
        .height(Length::Fixed(COMPACT_ROW_HEIGHT));
    widget::tooltip(
        button,
        widget::text::caption(format!("{} ({})", entry.display_name(), entry.file_name)),
        widget::tooltip::Position::Top,
    )
    .into()
}

/// One full-width row for the list view.
#[allow(clippy::too_many_arguments)]
fn list_row<'a>(
    entry: &'a DesktopEntry,
    selected: bool,
    kind: SourceKind,
    visible: bool,
    dirty: bool,
    checked: bool,
    selecting: bool,
) -> Element<'a, Message> {
    let space = cosmic::theme::spacing();
    let row = widget::row::with_capacity(3)
        .push(app_icon(&entry.fields.icon, 24))
        .push(
            widget::text::body(entry.display_name())
                .width(Length::Fill)
                .wrapping(cosmic::iced::widget::text::Wrapping::WordOrGlyph)
                .ellipsize(cosmic::iced::widget::text::Ellipsize::End(
                    cosmic::iced::advanced::text::EllipsizeHeightLimit::Lines(1),
                )),
        )
        .push(tile_badges(kind, visible, dirty, checked, 12, false))
        .spacing(space.space_xs)
        .align_y(Alignment::Center)
        .width(Length::Fill);
    widget::button::custom(row)
        .on_press(tile_press(entry, selecting))
        .selected(selected || checked)
        .padding([6, 8])
        .width(Length::Fill)
        .height(Length::Fixed(LIST_ROW_HEIGHT))
        .into()
}

/// Work out the kind of file behind an entry.
fn source_kind(
    entry: &DesktopEntry,
    system_ids: &HashSet<&str>,
    local_ids: &HashSet<&str>,
) -> SourceKind {
    match entry.source {
        Source::System => {
            if local_ids.contains(entry.file_name.as_str()) {
                SourceKind::Overridden
            } else {
                SourceKind::System
            }
        }
        Source::Local => {
            if system_ids.contains(entry.file_name.as_str()) {
                SourceKind::Override
            } else {
                SourceKind::Local
            }
        }
    }
}

fn field_column<'a>(
    label: &'a str,
    helper: Option<&'a str>,
    input: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    let space_xxs = cosmic::theme::spacing().space_xxs;
    let mut column = widget::column::with_capacity(3)
        .push(widget::text::body(label))
        .spacing(2)
        .width(Length::Fill);

    if let Some(helper) = helper {
        column = column.push(widget::text::caption(helper).width(Length::Fill));
    }

    column
        .push(input.into())
        .spacing(space_xxs)
        .width(Length::Fill)
        .into()
}

/// Run blocking work on a worker thread and wait for it without blocking
/// the app event loop.
async fn run_blocking<T: Send + Default + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> T {
    let (sender, receiver) = cosmic::iced::futures::channel::oneshot::channel();
    std::thread::spawn(move || {
        let _ = sender.send(work());
    });
    receiver.await.unwrap_or_default()
}

/// Build a character key bind with the given modifiers.
fn char_bind(modifiers: &[menu::key_bind::Modifier], key: &str) -> menu::KeyBind {
    menu::KeyBind {
        modifiers: modifiers.to_vec(),
        key: Key::Character(key.into()),
    }
}

/// The one shortcut table. Menu labels come from the same entries, so the
/// menu text and the key handling cannot drift apart.
fn shortcuts() -> &'static [(menu::KeyBind, ShortcutAction)] {
    use ShortcutAction::{
        Activate, DuplicateApp, Escape, FocusSearch, Menu, Move, RedoLastSave, UndoLastSave,
    };
    use menu::key_bind::Modifier::{Ctrl, Shift};
    let arrow = |named: keyboard::key::Named| menu::KeyBind {
        modifiers: Vec::new(),
        key: Key::Named(named),
    };
    static TABLE: OnceLock<Vec<(menu::KeyBind, ShortcutAction)>> = OnceLock::new();
    TABLE.get_or_init(|| {
        vec![
            (char_bind(&[Ctrl], "n"), Menu(MenuAction::NewApp)),
            (char_bind(&[Ctrl], "s"), Menu(MenuAction::Save)),
            (char_bind(&[Ctrl, Shift], "s"), Menu(MenuAction::SaveAll)),
            (char_bind(&[Ctrl], "r"), Menu(MenuAction::Refresh)),
            (
                menu::KeyBind {
                    modifiers: Vec::new(),
                    key: Key::Named(keyboard::key::Named::F5),
                },
                Menu(MenuAction::Refresh),
            ),
            (char_bind(&[Ctrl, Shift], "r"), Menu(MenuAction::Revert)),
            (char_bind(&[Ctrl], "z"), UndoLastSave),
            (char_bind(&[Ctrl], "y"), RedoLastSave),
            (char_bind(&[Ctrl, Shift], "z"), RedoLastSave),
            (char_bind(&[Ctrl], "d"), DuplicateApp),
            (char_bind(&[Ctrl], "f"), FocusSearch),
            (
                menu::KeyBind {
                    modifiers: Vec::new(),
                    key: Key::Named(keyboard::key::Named::Escape),
                },
                Escape,
            ),
            (arrow(keyboard::key::Named::ArrowLeft), Move(MoveDir::Left)),
            (arrow(keyboard::key::Named::ArrowRight), Move(MoveDir::Right)),
            (arrow(keyboard::key::Named::ArrowUp), Move(MoveDir::Up)),
            (arrow(keyboard::key::Named::ArrowDown), Move(MoveDir::Down)),
            (arrow(keyboard::key::Named::Enter), Activate),
        ]
    })
}

/// The entry index to open after an arrow key. `columns` is the number
/// of tiles in a grid row. In list mode left and right do nothing.
fn move_index(
    current: Option<usize>,
    len: usize,
    columns: usize,
    list_mode: bool,
    dir: MoveDir,
) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let columns = columns.max(1);
    let Some(index) = current else {
        return Some(match dir {
            MoveDir::Up | MoveDir::Left => len - 1,
            MoveDir::Right | MoveDir::Down => 0,
        });
    };
    if index >= len {
        return None;
    }
    let target = if list_mode {
        match dir {
            MoveDir::Up => index.saturating_sub(1),
            MoveDir::Down => (index + 1).min(len - 1),
            MoveDir::Left | MoveDir::Right => index,
        }
    } else {
        let column = index % columns;
        match dir {
            MoveDir::Left => {
                if column == 0 {
                    index
                } else {
                    index - 1
                }
            }
            MoveDir::Right => {
                if column + 1 >= columns || index + 1 >= len {
                    index
                } else {
                    index + 1
                }
            }
            MoveDir::Up => index.saturating_sub(columns),
            MoveDir::Down => {
                if index + columns < len {
                    index + columns
                } else {
                    index
                }
            }
        }
    };
    // A move past the first or last row keeps the current entry.
    if dir == MoveDir::Up && index < columns && !list_mode {
        return Some(index);
    }
    Some(target)
}

/// Menu shortcut labels, built from the shortcut table.
fn build_key_binds() -> HashMap<menu::KeyBind, MenuAction> {
    shortcuts()
        .iter()
        .filter_map(|(bind, action)| match action {
            ShortcutAction::Menu(menu_action) => Some((bind.clone(), *menu_action)),
            _ => None,
        })
        .collect()
}

/// Map a key press to a shortcut. None when the key is not a shortcut.
fn shortcut_action(
    key: &Key,
    modifiers: Modifiers,
    physical_key: Option<&keyboard::key::Physical>,
) -> Option<ShortcutAction> {
    shortcuts()
        .iter()
        .find(|(bind, _)| bind.matches(modifiers, key, physical_key))
        .map(|(_, action)| *action)
}

/// Open the settings store. Fall back to on if it cannot be opened.
fn load_config() -> Option<cosmic::cosmic_config::Config> {
    cosmic::cosmic_config::Config::new(APP_ID, CONFIG_VERSION).ok()
}

/// A language code typed by the user, or None when it is not valid.
/// The code may have letters, digits, `_`, `-`, `@`, and `.`.
fn normalize_language_code(input: &str) -> Option<String> {
    let code = input.trim();
    if code.is_empty() || code.len() > 32 {
        return None;
    }
    if !code
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '@' | '.'))
    {
        return None;
    }
    Some(code.to_owned())
}

/// Window size settings for the main editor window.
pub fn window_size() -> Size {
    Size::new(1180.0, 780.0)
}

/// Keep a window size inside the allowed range. A bad value falls back
/// to the default size for that side.
fn clamp_window_size(width: f32, height: f32) -> Size {
    let default = window_size();
    let width = if width.is_finite() && width > 0.0 {
        width
    } else {
        default.width
    };
    let height = if height.is_finite() && height > 0.0 {
        height
    } else {
        default.height
    };
    Size::new(
        width.clamp(MIN_WINDOW_WIDTH, MAX_WINDOW_WIDTH),
        height.clamp(MIN_WINDOW_HEIGHT, MAX_WINDOW_HEIGHT),
    )
}

/// The window size saved from the last run, or the default size.
pub fn saved_window_size() -> Size {
    let Some(config) = load_config() else {
        return window_size();
    };
    use cosmic::cosmic_config::ConfigGet;
    let default = window_size();
    let width = config
        .get::<usize>(WINDOW_WIDTH_KEY)
        .ok()
        .map(|value| value as f32)
        .unwrap_or(default.width);
    let height = config
        .get::<usize>(WINDOW_HEIGHT_KEY)
        .ok()
        .map(|value| value as f32)
        .unwrap_or(default.height);
    clamp_window_size(width, height)
}

/// Sort entries by the chosen mode, then move hidden entries to the end
/// when grouping is on. Hidden-first sort puts hidden entries first on
/// purpose, so grouping does not move them in that case.
fn order_entries(entries: &mut [&DesktopEntry], sort_mode: SortMode, group_hidden: bool) {
    entries.sort_by(|left, right| sort_mode.compare(left, right));
    if group_hidden && sort_mode != SortMode::HiddenFirst {
        entries.sort_by_key(|entry| !entry.fields.visible());
    }
}

#[cfg(test)]
mod hidden_group_tests {
    use super::*;

    #[test]
    fn shortcuts_map_save_undo_redo_refresh() {
        let press = |key: &str, modifiers: Modifiers| {
            shortcut_action(&Key::Character(key.into()), modifiers, None)
                .map(ShortcutAction::message)
        };
        assert!(matches!(press("s", Modifiers::CTRL), Some(Message::Save)));
        assert!(matches!(
            press("s", Modifiers::CTRL | Modifiers::SHIFT),
            Some(Message::SaveAll)
        ));
        assert!(matches!(
            press("z", Modifiers::CTRL),
            Some(Message::UndoLastSave)
        ));
        assert!(matches!(
            press("y", Modifiers::CTRL),
            Some(Message::RedoLastSave)
        ));
        assert!(matches!(
            press("z", Modifiers::CTRL | Modifiers::SHIFT),
            Some(Message::RedoLastSave)
        ));
        assert!(matches!(
            press("r", Modifiers::CTRL),
            Some(Message::Refresh)
        ));
        assert!(matches!(press("n", Modifiers::CTRL), Some(Message::NewApp)));
        assert!(matches!(
            press("d", Modifiers::CTRL),
            Some(Message::DuplicateApp)
        ));
        assert!(matches!(
            press("f", Modifiers::CTRL),
            Some(Message::FocusSearch)
        ));
        assert!(press("s", Modifiers::empty()).is_none());
        assert!(matches!(
            shortcut_action(
                &Key::Named(keyboard::key::Named::Escape),
                Modifiers::empty(),
                None
            )
            .map(ShortcutAction::message),
            Some(Message::Escape)
        ));
    }

    #[test]
    fn arrow_keys_move_through_grid_and_list() {
        // Grid with 3 columns and 7 entries.
        assert_eq!(move_index(None, 7, 3, false, MoveDir::Down), Some(0));
        assert_eq!(move_index(None, 7, 3, false, MoveDir::Up), Some(6));
        assert_eq!(move_index(Some(0), 7, 3, false, MoveDir::Right), Some(1));
        assert_eq!(move_index(Some(1), 7, 3, false, MoveDir::Down), Some(4));
        assert_eq!(move_index(Some(4), 7, 3, false, MoveDir::Down), Some(4));
        assert_eq!(move_index(Some(1), 7, 3, false, MoveDir::Up), Some(1));
        assert_eq!(move_index(Some(2), 7, 3, false, MoveDir::Right), Some(2));
        assert_eq!(move_index(Some(0), 7, 3, false, MoveDir::Left), Some(0));
        assert_eq!(move_index(Some(6), 7, 3, false, MoveDir::Down), Some(6));
        // List mode: up and down move one row. Left and right do nothing.
        assert_eq!(move_index(Some(1), 7, 1, true, MoveDir::Down), Some(2));
        assert_eq!(move_index(Some(1), 7, 1, true, MoveDir::Up), Some(0));
        assert_eq!(move_index(Some(1), 7, 1, true, MoveDir::Right), Some(1));
        assert_eq!(move_index(Some(0), 1, 1, true, MoveDir::Up), Some(0));
        assert_eq!(move_index(None, 0, 3, false, MoveDir::Down), None);
        let down = shortcut_action(
            &Key::Named(keyboard::key::Named::ArrowDown),
            Modifiers::empty(),
            None,
        )
        .map(ShortcutAction::message);
        assert!(matches!(down, Some(Message::MoveSelection(MoveDir::Down))));
        let enter = shortcut_action(
            &Key::Named(keyboard::key::Named::Enter),
            Modifiers::empty(),
            None,
        )
        .map(ShortcutAction::message);
        assert!(matches!(enter, Some(Message::ActivateSelected)));
    }

    #[test]
    fn menu_labels_and_key_handling_share_one_table() {
        fn modifiers_of(bind: &menu::KeyBind) -> Modifiers {
            let mut modifiers = Modifiers::empty();
            for modifier in &bind.modifiers {
                match modifier {
                    menu::key_bind::Modifier::Ctrl => modifiers |= Modifiers::CTRL,
                    menu::key_bind::Modifier::Shift => modifiers |= Modifiers::SHIFT,
                    _ => {}
                }
            }
            modifiers
        }
        let menu_from_table: HashMap<_, _> = shortcuts()
            .iter()
            .filter_map(|(bind, action)| match action {
                ShortcutAction::Menu(menu_action) => Some((bind.clone(), *menu_action)),
                _ => None,
            })
            .collect();
        assert_eq!(build_key_binds(), menu_from_table);
        for (index, (bind, action)) in shortcuts().iter().enumerate() {
            assert_eq!(
                shortcut_action(&bind.key, modifiers_of(bind), None),
                Some(*action)
            );
            for (other, _) in shortcuts().iter().skip(index + 1) {
                assert_ne!(bind, other, "two shortcuts use the same keys");
            }
        }
    }

    #[test]
    fn browser_themes_select_current_icon_theme() {
        let mut icons = std::collections::BTreeMap::new();
        icons.insert("firefox".to_owned(), PathBuf::from("/x/firefox.png"));
        let themes = vec![ThemeIcons {
            theme: "first".to_owned(),
            icons: std::collections::BTreeMap::new(),
        }, ThemeIcons {
            theme: "second".to_owned(),
            icons,
        }];
        let mut browser = IconBrowser {
            target: IconTarget::Main,
            themes: Rc::new(Vec::new()),
            theme_names: Vec::new(),
            theme_index: 0,
            query: String::new(),
            current: "firefox".to_owned(),
            hovered: None,
            loading: true,
            limit: ICON_PAGE,
        };
        apply_browser_themes(&mut browser, Rc::new(themes));
        assert!(!browser.loading);
        assert_eq!(browser.theme_index, 1);
        assert_eq!(browser.theme_names, vec!["first", "second"]);
    }

    #[test]
    fn hidden_apps_move_after_visible_apps() {
        let visible_entry = test_entry("visible.desktop", false);
        let hidden_entry = test_entry("hidden.desktop", true);
        let mut entries = vec![&hidden_entry, &visible_entry];
        order_entries(&mut entries, SortMode::NameAsc, true);
        assert_eq!(entries[0].fields.visible(), true);
        assert_eq!(entries[1].fields.visible(), false);
    }

    #[test]
    fn hidden_apps_stay_in_place_when_option_is_off() {
        let hidden_entry = test_entry("hidden.desktop", true);
        let visible_entry = test_entry("visible.desktop", false);
        let mut entries = vec![&hidden_entry, &visible_entry];
        order_entries(&mut entries, SortMode::NameAsc, false);
        assert_eq!(entries[0].file_name, "hidden.desktop");
        assert_eq!(entries[1].file_name, "visible.desktop");
    }

    #[test]
    fn sort_modes_order_entries() {
        let mut alpha = test_entry("alpha.desktop", false);
        alpha.fields.name = "Alpha".into();
        let mut beta = test_entry("beta.desktop", false);
        beta.fields.name = "Beta".into();
        let mut entries = vec![&beta, &alpha];
        order_entries(&mut entries, SortMode::NameAsc, false);
        assert_eq!(entries[0].file_name, "alpha.desktop");
        order_entries(&mut entries, SortMode::NameDesc, false);
        assert_eq!(entries[0].file_name, "beta.desktop");
        order_entries(&mut entries, SortMode::FileNameAsc, false);
        assert_eq!(entries[0].file_name, "alpha.desktop");
    }

    #[test]
    fn hidden_choice_defaults_true_and_round_trips() {
        use cosmic::cosmic_config::{Config, ConfigGet, ConfigSet};
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "nebula-config-test-{}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let config = Config::with_custom_path(APP_ID, CONFIG_VERSION, root.clone()).unwrap();

        // First run: no saved value, so the choice is on.
        let missing = config.get::<bool>(GROUP_HIDDEN_KEY);
        assert!(missing.is_err());
        assert!(missing.unwrap_or(true));

        config.set(GROUP_HIDDEN_KEY, false).unwrap();
        let saved = Config::with_custom_path(APP_ID, CONFIG_VERSION, root.clone())
            .unwrap()
            .get::<bool>(GROUP_HIDDEN_KEY)
            .unwrap();
        assert!(!saved);

        config.set(GROUP_HIDDEN_KEY, true).unwrap();
        let saved = Config::with_custom_path(APP_ID, CONFIG_VERSION, root.clone())
            .unwrap()
            .get::<bool>(GROUP_HIDDEN_KEY)
            .unwrap();
        assert!(saved);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn hide_hidden_choice_defaults_false_and_round_trips() {
        use cosmic::cosmic_config::{Config, ConfigGet, ConfigSet};
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "nebula-hide-hidden-test-{}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let config = Config::with_custom_path(APP_ID, CONFIG_VERSION, root.clone()).unwrap();

        let missing = config.get::<bool>(HIDE_HIDDEN_KEY);
        assert!(missing.is_err());
        assert!(!missing.unwrap_or(false));

        config.set(HIDE_HIDDEN_KEY, true).unwrap();
        let saved = Config::with_custom_path(APP_ID, CONFIG_VERSION, root.clone())
            .unwrap()
            .get::<bool>(HIDE_HIDDEN_KEY)
            .unwrap();
        assert!(saved);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn sort_choice_defaults_and_round_trips() {
        use cosmic::cosmic_config::{Config, ConfigGet, ConfigSet};
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("nebula-sort-test-{}-{unique}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let config = Config::with_custom_path(APP_ID, CONFIG_VERSION, root.clone()).unwrap();

        // First run: no saved value, so the default is Name (A-Z).
        let missing = config.get::<usize>(SORT_MODE_KEY);
        assert!(missing.is_err());
        let default = missing
            .map(SortMode::from_index)
            .unwrap_or(SortMode::NameAsc);
        assert_eq!(default, SortMode::NameAsc);

        for mode in SortMode::ALL {
            config.set(SORT_MODE_KEY, mode.index()).unwrap();
            let saved = Config::with_custom_path(APP_ID, CONFIG_VERSION, root.clone())
                .unwrap()
                .get::<usize>(SORT_MODE_KEY)
                .unwrap();
            assert_eq!(SortMode::from_index(saved), mode);
        }
        // An unknown saved index falls back to the default.
        assert_eq!(SortMode::from_index(usize::MAX), SortMode::NameAsc);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn view_choice_defaults_to_grid_and_round_trips() {
        use cosmic::cosmic_config::{Config, ConfigGet, ConfigSet};
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("nebula-view-test-{}-{unique}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let config = Config::with_custom_path(APP_ID, CONFIG_VERSION, root.clone()).unwrap();

        let missing = config.get::<usize>(VIEW_MODE_KEY);
        assert!(missing.is_err());
        let default = missing
            .map(ViewMode::from_index)
            .unwrap_or(ViewMode::Grid);
        assert_eq!(default, ViewMode::Grid);

        for mode in ViewMode::ALL {
            config.set(VIEW_MODE_KEY, mode.index()).unwrap();
            let saved = Config::with_custom_path(APP_ID, CONFIG_VERSION, root.clone())
                .unwrap()
                .get::<usize>(VIEW_MODE_KEY)
                .unwrap();
            assert_eq!(ViewMode::from_index(saved), mode);
        }
        assert_eq!(ViewMode::from_index(usize::MAX), ViewMode::Grid);
        assert_eq!(ViewMode::List.columns(), 1);
        assert_eq!(ViewMode::Compact.columns(), 4);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn saved_window_sizes_stay_in_range() {
        assert_eq!(clamp_window_size(1400.0, 900.0), Size::new(1400.0, 900.0));
        assert_eq!(clamp_window_size(200.0, 100.0), Size::new(860.0, 600.0));
        assert_eq!(
            clamp_window_size(99999.0, 99999.0),
            Size::new(7680.0, 4320.0)
        );
        assert_eq!(
            clamp_window_size(f32::NAN, f32::INFINITY),
            window_size()
        );
    }

    #[test]
    fn language_codes_accept_simple_codes_only() {
        assert_eq!(normalize_language_code(" de "), Some("de".to_owned()));
        assert_eq!(normalize_language_code("pt_BR"), Some("pt_BR".to_owned()));
        assert_eq!(normalize_language_code("sr@latin"), Some("sr@latin".to_owned()));
        assert_eq!(normalize_language_code(""), None);
        assert_eq!(normalize_language_code("de]"), None);
        assert_eq!(normalize_language_code("de fr"), None);
        assert_eq!(normalize_language_code(&"a".repeat(33)), None);
    }

    #[test]
    fn undo_history_writes_old_bytes_and_removes_new_files() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "nebula-history-test-{}-{unique}",
            std::process::id()
        ));
        fs::create_dir_all(&root).unwrap();
        let path = root.join("app.desktop");
        fs::write(&path, b"old").unwrap();
        AppModel::write_history_bytes(&path, &Some(b"older".to_vec())).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"older");
        AppModel::write_history_bytes(&path, &None).unwrap();
        assert!(!path.exists());
        // Removing a missing file is not an error.
        AppModel::write_history_bytes(&path, &None).unwrap();
        // The undo stack keeps at most MAX_UNDO_STEPS records.
        let mut stack: Vec<SaveHistory> = Vec::new();
        for _ in 0..MAX_UNDO_STEPS + 5 {
            stack.push(SaveHistory {
                path: path.clone(),
                key: EntryKey {
                    source: Source::Local,
                    file_name: "app.desktop".into(),
                },
                before: None,
            });
            if stack.len() > MAX_UNDO_STEPS {
                stack.remove(0);
            }
        }
        assert_eq!(stack.len(), MAX_UNDO_STEPS);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn icon_preview_choice_uses_hover_then_current_then_first_match() {
        use std::collections::BTreeMap;
        let mut icons = BTreeMap::new();
        icons.insert("alpha".to_owned(), PathBuf::from("/icons/alpha.png"));
        icons.insert("beta".to_owned(), PathBuf::from("/icons/beta.png"));
        icons.insert("gamma".to_owned(), PathBuf::from("/icons/gamma.png"));
        let theme = ThemeIcons {
            theme: "test".to_owned(),
            icons,
        };
        let make_browser = |current: &str, hovered: Option<&str>, query: &str| IconBrowser {
            target: IconTarget::Main,
            themes: Rc::new(vec![theme.clone()]),
            theme_names: vec![theme.theme.clone()],
            theme_index: 0,
            query: query.to_owned(),
            current: current.to_owned(),
            hovered: hovered.map(ToOwned::to_owned),
            loading: false,
            limit: ICON_PAGE,
        };
        // Nothing hovered: the opening icon wins.
        assert_eq!(
            browser_preview_name(&make_browser("beta", None, "")).as_deref(),
            Some("beta")
        );
        // Hover wins over the opening icon.
        assert_eq!(
            browser_preview_name(&make_browser("beta", Some("gamma"), "")).as_deref(),
            Some("gamma")
        );
        // A hover that the search hides is skipped.
        assert_eq!(
            browser_preview_name(&make_browser("beta", Some("gamma"), "beta")).as_deref(),
            Some("beta")
        );
        // No hover and an opening icon outside the search: first match wins.
        assert_eq!(
            browser_preview_name(&make_browser("gamma", None, "bet")).as_deref(),
            Some("beta")
        );
        // No match at all: no preview name.
        assert_eq!(
            browser_preview_name(&make_browser("beta", Some("beta"), "zzz")),
            None
        );
        // A typed value is split into path and name errors.
        assert_eq!(icon_preview_status("", false), IconPreviewStatus::Empty);
        assert_eq!(icon_preview_status("beta", true), IconPreviewStatus::Found);
        assert_eq!(
            icon_preview_status("/no/such.png", false),
            IconPreviewStatus::MissingPath
        );
        assert_eq!(
            icon_preview_status("file:///no/such.png", false),
            IconPreviewStatus::MissingPath
        );
        assert_eq!(
            icon_preview_status("no-such-icon", false),
            IconPreviewStatus::MissingName
        );
        // The file preview uses hover, then the opening file.
        let files = IconFiles {
            target: IconTarget::Main,
            dir: PathBuf::from("/icons"),
            current: "/icons/beta.png".to_owned(),
            hovered: None,
        };
        let images = vec![
            PathBuf::from("/icons/alpha.png"),
            PathBuf::from("/icons/beta.png"),
        ];
        assert_eq!(
            files_preview_path(&files, &images),
            Some(PathBuf::from("/icons/beta.png"))
        );
        let mut hovered = files.clone();
        hovered.hovered = Some(PathBuf::from("/icons/alpha.png"));
        assert_eq!(
            files_preview_path(&hovered, &images),
            Some(PathBuf::from("/icons/alpha.png"))
        );
        let mut stale = files;
        stale.current = "/icons/gone.png".to_owned();
        assert_eq!(files_preview_path(&stale, &images), None);
    }

    #[test]
    fn blank_new_entry_is_not_dirty_until_edited() {
        let key = EntryKey {
            source: Source::Local,
            file_name: "new-app.desktop".into(),
        };
        let mut form = Form::new_local(key, PathBuf::from("new-app.desktop"));
        assert!(!form.dirty());
        form.set_field(Field::Name, "My App".into());
        assert!(form.dirty());
    }

    fn test_entry(file_name: &str, hidden: bool) -> DesktopEntry {
        let mut fields = EntryFields::default();
        fields.set_visible(!hidden);
        DesktopEntry {
            source: Source::System,
            file_name: file_name.to_owned(),
            path: PathBuf::from(file_name),
            fields,
        }
    }
}
