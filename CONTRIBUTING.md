# Contributing

Run these checks before opening a pull request:

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

Use [Conventional Commits](https://www.conventionalcommits.org/) for commit messages. Keep one area of change per commit.

Contributions are accepted under AGPL-3.0-only.
