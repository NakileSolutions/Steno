# Sténo — local build (PLAN §14). Main targets:
#   make install    builds everything and installs the app, the CLI and the audio models
#                   (macOS: signed Steno.app; Linux: ~/.local, desktop entry, no sudo)
#   make deps       Linux: installs the build packages (apt, asks for sudo)
#   make deb        Linux: Debian/Ubuntu package (target/release/bundle/deb/)
#   make test       all tests: Rust (unit, functional, acceptance, perf), UI, e2e
#   make test-e2e   Playwright e2e (mock + real: UI → steno serve → core → fake agent)
#   make serve      UI + real core in a browser: the address it prints (with its API token)
#   make dev        app in development mode (UI hot reload)
#   make simulate   replays the sample daily through the whole pipeline (fake agent, no Mac or subscription)

SHELL := /bin/bash
UNAME := $(shell uname -s)
ARCH := $(shell uname -m)
TRIPLE := $(shell rustc -vV | sed -n 's/host: //p')
# Windows (Git Bash / MSYS2 `make`): Tauri looks for `binaries/<name>-<triple>.exe`, and Cargo
# writes `<name>.exe`. The audio sidecar and the local AI helper build there (docs/HANDOFF.md,
# Windows).
EXE := $(if $(filter MINGW% MSYS% CYGWIN%,$(UNAME)),.exe,)
APP_DIR ?= /Applications
# macOS: how the installed app is signed (hardened runtime, and what it may still use).
CODESIGN_HARDENED := --options runtime --entitlements app/src-tauri/macos/Steno.entitlements
BIN_DIR ?= $(HOME)/.local/bin
# Linux: the app and its sidecar go in $(LIB_DIR), the desktop entry and icons in $(DATA_DIR).
LIB_DIR ?= $(HOME)/.local/lib/steno
DATA_DIR ?= $(HOME)/.local/share
SIDECAR := app/src-tauri/binaries/steno-audio-$(TRIPLE)$(EXE)
# Local AI helper (crates/steno-llm, llama.cpp): its Cargo binary is steno-llm-runner, installed
# as steno-llm (see AGENTS.md, pitfalls). On x86-64 it is built for AVX2 CPUs (2013 and later);
# `steno doctor` tells an older CPU apart. Apple Silicon: Metal, chosen by the crate. The same
# GGML_* variables work with MSVC on Windows: llama-cpp-sys-2 hands them to CMake as they are, and
# ggml turns them into `/arch:AVX2` and its feature macros.
LLM := app/src-tauri/binaries/steno-llm-$(TRIPLE)$(EXE)
LLM_FLAGS := $(if $(filter x86_64 amd64,$(ARCH)),GGML_AVX=ON GGML_AVX2=ON GGML_FMA=ON GGML_F16C=ON GGML_BMI2=ON GGML_SSE42=ON,)
TAURI := app/ui/node_modules/.bin/tauri
# Everything that is installed or packaged builds with --locked: exactly the dependencies of
# Cargo.lock, or the build fails.
# `make app PROFILE=debug` builds the sidecar, the local AI helper and the app unoptimized: CI
# uses it to check that the macOS app builds, in a fraction of the release profile's time
# (Cargo.toml: thin LTO, one codegen unit). Releases, `make install` and `make deb` stay release.
# Set on the command line only: an environment variable named PROFILE is ignored.
PROFILE := release
ifeq ($(filter release debug,$(PROFILE)),)
$(error PROFILE must be release or debug, not "$(PROFILE)")
endif
ifneq ($(filter install deb,$(MAKECMDGOALS)),)
ifneq ($(PROFILE),release)
$(error make install and make deb build the release profile: drop PROFILE=$(PROFILE))
endif
endif
CARGO_PROFILE := $(if $(filter release,$(PROFILE)),--release,)

# Linux sidecar: the sherpa-onnx library (ONNX Runtime included) is downloaded beforehand with
# curl or wget, which follow the system network settings (proxy, certificate authorities).
SHERPA_VERSION := $(shell sed -n '/^name = "sherpa-onnx-sys"/{n;s/version = "\(.*\)"/\1/p;}' Cargo.lock)
SHERPA_ARCH := $(if $(filter aarch64 arm64,$(ARCH)),aarch64,x64)
SHERPA_ARCHIVE_DIR := $(CURDIR)/target/sherpa-onnx
SHERPA_ARCHIVE := $(SHERPA_ARCHIVE_DIR)/sherpa-onnx-v$(SHERPA_VERSION)-linux-$(SHERPA_ARCH)-static-lib.tar.bz2
# SHA-256 of each archive, by version and architecture: checked before the archive is used.
SHERPA_SHA256 := $(CURDIR)/crates/steno-audio-linux/sherpa-onnx.sha256

