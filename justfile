# Development: run `just dev-frontend` and `just dev-server` in two terminals.

default: install

# Build the WASM frontend (release) into crates/frontend/dist
build-frontend:
    cd crates/frontend && trunk build --release

# Install nomd (with the web UI embedded) into ~/.cargo/bin
install: build-frontend
    cargo install --locked --path crates/nomd

# Build the single nomd binary with the frontend embedded
build: build-frontend
    cargo build --release -p nomd

# Build everything and run the server from the checkout (config: ./nomd.toml)
serve: build-frontend
    cargo run --release -p nomd -- serve

# Rebuild frontend on change (output is picked up by the debug server from disk)
dev-frontend:
    cd crates/frontend && trunk watch

# Run the server, restarting on change
dev-server:
    cargo watch -w crates -i crates/frontend -x 'run -p nomd -- serve'

test:
    cargo test --workspace

check:
    cargo clippy --workspace --all-targets
    cd crates/frontend && cargo clippy --target wasm32-unknown-unknown
