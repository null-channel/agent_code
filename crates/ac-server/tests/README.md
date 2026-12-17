# Server integration tests

Each suite has one `main.rs` so Cargo links the server and its dependencies
once per suite. Add new cases to a module in `api`, `projects`, `sessions` or
`workspaces`. For a new module, declare it in that suite's `main.rs`.
A top-level `tests/*.rs` file would create another executable.

Run a suite or filter it by module from the workspace root.

```sh
cargo test -p ac-server --test workspaces
cargo test -p ac-server --test workspaces git_push::
```

Tests within a suite can run concurrently. Keep mutable state and temporary
files local to each test.