# Debian / Ubuntu build packages (Tauri, PulseAudio, WebRTC echo cancellation).
APT_PACKAGES := build-essential pkg-config curl git patch clang libclang-dev meson ninja-build cmake \
  libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev libxdo-dev libssl-dev libpulse-dev
PKG_CONFIG_LIBS := webkit2gtk-4.1 gtk+-3.0 ayatana-appindicator3-0.1 librsvg-2.0 libpulse
# bindgen (the WebRTC echo cancellation bindings) loads libclang while building, where clang-sys
# looks for it: LIBCLANG_PATH, else these folders (libclang-dev on Debian / Ubuntu).
LIBCLANG_GLOBS ?= /usr/lib/libclang*.so* /usr/lib/*/libclang*.so* /usr/lib/llvm-*/lib/libclang*.so* \
  /usr/lib64/libclang*.so* /usr/local/lib/libclang*.so*

.PHONY: deps deb test-swift swift-resolved all install uninstall check-prereqs check-no-package ui sidecar sidecar-placeholder llm cli app models test test-rust test-ui test-e2e serve dev simulate fixtures clean mcp-config

all: app cli

# Oldest Node.js accepted: the latest 26.x security release (https://nodejs.org/en/blog/vulnerability).
# Raise it when a newer security release comes out.
NODE_MIN := 26.13.1

# Each failure says what is missing, why it is needed and how to install it.
check-prereqs:
	@command -v cargo >/dev/null || { \
	  echo "❌ Rust is missing (it builds the core, the app and the CLI)."; \
	  echo "   Install it: curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh"; \
	  echo "   then open a new terminal and run the command again."; exit 1; }
	@command -v npm >/dev/null || { \
	  echo "❌ Node.js 26 is missing (it builds the interface)."; \
	  if [ "$(UNAME)" = Darwin ]; then echo "   Install it: brew install node@26   (or https://nodejs.org)"; \
	  else echo "   Install it from https://nodejs.org, or with nvm: nvm install 26"; fi; exit 1; }
	@# One line: inside the quotes, a backslash-newline would reach node and break the script.
	@node -e 'const v = process.versions.node.split(".").map(Number), m = "$(NODE_MIN)".split(".").map(Number); process.exit((v.map((x, i) => x - m[i]).find((d) => d !== 0) ?? 0) < 0 ? 1 : 0)' 2>/dev/null || { \
	  echo "❌ Node.js $$(node --version 2>/dev/null) is too old: version $(NODE_MIN) or later is needed (older releases have known vulnerabilities)."; \
	  if [ "$(UNAME)" = Darwin ]; then echo "   Update it: brew install node@26   (or nvm install 26)"; \
	  else echo "   Update it: nvm install 26   (or https://nodejs.org)"; fi; exit 1; }
ifeq ($(UNAME),Darwin)
	@# /usr/bin/swift exists even without the developer tools: ask xcrun instead.
	@xcrun --find swift >/dev/null 2>&1 || { \
	  echo "❌ The Xcode developer tools are missing (they build the Swift audio sidecar)."; \
	  echo "   Install them: xcode-select --install   (or Xcode from the App Store)"; \
	  echo "   then run the command again."; exit 1; }
	@sw_vers -productVersion | awk -F. '{ if ($$1 < 14 || ($$1 == 14 && $$2 < 2)) { \
	  print "❌ macOS 14.2 or later is required (system audio capture)."; \
	  print "   Update macOS: System Settings → General → Software Update."; exit 1 } }'
	@[ "$(ARCH)" = "arm64" ] || echo "⚠️  Intel Mac: untested (transcription uses the Neural Engine)"
	@command -v cmake >/dev/null || { \
	  echo "❌ CMake is missing (it builds llama.cpp, for the optional local AI that writes summaries)."; \
	  echo "   Install it: brew install cmake"; exit 1; }
