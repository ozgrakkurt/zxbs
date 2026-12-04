// Regular tests must be compiled with panic=abort, like release builds, so a
// failing assertion aborts instead of unwinding. libtest only supports that on
// nightly via `-Z panic-abort-tests` (enabled in .cargo/config.toml); stable
// Cargo silently ignores the test profile's `panic` setting. The nightly
// toolchain is pinned in rust-toolchain.toml.
//
// This assertion fails the build when the suite is compiled without the flag,
// for example by overriding the toolchain with `cargo +stable test`.
#[test]
fn tests_are_built_with_panic_abort() {
    // Evaluate at compile time so a toolchain override that drops
    // `-Z panic-abort-tests` fails the build instead of only failing this test.
    const {
        assert!(
            cfg!(panic = "abort"),
            "tests must be built with panic=abort; use the pinned nightly toolchain \
             from rust-toolchain.toml, which enables -Z panic-abort-tests in \
             .cargo/config.toml"
        )
    }
}
