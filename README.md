<p align="center">
  <img src="docs/icons/app-128.png" width="112" height="112" alt="Nebula icon">
</p>

<h1 align="center">Nebula</h1>

<p align="center">
  A fast desktop-entry editor for Linux.
</p>

<p align="center">
  <img alt="Rust" src="https://img.shields.io/badge/Rust-2024-dea584?logo=rust&logoColor=white">
  <img alt="Toolkit" src="https://img.shields.io/badge/libcosmic-native-5294e2">
  <img alt="License" src="https://img.shields.io/badge/license-MIT-green">
  <img alt="Platform" src="https://img.shields.io/badge/platform-Linux-lightgrey?logo=linux&logoColor=white">
</p>

<p align="center">
  <img src="docs/screenshot.png" width="860" alt="Nebula window">
</p>

## What it does

Nebula helps you fix and tune application menu entries without editing text files by hand.

It reads entries from both system and user application folders:

- `/usr/share/applications`
- `~/.local/share/applications`

You can search entries, open one entry, change its fields, and save your changes.

## Features

- **Grid and list views** — Change the app list in **Settings → Application view**. **Grid** shows 3 columns of large tiles with a bigger icon and centered badges. **Compact grid** fits 4 columns of small tiles. **List** shows one app on each line with its icon, name, and badges. The choice is saved between launches.
- **Fast search** — Find entries by name, ID, command, icon, categories, or keywords.
- **System and local views** — See system files, local files, and local overrides clearly. The editor header shows the file path, and its copy button puts the path on the clipboard.
- **Settings tab** — Open **Settings** in the side bar. **Hidden apps last** moves hidden apps to the end of the list. **Hide hidden apps** removes hidden apps from the list until you turn it off. **Sort applications** picks the list order. All choices are saved between launches. **About** is in the top bar.
- **Safe saving** — Local files are saved atomically. Read-only system files become local overrides. Before each save, the file being replaced is copied to a `<name>.nebula-backup` file beside it. **Undo last save** in the editor footer puts back the file from a save, and you can press it again to step back up to 20 saves. **Redo last save** moves forward again. The `.nebula-backup` file stays as extra safety.
- **Group actions** — Click **Select** in the side bar, then click apps to check them. **Hide** and **Show** change all checked apps in one step. **Delete local** removes the checked local files after you confirm. It does not touch system files. Click **Done** or press Escape to stop selecting.
- **Duplicate an app** — **Duplicate app** in the editor footer makes an unsaved local copy named “(copy)”. Click **Save** to write it as its own menu entry.
- **Entry check** — The editor looks at the open entry for problems: an empty Name or Command, a Command or Test command program that is not found, an icon that is not found, and an action with no command. Problems show above the form. The check does not block a save.
- **Actions list check** — The editor warns when the `Actions` list and the `[Desktop Action]` groups do not match (a listed name with no group, or a group not in the list), and it will not save until they match. **Add action group** creates a new group and adds it to the list. **Remove this action group** deletes a group and its list name.
- **Localized names and comments** — The **Localized names and comments** section shows keys such as `Name[de]`, `GenericName[de]`, and `Comment[de]`. Change a value, remove a row, or type a language code and click **Add language** to create new rows. An empty value removes its line on save. Unknown keys and other localized keys stay in the file.
- **Preserved file content** — Comments, localized names that you do not edit, and unknown keys stay in the file.
- **Icon support** — Theme icons and image paths work. PNG, JPEG, GIF, WebP, TIFF, BMP, ICO, and SVG files are supported. **Browse** opens an icon browser for theme icons. **Choose file** opens a file chooser for PNG and other image files.
- **Icon preview** — A preview under each Icon field shows the picture for the typed name or path, with a short message if it was not found. **Browse** and **Choose file** each show a large preview of the icon or file under the mouse, with its name and theme or folder path. The icon browser reads icon themes in the background and shows icons in pages, so it opens without a delay.
- **Keyboard shortcuts** — Use Ctrl+S to save, Ctrl+Z to undo the last save, Ctrl+Y to redo it, Ctrl+R to refresh the list, and other shortcuts without a mouse. The arrow keys move through the app list and open the entry under them. In Select mode, Enter checks the open app.
- **Native look** — The app uses libcosmic, so it follows your desktop theme and accent colors. Nebula opens at the window size from the last run. Sizes outside the allowed range are kept inside it.
- **Fast startup** — The window opens at once, then reads application files on worker threads. The sidebar draws only the rows on screen, so a long list does not load every icon. Sorting and search compare text without building new strings on each redraw, and file text is read only for the entry you open.