else
	@missing=""; \
	  for c in pkg-config cc c++ meson ninja patch cmake; do command -v $$c >/dev/null || missing="$$missing $$c"; done; \
	  command -v curl >/dev/null || command -v wget >/dev/null || missing="$$missing curl"; \
	  for l in $(PKG_CONFIG_LIBS); do pkg-config --exists $$l 2>/dev/null || missing="$$missing $$l"; done; \
	  [ -n "$$LIBCLANG_PATH" ] || ls $(LIBCLANG_GLOBS) 2>/dev/null | grep -qE '/libclang(-[0-9.]+)?\.so' \
	    || missing="$$missing libclang-dev"; \
	  if [ -n "$$missing" ]; then \
	    echo "❌ Missing:$$missing"; \
	    echo "   Install the build packages: make deps"; \
	    echo "   (sudo apt install $(APT_PACKAGES))"; exit 1; fi
	@# The bundled WebRTC (echo cancellation) needs meson 0.63; Ubuntu 22.04 ships 0.61.
	@v=$$(meson --version); printf '0.63\n%s\n' "$$v" | sort -C -V || { \
	  echo "❌ meson $$v is too old (it builds the echo cancellation): version 0.63 or later is needed."; \
	  echo "   Install a newer one: pipx install meson   (sudo apt install pipx), then open a new terminal."; exit 1; }
	@{ [ -S "$$XDG_RUNTIME_DIR/pulse/native" ] || command -v pactl >/dev/null; } \
	  || echo "⚠️  No sound server found: Sténo needs PipeWire (with pipewire-pulse) or PulseAudio."
endif
	@echo "✅ Prerequisites present"

# Linux (Debian / Ubuntu): packages needed to build.
deps:
ifeq ($(UNAME),Darwin)
	@echo "macOS: install Xcode (or the Command Line Tools), Rust (rustup) and Node 26."
else
	sudo apt-get update
	sudo apt-get install -y $(APT_PACKAGES)
	@command -v cargo >/dev/null || echo "Also install Rust: https://rustup.rs"
	@command -v npm >/dev/null || echo "Also install Node 26: https://nodejs.org (or nvm)"
endif

app/ui/node_modules: app/ui/package.json app/ui/package-lock.json
	cd app/ui && npm ci
	@touch app/ui/node_modules

ui: app/ui/node_modules
	cd app/ui && npm run build

# Audio sidecar: Swift on macOS, Rust on Linux (crates/steno-audio-linux) and Windows
# (crates/steno-audio-windows, Git Bash). On Windows, sherpa-onnx's library is linked against
# the static C runtime (/MT), so that binary alone is built with +crt-static; `--target` keeps
# the flag off the build scripts and the rest of the workspace (not in .cargo/config.toml), and
# sherpa-onnx's build script downloads its archive itself (or reads SHERPA_ONNX_ARCHIVE_DIR).
ifeq ($(UNAME),Linux)
RUST_SIDECAR := steno-audio-linux
RUST_SIDECAR_ENV := SHERPA_ONNX_ARCHIVE_DIR=$(SHERPA_ARCHIVE_DIR)
RUST_SIDECAR_DIR := target/$(PROFILE)
else ifneq ($(EXE),)
RUST_SIDECAR := steno-audio-windows --target $(TRIPLE)
RUST_SIDECAR_ENV := RUSTFLAGS="$$RUSTFLAGS -C target-feature=+crt-static"
RUST_SIDECAR_DIR := target/$(TRIPLE)/$(PROFILE)
endif
ifeq ($(UNAME),Darwin)
sidecar:
	cd audio/StenoAudio && swift build -c $(PROFILE)
	mkdir -p app/src-tauri/binaries
	cp audio/StenoAudio/.build/$(PROFILE)/steno-audio $(SIDECAR)
else ifneq ($(RUST_SIDECAR),)
ifeq ($(UNAME),Linux)
$(SHERPA_ARCHIVE):
	@mkdir -p $(SHERPA_ARCHIVE_DIR)
	@echo "Downloading sherpa-onnx $(SHERPA_VERSION) (transcription library)…"
	@want=$$(awk -v f="$(notdir $@)" '$$2 == f { print $$1 }' $(SHERPA_SHA256)); \
	  if [ -z "$$want" ]; then echo "No SHA-256 for $(notdir $@) in $(SHERPA_SHA256): add it (sha256sum of the release file)." >&2; exit 1; fi; \
	  url=https://github.com/k2-fsa/sherpa-onnx/releases/download/v$(SHERPA_VERSION)/$(notdir $@); \
	  if command -v curl >/dev/null; then curl -fL --retry 3 -o $@.part "$$url"; else wget -O $@.part "$$url"; fi || exit 1; \
	  got=$$(sha256sum $@.part | cut -d' ' -f1); \
	  if [ "$$got" != "$$want" ]; then rm -f $@.part; echo "$(notdir $@): SHA-256 $$got, expected $$want (file replaced upstream?): refused." >&2; exit 1; fi; \
	  mv $@.part $@

