# Development: run `just dev-frontend` and `just dev-server` in two terminals.

default: install

# Build the WASM frontend (release) into crates/frontend/dist
build-frontend:
    cd crates/frontend && trunk build --release

# Install the client into ~/.cargo/bin
install:
    cargo install --locked --path crates/nomd

# Build the client
build:
    cargo build --release

# Build everything and run the server from the checkout (config: ./nomd.toml)
serve:
    cargo run --release --features server -- serve

# Serve and reload the frontend, proxying API requests to the debug server
dev-frontend:
    cd crates/frontend && trunk serve

# Run the server, restarting on change
dev-server:
    cargo watch -w crates -i crates/frontend -x 'run --features server -- serve'

test:
    cargo all-features test --locked

check:
    cargo clippy --workspace --all-targets --all-features
    cd crates/frontend && cargo clippy --target wasm32-unknown-unknown
