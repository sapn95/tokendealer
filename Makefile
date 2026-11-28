# The local one-word gate. CI runs the same commands, one job each, so that a
# red check names itself instead of being a log to go and read.
#
# The tools beyond cargo, on macOS or Linux with Homebrew:
#   brew install shellcheck shfmt typos-cli taplo lychee zizmor actionlint cargo-llvm-cov
#   cargo install --locked cargo-machete cargo-mutants
.PHONY: check fmt lint test coverage mutants format install

check: fmt lint test coverage

fmt:
	cargo fmt --check
	taplo fmt --check
	shfmt -d scripts/*.sh

lint:
	cargo clippy --locked --all-targets -- -D warnings
	cargo machete
	RUSTDOCFLAGS="-D warnings" cargo doc --locked --no-deps --document-private-items
	shellcheck scripts/*.sh
	./scripts/leak-lint.sh
	typos
	npx --yes markdownlint-cli2 "**/*.md"
	lychee --offline --no-progress '**/*.md'
	actionlint
	zizmor --offline .github/workflows

test:
	cargo test --locked

# The same floor CI holds: below 95% of the lines it fails.
coverage:
	cargo llvm-cov --locked --summary-only --fail-under-lines 95

# Slow: mutates the code and expects a test to catch every change. CI runs it
# weekly in .github/workflows/mutants.yml.
mutants:
	cargo mutants --cargo-arg=--locked

# Rewrites the files rather than checking them. Never run in CI.
format:
	cargo fmt
	taplo fmt
	shfmt -w scripts/*.sh

# Builds the release binary and puts it into ~/.local/bin.
install:
	cargo install --locked --path . --root "$(HOME)/.local"
