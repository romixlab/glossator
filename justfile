# glossator: signed proofread stamps and review comments; the CLI and the Neovim plugin over it.

# `just jobs=N <recipe>` caps build and test parallelism for that run; unset leaves CARGO_BUILD_JOBS and
# NEXTEST_TEST_THREADS as inherited
jobs := ""
export CARGO_BUILD_JOBS := if jobs != "" { jobs } else { env_var_or_default('CARGO_BUILD_JOBS', num_cpus()) }
export NEXTEST_TEST_THREADS := if jobs != "" { jobs } else { env_var_or_default('NEXTEST_TEST_THREADS', 'num-cpus') }

default:
    @just --list

# All tests, the Neovim plugin's headless where nvim is on PATH; `--changed`: only those changed against main
test *flags:
    if [ "{{flags}}" = "--changed" ]; then changedtests run -- --locked --no-tests=pass; else cargo nextest run --locked {{flags}}; fi

# Formatting, clippy without warnings and spirit_level's checks
lint:
    cargo fmt --all --check
    cargo clippy --workspace --all-targets --locked -- -D warnings
    spl check

# Build and install glossator on this PC: through binkeep where it is on PATH, else cargo install
install:
    cargo build --profile deploy --locked -p glossator_cli
    if command -v binkeep >/dev/null; then binkeep list put glossator {{justfile_directory()}}/deploy/binkeep.toml && binkeep install glossator {{justfile_directory()}}/target/deploy; else cargo install --locked --path crates/glossator_cli; fi

# Bring this PC up to main: refuse on local changes, pull, install, check --version against main
deploy:
    [ -z "$(git status --porcelain)" ] || { echo "local changes, not deploying:" >&2; git status --short >&2; exit 1; }
    git pull --ff-only
    just install
    glossator --version | grep -q "($(git rev-parse --short HEAD)" || { echo "glossator --version does not show $(git rev-parse --short HEAD)" >&2; glossator --version; exit 1; }
    glossator --version
