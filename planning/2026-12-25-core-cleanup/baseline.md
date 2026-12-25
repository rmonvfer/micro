# Baseline

Recorded on commit `2802204`, the working tree as it stood before the cleanup.

Every check passes: `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo doc --workspace --no-deps`, and the three `micro-app` checks with `--features dev-control`. There are no failures to carry forward, so any failing check after a task belongs to that task.

Two tests are known to be flaky and may fail without a cause in the change: the three `remote::tests` pairing tests, which call a live relay, and `a_long_conversation_redraws_only_what_changed` in `micro-tui`, which asserts on wall-clock time.

## Closing results

Recorded on the final sweep, whose parent commit is `bba52ab`; the figures describe the tree of the commit that adds this section.

| Check | Result |
| --- | --- |
| `cargo fmt --check` | exit 0 |
| `cargo clippy --workspace --all-targets -- -D warnings` | exit 0 |
| `cargo test --workspace` | exit 0: 2698 passed, 0 failed, 8 ignored |
| `cargo doc --workspace --no-deps` | exit 0 |
| `cargo check -p micro-app --all-targets --features dev-control` | exit 0 |
| `cargo clippy -p micro-app --all-targets --features dev-control -- -D warnings` | exit 0 |
| `cargo test -p micro-app --features dev-control` | exit 0: 432 passed, 0 failed, 4 ignored |

The baseline records no failures, so there are none to clear, and there is no new one. Neither of the flaky tests named above failed in this run.