sidecar: $(SHERPA_ARCHIVE)
endif
sidecar:
	$(RUST_SIDECAR_ENV) cargo build $(CARGO_PROFILE) -p $(RUST_SIDECAR) --locked
	mkdir -p app/src-tauri/binaries
	cp $(RUST_SIDECAR_DIR)/$(firstword $(RUST_SIDECAR))$(EXE) $(SIDECAR)
else
sidecar: sidecar-placeholder
endif

# Placeholders for `bundle.externalBin`, so that the app builds without the real helpers. On
# Windows they are shell scripts named `.exe`: tauri-build only copies them, but Windows refuses to
# start them (the core then reports the sidecar as not started). Run the app there with
# STENO_SIDECAR set to the fake sidecar (`steno replay`, see `make dev`).
sidecar-placeholder:
	@mkdir -p app/src-tauri/binaries
	@if [ ! -f $(SIDECAR) ]; then \
	  printf '#!/bin/sh\necho "{\\"type\\":\\"error\\",\\"code\\":\\"model_missing\\",\\"message\\":\\"audio sidecar not built (make sidecar)\\",\\"recoverable\\":false}"\nsleep 2\n' > $(SIDECAR); \
	  chmod +x $(SIDECAR); fi
	@if [ ! -f $(LLM) ]; then \
	  printf '#!/bin/sh\necho "local AI helper not built (make llm)" >&2\nexit 1\n' > $(LLM); \
	  chmod +x $(LLM); fi

# Local AI helper, bundled with the app like the audio sidecar (no model: they are downloaded
# on demand from Settings).
llm:
	$(LLM_FLAGS) cargo build $(CARGO_PROFILE) -p steno-llm --locked
	mkdir -p app/src-tauri/binaries
	cp target/$(PROFILE)/steno-llm-runner$(EXE) $(LLM)

cli:
	cargo build --release -p steno-cli --locked

app: check-prereqs ui sidecar llm
	cd app && ui/node_modules/.bin/tauri build $(if $(filter debug,$(PROFILE)),--debug,) $(if $(filter Darwin,$(UNAME)),--bundles app,--no-bundle) -- --locked

models:
	$(SIDECAR) --prefetch-models

# Linux: a build from source next to the steno package (.deb) would leave two "Sténo" in the
# applications menu (another desktop-file id), and ~/.local/bin/steno would come before the
# packaged /usr/bin/steno in PATH. scripts/install.sh removes a build from source after
# installing the package; this is the other direction. FORCE=1 installs anyway.
check-no-package:
ifneq ($(UNAME),Darwin)
	@if [ -z "$(FORCE)" ] && dpkg-query -W -f='$${Status}' steno 2>/dev/null | grep -q 'install ok installed'; then \
	  echo "❌ The steno package (.deb) is installed: make install would add a second Sténo to the"; \
	  echo "   applications menu, and $(BIN_DIR)/steno would hide the packaged CLI."; \
	  echo "   Remove the package first: sudo apt remove steno   (your data in ~/.local/share/Steno is kept)"; \
	  echo "   or keep using it. To install the build from source anyway: make install FORCE=1"; exit 1; fi
endif

