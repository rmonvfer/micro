# Baseline

Recorded on commit `2802204`, the working tree as it stood before the cleanup.

Every check passes: `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo doc --workspace --no-deps`, and the three `micro-app` checks with `--features dev-control`. There are no failures to carry forward, so any failing check after a task belongs to that task.

Two tests are known to be flaky and may fail without a cause in the change: the three `remote::tests` pairing tests, which call a live relay, and `a_long_conversation_redraws_only_what_changed` in `micro-tui`, which asserts on wall-clock time.
