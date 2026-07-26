# phantomata

A flexible, **type-state** finite state machine for Rust — **`no_std`/embedded
friendly** and **async-ready**, with full flexibility and compile-time safety at
the same time.

This is a Cargo workspace:

- [`crates/phantomata`](crates/phantomata) — the library. See its
  [README](crates/phantomata/README.md) for the full documentation and examples.
- [`crates/phantomata-macros`](crates/phantomata-macros) — the procedural macros
  behind the `define_fsm!` / `define_fsm_async!` DSL (a host-only build
  dependency; it never reaches your embedded binary).

```toml
[dependencies]
phantomata = "0.1"
```

## License

Licensed under the MIT license.
