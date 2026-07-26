//! Compile-fail tests for the macro's compile-time validation.
//!
//! These assert on exact compiler output, which drifts between `rustc` versions,
//! so they are opt-in: run them with
//!
//! ```sh
//! RUN_UI_TESTS=1 cargo test --test ui --all-features
//! ```
//!
//! and regenerate the expected `.stderr` after a toolchain bump with
//! `RUN_UI_TESTS=1 TRYBUILD=overwrite cargo test --test ui --all-features`.

#[test]
fn ui() {
    if std::env::var_os("RUN_UI_TESTS").is_none() {
        eprintln!("skipping UI tests; set RUN_UI_TESTS=1 to run them");
        return;
    }
    let t = trybuild::TestCases::new();
    t.compile_fail("tests/ui/*.rs");
}
