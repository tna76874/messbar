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
$(WASM_OUT): $(shell find crates/messbar-wasm crates/messbar-proto crates/messbar-import -type f) | check-tools wasm-bindgen-cli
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

# Headless Chromium: the Playwright shell (also from the pod image), else a
# system browser. CHROME=/path/to/chrome overrides.
PLAYWRIGHT_BROWSERS_PATH ?= $(HOME)/.cache/ms-playwright
CHROME ?= $(firstword $(wildcard $(PLAYWRIGHT_BROWSERS_PATH)/chromium_headless_shell-*/chrome-headless-shell-linux64/chrome-headless-shell $(HOME)/.cache/ms-playwright/chromium_headless_shell-*/chrome-headless-shell-linux64/chrome-headless-shell) $(shell command -v chromium chromium-browser google-chrome 2>/dev/null))

.PHONY: e2e
e2e: $(BIN) pages ## Oberfläche im Browser durchklicken lassen (Station und statische Seite; braucht Chromium)
	@test -n "$(CHROME)" || { printf "$(R)Fehler:$(N) Chromium nicht gefunden. CHROME=/pfad/zu/chrome angeben oder: npx playwright install chromium-headless-shell\n" >&2; exit 1; }
	cd web && npx tsx test/e2e/ui.e2e.ts $(abspath $(BIN)) "$(CHROME)" $(abspath $(TARGET_DIR))/e2e

.PHONY: live
live: ## Aktuellen Stand ansehen, ohne zu bauen: http://127.0.0.1:8090 (mit Demo-Gerät)
	$(BIN) serve --demo --no-browser --listen 127.0.0.1:8090 --web web/dist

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

# ---- Veröffentlichen ------------------------------------------------------
.PHONY: push
push: ## Nur den aktuellen Branch pushen (ohne Tag, kein Release) – CI prüft auf GitHub
	git push -u origin HEAD
	@printf "$(G)✓ Gepusht.$(N) Tests laufen auf https://github.com/tna76874/messbar/actions\n"

.PHONY: bump
bump: ## Version erhöhen, committen, taggen: make bump [BUMP=patch|minor|major]
	@test -z "$$(git status --porcelain --untracked-files=no)" || { printf "$(R)Fehler:$(N) Erst alle Änderungen committen.\n" >&2; exit 1; }
	@last=$$(git describe --tags --abbrev=0 --match 'v[0-9]*' 2>/dev/null || echo v0.0.0); \
	set -- $$(echo "$${last#v}" | tr '.-' '  '); ma=$${1:-0}; mi=$${2:-0}; pa=$${3:-0}; \
	case "$(BUMP)" in \
	  major) ma=$$((ma+1)); mi=0; pa=0;; \
	  minor) mi=$$((mi+1)); pa=0;; \
	  patch|"") pa=$$((pa+1));; \
	  *) printf "$(R)Fehler:$(N) BUMP=patch, minor oder major.\n" >&2; exit 1;; \
	esac; \
	new="$$ma.$$mi.$$pa"; \
	sed -i "0,/^version = \".*\"/s//version = \"$$new\"/" Cargo.toml; \
	(cd web && npm version "$$new" --no-git-tag-version --allow-same-version >/dev/null); \
	awk -v v="$$new" '/^name = "messbar/{f=1} f && /^version = /{$$0="version = \"" v "\""; f=0} {print}' Cargo.lock > Cargo.lock.tmp && mv Cargo.lock.tmp Cargo.lock; \
	git add Cargo.toml Cargo.lock web/package.json web/package-lock.json; \
	git commit -q -m "Version v$$new"; \
	git tag -a "v$$new" -m "Messbar v$$new"; \
	printf "$(G)✓ $$last → v$$new$(N) (Commit und Tag lokal). Veröffentlichen: $(B)make release$(N)\n"

.PHONY: release
release: ## Branch und Release-Tag pushen (Standard: Tag des letzten bump) – baut alles auf GitHub
	@tag="$(TAG)"; [ -n "$$tag" ] || tag=$$(git describe --tags --exact-match --match 'v[0-9]*' HEAD 2>/dev/null || true); \
	case "$$tag" in v[0-9]*) ;; *) printf "$(R)Fehler:$(N) Kein Versions-Tag auf HEAD: erst $(B)make bump$(N) oder TAG=v1.2.3 angeben.\n" >&2; exit 1;; esac; \
	git rev-parse -q --verify "refs/tags/$$tag" >/dev/null || git tag -a "$$tag" -m "Messbar $$tag"; \
	git push origin HEAD && git push origin "$$tag" && \
	printf "$(G)✓ Tag $$tag gepusht.$(N) Die Pipeline baut jetzt alle Pakete und die statische Seite:\n  https://github.com/tna76874/messbar/actions\n"

.PHONY: retag
retag: ## Bestehenden Tag auf den aktuellen Commit setzen und neu pushen (Standard: letzter Tag, sonst TAG=v1.2.3)
	@test -z "$$(git status --porcelain --untracked-files=no)" || { printf "$(R)Fehler:$(N) Erst alle Änderungen committen.\n" >&2; exit 1; }
	@tag="$(TAG)"; [ -n "$$tag" ] || tag=$$(git describe --tags --abbrev=0 --match 'v[0-9]*' 2>/dev/null || true); \
	case "$$tag" in v[0-9]*) ;; *) printf "$(R)Fehler:$(N) Kein Versions-Tag gefunden: TAG=v1.2.3 angeben.\n" >&2; exit 1;; esac; \
	old=$$(git rev-parse --short "$$tag^{commit}" 2>/dev/null || echo neu); \
	git tag -f -a "$$tag" -m "Messbar $$tag" >/dev/null && \
	git push origin HEAD && git push --force origin "refs/tags/$$tag" && \
	printf "$(G)✓ $$tag: $$old → $$(git rev-parse --short HEAD), neu gepusht.$(N) Die Pipeline baut das Release neu.\n"

.PHONY: clean
clean: ## Build-Ergebnisse löschen
	cargo clean
	rm -rf web/dist web/dist-pages web/src/wasm