## Edit fields

You can change:

- Name
- Generic name
- Comment
- Icon (type a name, Browse theme icons, or Choose file; a preview shows the picture and says if it was not found)
- Spec version
- Categories
- Keywords
- MIME types
- Actions (list, plus Name, Command, and Icon for each [Desktop Action] group; groups can be added and removed)
- Only show in / Not show in
- Command
- Test command (TryExec)
- Working directory
- Hide app (NoDisplay)
- Run in terminal
- Start with D-Bus
- Startup warning
- Window class (StartupWMClass)

The editor follows the freedesktop.org Desktop Entry Specification 1.1 (https://specifications.freedesktop.org/desktop-entry/1.1/). It keeps `Type=Application`, so it does not edit Link or Directory entries.

You can also delete a local file. The app asks you to confirm before it deletes a local file.

## Keyboard shortcuts

| Keys | Action |
| --- | --- |
| Ctrl+N | New application |
| Ctrl+S | Save changes |
| Ctrl+Shift+S | Save all changes |
| Ctrl+Z | Undo last save |
| Ctrl+Y or Ctrl+Shift+Z | Redo last save |
| Ctrl+R or F5 | Refresh the application list |
| Ctrl+Shift+R | Revert changes in the open entry |
| Ctrl+D | Duplicate app |
| Ctrl+F | Focus the search field |
| Arrow keys | Move through the app list and open the entry |
| Enter | Check the open app in Select mode |
| Escape | Close a picker, leave Select mode, or cancel a prompt |

## Install and run

You need Rust and [just](https://github.com/casey/just). Then run:

```bash
git clone https://github.com/srynprjl/nebula.git
cd nebula
just install
```

`just install` builds the optimized app and installs three files:

- the binary to `~/.local/bin/nebula`
- the desktop entry to `~/.local/share/applications/`
- the icon to `~/.local/share/icons/hicolor/scalable/apps/`

Nebula will then show in your application menu.

To run the app without installing:

```bash
just run
```

For a release build:

```bash
just optimized
./target/release/nebula
```

## Desktop file

A sample desktop file is in `resources/`.

```bash
install -Dm644 resources/dev.sysnefo.Nebula.desktop \
  ~/.local/share/applications/dev.sysnefo.Nebula.desktop
install -Dm644 resources/dev.sysnefo.Nebula.svg \
  ~/.local/share/icons/hicolor/scalable/apps/dev.sysnefo.Nebula.svg
```

## How saving works

| Entry type | Save result |
| --- | --- |
| Local file | Saves to `~/.local/share/applications` |
| Writable system file | Saves the system file in place |
| Read-only system file | Creates a local override |
| Local override | Saves the local file |

A local file with the same file name takes precedence over a system file.

After a save or delete, Nebula runs `update-desktop-database` on the folder so menus see the change at once. If the tool is not installed, the status line says so. The file is still saved.

## Development

```bash
cargo check --all-targets
cargo test
cargo run
```

For tests with safe test folders:

```bash
NEBULA_SYSTEM_DIR=/tmp/apps-system \
NEBULA_USER_DIR=/tmp/apps-user \
cargo run
```

## Project layout

```text
src/
  app.rs      interface and editor logic
  desktop.rs  Desktop-entry reading, writing, and tests
  main.rs     App startup
resources/    Desktop file and app icon
docs/icons/   README icon files
```

## License

MIT. See `Cargo.toml` for package metadata.