# check-no-package first: it stops before the build, which takes minutes.
install: check-no-package app cli models
ifeq ($(UNAME),Darwin)
	mkdir -p $(APP_DIR)
	rm -rf "$(APP_DIR)/Steno.app"
	cp -R target/release/bundle/macos/Steno.app "$(APP_DIR)/"
	# Sign with the local "Steno Local Signing 2" identity (created once in the keychain,
	# see scripts/local-signing.sh): the app keeps the same identity across versions and
	# macOS keeps its permissions. Otherwise, ad hoc signing. The sidecar is signed with the app.
	# The script's messages (key access prompt, replaced identity) are shown.
	# Hardened runtime: another program cannot load its code into Sténo and use its permissions.
	@ID=$$(scripts/local-signing.sh) || ID=-; \
	  codesign --force --deep $(CODESIGN_HARDENED) --sign "$$ID" "$(APP_DIR)/Steno.app" 2>/dev/null \
	    || { ID=-; codesign --force --deep $(CODESIGN_HARDENED) --sign - "$(APP_DIR)/Steno.app"; }; \
	  if [ "$$ID" = "-" ]; then echo "Ad hoc signature (macOS will ask for permissions again after each update)."; \
	  else echo "Signed with $$ID: permissions are kept across versions."; fi
else
	# Linux: install into the user's home directory (no sudo). The app is launched from the
	# "Sténo" desktop entry; the sidecar sits next to it (the app looks for it there).
	mkdir -p $(LIB_DIR) $(BIN_DIR) $(DATA_DIR)/applications $(DATA_DIR)/mime/packages
	install -m 755 target/release/steno-app $(LIB_DIR)/steno-app
	install -m 755 $(SIDECAR) $(LIB_DIR)/steno-audio
	install -m 755 $(LLM) $(LIB_DIR)/steno-llm
	ln -sf $(LIB_DIR)/steno-app $(BIN_DIR)/steno-app
	for s in 32 128 256; do mkdir -p $(DATA_DIR)/icons/hicolor/$${s}x$${s}/apps; done
	install -m 644 app/src-tauri/icons/32x32.png $(DATA_DIR)/icons/hicolor/32x32/apps/steno.png
	install -m 644 app/src-tauri/icons/128x128.png $(DATA_DIR)/icons/hicolor/128x128/apps/steno.png
	install -m 644 app/src-tauri/icons/128x128@2x.png $(DATA_DIR)/icons/hicolor/256x256/apps/steno.png
	sed -e 's|@EXEC@|$(LIB_DIR)/steno-app|g' packaging/linux/steno.desktop > $(DATA_DIR)/applications/steno.desktop
	# `.steno` files (shared meetings): their MIME type, so that a double-click opens Sténo.
	install -m 644 packaging/linux/steno-mime.xml $(DATA_DIR)/mime/packages/steno.xml
	-command -v update-mime-database >/dev/null && update-mime-database $(DATA_DIR)/mime
	-command -v update-desktop-database >/dev/null && update-desktop-database -q $(DATA_DIR)/applications
	-command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q -t $(DATA_DIR)/icons/hicolor
endif
	mkdir -p $(BIN_DIR)
	cp target/release/steno $(BIN_DIR)/steno
	@echo ""
	@echo "✅ Installed. CLI: $(BIN_DIR)/steno (add this directory to your PATH if needed)."
ifeq ($(UNAME),Darwin)
	@echo "   Launch Sténo from $(APP_DIR), then check with: steno doctor"
else
	@echo "   Launch Sténo from your applications (or $(BIN_DIR)/steno-app), then: steno doctor"
endif

# Removes what `make install` installed, after the skill and MCP server `steno skill install`
# added to the agents. Your data, models and logs stay: README, "Uninstalling", says where they
# are. Quit Sténo first, and untick Settings → Profile → At login.
uninstall:
	-@[ -x "$(BIN_DIR)/steno" ] && "$(BIN_DIR)/steno" skill uninstall
ifeq ($(UNAME),Darwin)
	rm -rf "$(APP_DIR)/Steno.app"
	rm -f "$(BIN_DIR)/steno"
else
	rm -f "$(LIB_DIR)/steno-app" "$(LIB_DIR)/steno-audio" "$(LIB_DIR)/steno-llm"
	-rmdir "$(LIB_DIR)" 2>/dev/null
	rm -f "$(BIN_DIR)/steno" "$(BIN_DIR)/steno-app" "$(DATA_DIR)/applications/steno.desktop" "$(DATA_DIR)/mime/packages/steno.xml"
	for s in 32 128 256; do rm -f "$(DATA_DIR)/icons/hicolor/$${s}x$${s}/apps/steno.png"; done
	-command -v update-mime-database >/dev/null && update-mime-database $(DATA_DIR)/mime
	-command -v update-desktop-database >/dev/null && update-desktop-database -q $(DATA_DIR)/applications
	-command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q -t $(DATA_DIR)/icons/hicolor
