# openbr-rs: face recognition as a local service (openbrd), with a command
# line client (openbr), an MCP server for agents (openbr-mcp) and a desktop
# app (apps/desktop).
#
# Every target has a `## description` and `##@` lines start a section.
# Run `make` or `make help` to list them.

CARGO   ?= cargo
NAME    := openbr-rs
VERSION := $(shell sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
MSRV    := $(shell sed -n 's/^rust-version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
ASSETS  := target/assets
BIN     := target/release
# Real-model tests and the benchmark read the models from here.
OPENBR_MODELS ?= /var/lib/openbr/models
LFW_DIR ?= $(HOME)/datasets/lfw
# A scratch socket and state directory for `make run`.
RUN_DIR ?= target/run
DESKTOP := apps/desktop

.DEFAULT_GOAL := help
.PHONY: help build install test e2e-models fmt fmt-check lint deny msrv check doc man \
        openapi bench run assets deb desktop desktop-deb desktop-check desktop-deny clean

##@ Help

help: ## Show this help
	@awk 'BEGIN {FS = ":.*##"; printf "$(NAME) $(VERSION)\nUsage: make \033[36m<target>\033[0m\n"} \
		/^[a-zA-Z0-9_-]+:.*?##/ { printf "  \033[36m%-14s\033[0m %s\n", $$1, $$2 } \
		/^##@/ { printf "\n\033[1m%s\033[0m\n", substr($$0, 5) }' $(MAKEFILE_LIST)

##@ Build

build: ## Release binaries: openbrd, openbr, openbr-mcp
	$(CARGO) build --release --locked --workspace

install: ## Install the binaries into ~/.cargo/bin
	$(CARGO) install --locked --path crates/openbrd
	$(CARGO) install --locked --path crates/openbr
	$(CARGO) install --locked --path crates/openbr-mcp

run: build ## Run openbrd as yourself on $(RUN_DIR)/openbr.sock
	mkdir -p $(RUN_DIR)
	@echo "export OPENBR_SOCKET=$(CURDIR)/$(RUN_DIR)/openbr.sock"
	$(BIN)/openbrd --config /dev/null --socket $(RUN_DIR)/openbr.sock \
		--state-dir $(RUN_DIR)/state --models-dir $(OPENBR_MODELS)

##@ Test

test: ## Unit, integration, CLI and MCP tests (stub engine, no network, no models)
	$(CARGO) test --locked --workspace

e2e-models: ## Tests with the real models (OPENBR_MODELS, OPENBR_TEST_IMAGES)
	OPENBR_MODELS=$(OPENBR_MODELS) $(CARGO) test --locked --release -p openbr-core --test models -- --nocapture

bench: ## LFW verification benchmark (LFW_DIR, OPENBR_MODELS); local only
	$(CARGO) build --release --locked -p openbr-core --example lfw
	LFW_DIR=$(LFW_DIR) OPENBR_MODELS=$(OPENBR_MODELS) target/release/examples/lfw

##@ Quality

fmt: ## Format the code
	$(CARGO) fmt --all

fmt-check: ## Check the formatting without changing anything
	$(CARGO) fmt --all -- --check

lint: ## Clippy, warnings are errors
	$(CARGO) clippy --workspace --all-targets --locked -- -D warnings
	$(CARGO) clippy -p openbr-core -p openbrd --all-targets --locked --no-default-features -- -D warnings

deny: ## Advisories, licenses and sources (needs cargo-deny)
	$(CARGO) deny check

msrv: ## Build on the minimum supported Rust (rust-version in Cargo.toml)
	$(CARGO) +$(MSRV) check --workspace --all-targets --locked

check: fmt-check lint test doc ## Everything the release workflow checks

##@ Documentation

doc: ## Rust API docs (target/doc), warnings are errors
	RUSTDOCFLAGS="-D warnings" $(CARGO) doc --no-deps --locked --workspace

man: assets ## Check the man pages render without groff warnings
	@for p in openbr.1 openbr-mcp.1 openbrd.8; do \
		out=$$(groff -man -Tutf8 -ww -z $(ASSETS)/$$p 2>&1); \
		if [ -n "$$out" ]; then echo "$$p: $$out"; exit 1; fi; \
	done; echo "man pages ok"

openapi: ## Show the OpenAPI document the daemon serves at /v1/openapi.json
	@cat crates/openbrd/openapi.json

##@ Package

assets: build ## Man pages and shell completions
	mkdir -p $(ASSETS)
	$(BIN)/openbr --man > $(ASSETS)/openbr.1
	$(BIN)/openbr-mcp --man > $(ASSETS)/openbr-mcp.1
	$(BIN)/openbrd --man > $(ASSETS)/openbrd.8
	$(BIN)/openbr --completions bash > $(ASSETS)/openbr.bash
	$(BIN)/openbr --completions zsh > $(ASSETS)/_openbr
	$(BIN)/openbr --completions fish > $(ASSETS)/openbr.fish

deb: assets ## Debian package with the units, config, man pages and completions (needs cargo-deb)
	$(CARGO) deb --no-build --locked -p openbrd
	@ls target/debian/*.deb

##@ Desktop app

desktop: ## Desktop app bundles: .deb and AppImage (needs npm and tauri-cli)
	cd $(DESKTOP) && npm ci && cargo tauri build

desktop-deb: ## Desktop app .deb only
	cd $(DESKTOP) && npm ci && cargo tauri build --bundles deb

desktop-check: ## Desktop app: svelte-check, vitest, fmt, clippy and tests
	cd $(DESKTOP) && npm ci && npm run check && npm test
	cd $(DESKTOP)/src-tauri && $(CARGO) fmt --check && \
		$(CARGO) clippy --all-targets --locked -- -D warnings && $(CARGO) test --locked

desktop-deny: ## Desktop app: cargo-deny on its crates, licenses of its npm packages
	$(CARGO) deny --manifest-path $(DESKTOP)/src-tauri/Cargo.toml --config deny.toml check
	cd $(DESKTOP) && npx --yes license-checker --production --summary

##@ Cleanup

clean: ## Remove build output
	$(CARGO) clean
