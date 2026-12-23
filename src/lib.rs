//! `x402-wallet`: a command-line wallet for AI agents that pays x402
//! resources in USDC on Base.
//!
//! The binary prints exactly one JSON envelope per call; see [`output`].

pub mod chains;
pub mod cli;
pub mod keys;
pub mod output;
pub mod rpc;
pub mod usdc;

/// Facts about this build, recorded at compile time.
pub mod build_info {
    /// The package version.
    pub const VERSION: &str = env!("CARGO_PKG_VERSION");

    /// The target triple the binary was built for.
    pub const TARGET: &str = env!("X402_WALLET_TARGET");

    /// The revision of the x402 specification this build follows.
    pub const X402_SPEC: &str = "x402-foundation/x402@5a74911";

    const COMMIT: &str = env!("X402_WALLET_COMMIT");

    /// The Git commit the binary was built from, or `None` when the build
    /// did not run in a Git checkout of this package (for example, from
    /// crates.io).
    pub fn commit() -> Option<&'static str> {
        (!COMMIT.is_empty()).then_some(COMMIT)
    }
}
