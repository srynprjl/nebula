# Run `just` to list all commands.
default:
    @just --list

# Build the app (test build, fast to compile)
build:
    cargo build

# Build an optimized app (release)
optimized:
    cargo build --release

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
