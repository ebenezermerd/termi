# Contributing to termi

Thank you for helping. Open an issue first for anything larger than a small fix, so the approach can be agreed.

## Branches

Use `feat/short-description` or `fix/short-description`, cut from a fresh `main`. One pull request for each separate change.

## Commits

One logical change in each commit. The message is one short sentence that says what the commit does, for example `show the port on server cards`.

## Pull requests

Fill in every part of the template. Write the test steps so that someone new can follow them.

## Before you push

```bash
cargo fmt --check
```

```bash
cargo clippy --all-targets -- -D warnings
```

```bash
cargo test
```

## Design rules

* A drawing never pretends to know something it does not.
* The accent colour is only for what is happening now, what failed and what needs the user.
* Every state must be clear without colour.
