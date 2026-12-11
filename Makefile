.PHONY: run run-pdf-generator build check css css-watch db-create db-migrate db-seed db-setup db-drop db-reset

TAILWINDCSS_VERSION := 4.3.5
TAILWINDCSS := bin/tailwindcss
TAILWINDCSS_OS := $(shell uname -s | tr '[:upper:]' '[:lower:]' | sed 's/darwin/macos/')
TAILWINDCSS_ARCH := $(shell uname -m | sed -e 's/x86_64/x64/' -e 's/amd64/x64/' -e 's/aarch64/arm64/')
TAILWINDCSS_PLATFORM := $(TAILWINDCSS_OS)-$(TAILWINDCSS_ARCH)
TAILWINDCSS_URL := https://github.com/tailwindlabs/tailwindcss/releases/download/v$(TAILWINDCSS_VERSION)/tailwindcss-$(TAILWINDCSS_PLATFORM)

run:
	cargo run --bin server

run-pdf-generator:
	cargo run --bin pdf-generator

build:
	cargo build --release
	mkdir -p bin
	cp target/release/server target/release/database target/release/pdf-generator bin/

check:
	cargo fmt --check
	cargo clippy --all-targets -- -D warnings

$(TAILWINDCSS):
	mkdir -p bin
	curl -fsSL "$(TAILWINDCSS_URL)" -o "$@.download"
	chmod +x "$@.download"
	mv "$@.download" "$@"

css: $(TAILWINDCSS)
	$(TAILWINDCSS) -i ./web/static/input.css -o ./web/static/style.css --minify

css-watch: $(TAILWINDCSS)
	$(TAILWINDCSS) -i ./web/static/input.css -o ./web/static/style.css --watch

db-create:
	cargo run --bin database -- create

db-migrate:
	cargo run --bin database -- migrate

db-seed:
	cargo run --bin database -- seed

db-setup:
	cargo run --bin database -- setup

db-drop:
	cargo run --bin database -- drop

db-reset:
	cargo run --bin database -- reset
