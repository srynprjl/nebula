# Run `just` to list all commands.
default:
    @just --list

# Build the app (test build, fast to compile)
build:
    cargo build

# Build an optimized app (release)
optimized:
    cargo build --release

# Install the optimized binary, desktop entry, and icon (run as user)
install: optimized
    install -Dm755 target/release/app-menu-editor "$HOME/.local/bin/app-menu-editor"
    install -Dm644 resources/dev.sysnefo.AppMenuEditor.desktop "$HOME/.local/share/applications/dev.sysnefo.AppMenuEditor.desktop"
    install -Dm644 resources/dev.sysnefo.AppMenuEditor.svg "$HOME/.local/share/icons/hicolor/scalable/apps/dev.sysnefo.AppMenuEditor.svg"
    @echo "Installed. App Menu Editor should now show in your application menu."

# Run the app (test build)
run:
    cargo run

# Run the app (optimized build)
run-optimized:
    cargo run --release

# Run all tests
test:
    cargo test

# Check the code without building it
check:
    cargo check --all-targets

# Remove all build files
clean:
    cargo clean