endif
	@echo "✅ Sténo removed. Your data is kept: see README, \"Uninstalling\", to erase it too."

# Linux: Debian / Ubuntu package (app, sidecar, local AI helper, CLI, desktop entry). The audio
# models are downloaded by scripts/install.sh after the package (`steno-audio --prefetch-models`),
# otherwise at the first meeting, which says so (docs/contracts.md §2, `model_missing`); local AI
# models only when the user asks for one in Settings.
deb: check-prereqs ui sidecar llm cli
	cd app && ui/node_modules/.bin/tauri build --bundles deb -- --locked
	@ls -1 target/release/bundle/deb/*.deb

test: test-rust test-swift test-ui test-e2e

# Swift: audio sidecar (protocol, filters, retranscription), macOS only.
test-swift:
ifeq ($(UNAME),Darwin)
	cd audio/StenoAudio && swift test
else
	@echo "(Swift tests: macOS only)"
endif

# Package.swift accepts a range of FluidAudio versions and Package.resolved pins the exact one:
# fail when they disagree instead of letting SwiftPM resolve again and build whatever tag is
# newest that day (#254). After a deliberate dependency change, run
# `cd audio/StenoAudio && swift package resolve` and commit Package.resolved.
ifeq ($(UNAME),Darwin)
sidecar test-swift: swift-resolved
endif
swift-resolved:
	cd audio/StenoAudio && swift package --force-resolved-versions resolve

# Rust: unit, functional (CLI as a subprocess), acceptance (fake agent), perf.
test-rust: sidecar-placeholder ui $(if $(filter Linux,$(UNAME)),$(SHERPA_ARCHIVE))
	SHERPA_ONNX_ARCHIVE_DIR=$(SHERPA_ARCHIVE_DIR) cargo test --workspace
	cargo test -p steno-core --release --test perf -- --ignored

# The UI is built once (`ui`) however many of these targets one `make` runs.
test-ui: ui
	cd app/ui && npm run check && npm run test:unit

# Playwright e2e: mock + real (UI → steno serve → core → fake agent → SQLite).
# On a fresh Mac: run `cd app/ui && npx playwright install chromium` once.
# Playwright is called directly, as in CI: `npm run test:e2e` would build the UI and the CLI again.
test-e2e: ui
	cargo build -p steno-cli
	cd app/ui && npx playwright test --project=maquette --project=reel

# UI + real core in a browser (simulated sidecar, fake agent):
# open the address it prints: http://127.0.0.1:4180/?backend=http&token=…
serve: ui
	cargo build -p steno-cli
	PATH="$(CURDIR)/fixtures/fake-bin:$(CURDIR)/target/debug:$$PATH" \
	  STENO_HOME="$${STENO_HOME:-$(CURDIR)/.dev-home}" \
	  STENO_SIDECAR="$(CURDIR)/target/debug/steno replay $(CURDIR)/fixtures/daily-45min.jsonl --speed 20" \
	  target/debug/steno serve --port 4180 --ui app/ui/dist

# Development: UI served by Vite, sidecar simulated with the sample daily, fake agent.
dev: app/ui/node_modules sidecar-placeholder
	cargo build -p steno-cli
	cd app && PATH="$(CURDIR)/fixtures/fake-bin:$(CURDIR)/target/debug:$$PATH" \
	  STENO_HOME="$${STENO_HOME:-$(CURDIR)/.dev-home}" \
	  STENO_SIDECAR="$(CURDIR)/target/debug/steno replay $(CURDIR)/fixtures/daily-45min.jsonl --speed 20" \
	  ui/node_modules/.bin/tauri dev

simulate:
	cargo build -p steno-cli
	PATH="$(CURDIR)/fixtures/fake-bin:$$PATH" STENO_HOME="$${STENO_HOME:-$(CURDIR)/.dev-home}" \
	  target/debug/steno simulate fixtures/daily-45min.jsonl

fixtures:
	python3 fixtures/generate.py

mcp-config:
	@echo "To give an agent access to your meetings (read-only):"
	@echo "  claude mcp add steno -- $(BIN_DIR)/steno mcp"
	@echo "  codex mcp add steno -- $(BIN_DIR)/steno mcp"

clean:
	cargo clean
	rm -rf app/ui/dist app/ui/node_modules audio/StenoAudio/.build .dev-home
