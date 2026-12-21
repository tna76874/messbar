# Messbar – einfach `make` eingeben, dann wird erklärt, was es gibt.

SHELL       := /bin/bash
.SHELLFLAGS := -eu -o pipefail -c
.DEFAULT_GOAL := help
MAKEFLAGS   += --no-print-directory

PORT    ?= 8080
LISTEN  ?= 127.0.0.1:$(PORT)
VERSION ?= $(shell git describe --tags --always 2>/dev/null || echo dev)
ANDROID_ABIS ?= arm64-v8a armeabi-v7a x86_64

TARGET_DIR := $(or $(CARGO_TARGET_DIR),target)
BIN        := $(TARGET_DIR)/release/messbar
WASM_OUT   := web/src/wasm/messbar_wasm.js
WEB_STAMP  := web/dist/index.html

RUST_SRC := Cargo.toml $(shell find crates -name '*.rs' -o -name Cargo.toml 2>/dev/null)
WEB_SRC  := web/package.json web/index.html web/vite.config.ts $(shell find web/src web/public -type f -not -path 'web/src/wasm/*' 2>/dev/null)

ifneq ($(shell test -t 1 && echo y),)
B := \033[1m
G := \033[32m
Y := \033[33m
R := \033[31m
N := \033[0m
endif

define need
	@command -v $(1) >/dev/null 2>&1 || { printf "$(R)Fehler:$(N) '$(1)' fehlt. $(2)\n" >&2; exit 1; }
endef

.PHONY: help
help: ## Diese Übersicht
	@printf "$(B)Messbar$(N) – offene Messwerterfassung für den Unterricht\n\n"
	@printf "$(B)Schnellstart:$(N)  make run    dann öffnet sich http://localhost:$(PORT)\n"
	@printf "              make demo   ohne Messgerät ausprobieren\n\n"
	@awk 'BEGIN{FS=":.*## "} /^[a-z][a-z-]*:.*## /{printf "  $(G)make %-14s$(N) %s\n",$$1,$$2}' $(MAKEFILE_LIST)
	@printf "\n$(B)Ohne Werkzeuge auf dem Rechner:$(N) ./dmake <ziel> baut im Container (Docker/Podman).\n"

# ---- Werkzeuge -------------------------------------------------------------
.PHONY: check-tools
check-tools:
	$(call need,cargo,Rust installieren: https://rustup.rs)
	$(call need,npm,Node.js 20+ installieren: https://nodejs.org)

web/node_modules/.stamp: web/package.json | check-tools
	@printf "$(Y)→ Installiere Pakete der Oberfläche …$(N)\n"
	cd web && npm install --no-audit --no-fund
	@touch $@

# wasm-bindgen-cli must match the wasm-bindgen version in Cargo.lock.
.PHONY: wasm-bindgen-cli
wasm-bindgen-cli:
	@cargo generate-lockfile --offline >/dev/null 2>&1 || cargo generate-lockfile >/dev/null
	@want=$$(awk '/^name = "wasm-bindgen"$$/{getline; gsub(/version = |"/,""); print}' Cargo.lock); \
	have=$$( { wasm-bindgen --version 2>/dev/null || true; } | awk '{print $$2}'); \
	if [ "$$want" != "$$have" ]; then \
	  printf "$(Y)→ Installiere wasm-bindgen-cli $$want …$(N)\n"; \
	  cargo install --locked wasm-bindgen-cli --version "$$want"; \
	fi

# ---- Bauen -----------------------------------------------------------------
$(WASM_OUT): $(shell find crates/messbar-wasm crates/messbar-proto -type f) | check-tools wasm-bindgen-cli
	@printf "$(Y)→ Baue Protokollmodul für den Browser (WebAssembly) …$(N)\n"
	rustup target add wasm32-unknown-unknown >/dev/null 2>&1 || true
	cargo build -p messbar-wasm --target wasm32-unknown-unknown --profile wasm
	wasm-bindgen --target web --out-dir web/src/wasm $(TARGET_DIR)/wasm32-unknown-unknown/wasm/messbar_wasm.wasm

.PHONY: wasm
wasm: $(WASM_OUT) ## Protokollmodul für den Browser bauen

$(WEB_STAMP): web/node_modules/.stamp $(WASM_OUT) $(WEB_SRC)
	@printf "$(Y)→ Baue Oberfläche …$(N)\n"
	cd web && npm run build
	@touch $@

.PHONY: web
web: $(WEB_STAMP) ## Web-Oberfläche bauen (web/dist)

$(BIN): $(RUST_SRC) $(WEB_STAMP) | check-tools
	@printf "$(Y)→ Baue Messstation …$(N)\n"
	cargo build --release -p messbar-server --features embed
	@touch $@

.PHONY: build
build: $(BIN) ## Alles bauen: eine Datei target/release/messbar mit eingebauter Oberfläche
	@printf "$(G)✓ Gebaut:$(N) $(BIN)\n"

.PHONY: pages
pages: web/node_modules/.stamp $(WASM_OUT) ## Statische Seite bauen (web/dist-pages, z. B. für GitHub Pages)
	cd web && npm run build:pages
	@printf "$(G)✓ Statische Seite:$(N) web/dist-pages – mit 'make pages-serve' ansehen\n"

.PHONY: pages-serve
pages-serve: pages ## Statische Seite lokal unter http://localhost:8090 zeigen
	cd web && npx vite preview --outDir dist-pages --port 8090

# ---- Starten ---------------------------------------------------------------
.PHONY: run
run: build ## Messstation starten (nur dieser Rechner)
	$(BIN) serve --listen $(LISTEN)

.PHONY: run-lan
run-lan: build ## Messstation im lokalen Netz anbieten (Tablets, Beamer …)
	$(BIN) serve --listen 0.0.0.0:$(PORT)

.PHONY: demo
demo: build ## Mit simuliertem Messgerät starten
	$(BIN) --demo serve --listen $(LISTEN)

.PHONY: list
list: build ## Angeschlossene Geräte auflisten
	$(BIN) list

.PHONY: dev
dev: web/node_modules/.stamp $(WASM_OUT) ## Oberfläche mit Live-Neuladen entwickeln (Station muss laufen)
	cd web && npm run dev

# ---- Prüfen ----------------------------------------------------------------
.PHONY: test
test: web/node_modules/.stamp $(WASM_OUT) ## Alle Tests und Prüfungen
	cargo fmt --all --check
	cargo clippy --workspace --all-targets -- -D warnings
	cargo test --workspace
	cd web && npm run check && npm test

.PHONY: fmt
fmt: ## Code formatieren
	cargo fmt --all

.PHONY: windows-check
windows-check: ## Prüfen, ob der Windows-Build kompiliert (ohne Windows)
	cargo check --target x86_64-pc-windows-gnu -p messbar-server

# ---- Pakete ----------------------------------------------------------------
.PHONY: pi
pi: $(WEB_STAMP) ## Paket für Raspberry Pi (64 bit, braucht aarch64-Cross-Compiler)
	cargo build --release --target aarch64-unknown-linux-gnu -p messbar-server --features embed

.PHONY: android
android: $(WEB_STAMP) ## Android-APK bauen (braucht ANDROID_HOME, NDK, cargo-ndk, gradle)
	@test -n "$${ANDROID_HOME:-}" || { printf "$(R)Fehler:$(N) ANDROID_HOME ist nicht gesetzt (Android-SDK).\n" >&2; exit 1; }
	$(call need,cargo-ndk,Installieren: cargo install cargo-ndk)
	$(call need,gradle,Gradle 8.11+ installieren oder ./dmake android verwenden.)
	cargo ndk $(foreach a,$(ANDROID_ABIS),-t $(a)) -P 26 -o android/app/src/main/jniLibs build --release -p messbar-android
	cd android && MESSBAR_VERSION=$(VERSION) gradle --no-daemon assembleRelease
	@printf "$(G)✓ APK:$(N) android/app/build/outputs/apk/release/app-release.apk\n"
	@test -n "$${MESSBAR_KEYSTORE:-}" || printf "$(Y)Hinweis:$(N) ohne MESSBAR_KEYSTORE mit dem Debug-Schlüssel signiert (nicht über Releases aktualisierbar).\n"

.PHONY: keystore
keystore: ## Android-Signierschlüssel einmalig erzeugen (für GitHub-Secrets)
	packaging/android/make-keystore.sh $(KEYSTORE_OUT)

.PHONY: install-udev
install-udev: ## Linux: Gerätezugriff ohne Admin-Rechte erlauben (fragt nach dem Passwort)
	sudo install -m 644 packaging/linux/60-messbar.rules /etc/udev/rules.d/60-messbar.rules
	sudo udevadm control --reload && sudo udevadm trigger
	@printf "$(G)✓ udev-Regel installiert.$(N) Geräte einmal aus- und wieder einstecken.\n"

.PHONY: clean
clean: ## Build-Ergebnisse löschen
	cargo clean
	rm -rf web/dist web/dist-pages web/src/wasm
