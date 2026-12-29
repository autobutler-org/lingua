SHELL := /usr/bin/env
.SHELLFLAGS = bash -e -o pipefail -c
.DEFAULT_GOAL := help
.NOTPARALLEL:
.SILENT: # use set -v to print commands executed
.ONESHELL:

ifndef VERBOSE
MAKEFLAGS += --no-print-directory
endif

ifneq (,$(wildcard ./.env))
    include .env
    export
endif

CARGO ?= cargo

# release (default) or debug
PROFILE ?= release
CARGO_FLAGS = $(if $(filter release,$(PROFILE)),--release,)
# Linux releases are static musl binaries. Everything else builds for the host.
TARGET := $(if $(filter Linux/release,$(shell uname -s)/$(PROFILE)),$(shell uname -m)-unknown-linux-musl)
EXE ?= ./target/$(if $(TARGET),$(TARGET)/)$(PROFILE)/lingua

##@ Setup

.PHONY: setup
setup: ## Install rustup (if missing) and the pinned toolchain
	if ! command -v rustup >/dev/null; then \
		curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --default-toolchain none; \
		. "$$HOME/.cargo/env"; \
	fi
	rustup show active-toolchain || rustup toolchain install

##@ Build

.PHONY: build
build: ## Build codebase (a static musl binary for a release on Linux)
	$(if $(TARGET),rustup target add $(TARGET))
	if [ -n "$(TARGET)" ] && ! command -v musl-gcc >/dev/null; then \
		echo "error: ring needs a C compiler for musl; run \`apt-get install musl-tools\`, or build with PROFILE=debug" >&2; \
		exit 1; \
	fi
	$(CARGO) build --locked $(CARGO_FLAGS) $(if $(TARGET),--target $(TARGET))

.PHONY: wasm
wasm: ## Build the playground compiler for wasm32-unknown-unknown
	rustup target add wasm32-unknown-unknown
	$(CARGO) build --locked --release -p lingua-wasm --target wasm32-unknown-unknown

.PHONY: clean
clean: ## Clean build space
	$(CARGO) clean

.PHONY: run
run: build ## Build and run the application
	$(EXE)

.PHONY: test
test: ## Run tests
	$(CARGO) test --locked --workspace

RUST_IMAGE := $(shell sed -n 's/^FROM \(rust:[^ ]*\).*/\1/p' Dockerfile)

.PHONY: e2e
e2e: ## Build and run the end-to-end programs (in Docker unless on linux/amd64)
	if [ "$$(uname -s)/$$(uname -m)" = "Linux/x86_64" ]; then
		$(CARGO) test --locked --test e2e
	elif ! docker info >/dev/null 2>&1; then
		echo "error: e2e programs are linux/amd64 executables; start Docker to run them here" >&2
		exit 1
	else
		docker run --rm --platform linux/amd64 -v "$$PWD":/src -w /src \
			-e CARGO_TARGET_DIR=/src/target/linux-amd64 $(RUST_IMAGE) \
			cargo test --locked --test e2e
	fi

.PHONY: euler
euler: build ## Check the Project Euler solutions in euler/
	status=0
	for file in euler/*.lf; do
		if $(EXE) check "$$file"; then echo "$$file: ok"; else echo "$$file: failed"; status=1; fi
	done
	exit $$status

##@ Dependencies

.PHONY: deps
deps: ## Download dependencies
	$(CARGO) fetch --locked

.PHONY: upgrade
upgrade: ## Upgrade dependencies
	$(CARGO) update

.PHONY: licenses
licenses: deps ## Regenerate THIRD_PARTY_LICENSES from the crates in a release binary
	./licenses.sh > THIRD_PARTY_LICENSES

##@ Code Quality

.PHONY: check
check: ## Check code quality
	$(CARGO) clippy --locked --workspace --all-targets -- -D warnings

.PHONY: format
format: ## Format code
	$(CARGO) fmt --all

##@ Helpers

.PHONY: help
help: ## Display this help
	awk 'BEGIN {FS = ":.*##"; printf "\nUsage:\n  make \033[36m<target>\033[0m\n"} /^[a-zA-Z_-]+:.*?##/ { printf "  \033[36m%-15s\033[0m %s\n", $$1, $$2 } /^##@/ { printf "\n\033[1m%s\033[0m\n", substr($$0, 5) } ' $(MAKEFILE_LIST)

env-%: ## Check if env var is defined
	if [ -z "$($*)" ]; then \
		echo "Error: Environment variable '$*' is not set."; \
		exit 1; \
	fi
