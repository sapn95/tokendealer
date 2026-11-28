# The local one-word gate. CI runs the same commands, one job each, so that a
# red check names itself instead of being a log to go and read.
.PHONY: check fmt lint test format install

check: fmt lint test

fmt:
	cargo fmt --check

lint:
	cargo clippy --locked --all-targets -- -D warnings
	shellcheck scripts/*.sh
	./scripts/leak-lint.sh
	npx --yes markdownlint-cli2 "**/*.md"

test:
	cargo test --locked

# Rewrites the files rather than checking them. Never run in CI.
format:
	cargo fmt

# Builds the release binary and puts it into ~/.local/bin.
install:
	cargo install --locked --path . --root "$(HOME)/.local"
