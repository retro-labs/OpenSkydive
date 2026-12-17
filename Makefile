# SPDX-License-Identifier: GPL-3.0-only

APP := target/release/bundle/macos/OpenSkydive.app
SCRIPTS := Integrations/*.mjs Integrations/dsh/*.mjs Tests/Integration/*.mjs Tests/Integration/fixtures/*.mjs app/ui/*.js

.PHONY: build run test test-live eval-desktop eval-model dsh-web mcp-config format lint app check

build:
	cargo build -p openskydive

run: app
	open "$(APP)"

test:
	cargo test --workspace
	node --test Tests/Integration/*.test.mjs

test-live:
	node Tests/Integration/dsh-live.mjs

eval-desktop:
	node Tests/Integration/evaluate.mjs

eval-model:
	node Tests/Integration/evaluate.mjs --model

dsh-web:
	@node Integrations/config.mjs dsh

mcp-config:
	@node Integrations/config.mjs mcp

format:
	cargo fmt --all

lint:
	cargo fmt --all --check
	cargo clippy --workspace --all-targets -- -D warnings
	@for file in $(SCRIPTS); do node --check "$$file" || exit 1; done

# Needs the Tauri CLI: cargo install tauri-cli --version "^2" --locked
app:
	cd app && cargo tauri build --bundles app
	codesign --verify --strict "$(APP)"

check: lint test app
