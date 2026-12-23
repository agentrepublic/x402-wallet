# Provenance

Parts of this program are copied from
[`agentrepublic/wallet-for-agents`](https://github.com/agentrepublic/wallet-for-agents),
a wallet by the same owner under the same license. The copies are pinned to
commit `6eae3b4a8b63fec4a05748a6c20f135d9812249c` of that repository.

Every copied file is listed below with what was changed in it. A copied file
that is not listed here, or a change that is not described, is a mistake in
this table.

| File | Changes against the source |
|---|---|
| `LICENSE-APACHE` | none |
| `LICENSE-MIT` | none |
| `.gitignore` | none |
| `Cargo.toml` | package name, version, description and repository; the dependencies that only the commands not yet ported use (`alloy-consensus`, `alloy-signer`, `ureq`) and the crates.io keywords and categories are left out |
| `Cargo.lock` | pruned by Cargo to the packages that the remaining dependencies need; every package has the same version and checksum as in the source lock file |
| `build.rs` | names of the two environment variables that carry the target and the commit |
| `src/main.rs` | crate name |
| `src/lib.rs` | crate name and environment variable names; only the `cli`, `keys` and `output` modules, and the new `chains` module; the revision of the x402 specification in `build_info` is new |
| `src/output.rs` | error codes cut to `USAGE`, `INTERNAL`, `IO_ERROR`, `NO_WALLET` and `INVALID_KEY`, warning codes to `INSECURE_PERMISSIONS`; `node_message` and `token_symbol` replaced by `foreign_text`, which also replaces control characters; tests adapted |
| `src/cli.rs` | only the `init`, `address`, `version`, `schema` and `help` commands; the other commands, the `--chain`, `--rpc` and `--timeout` flags and their helpers are left out; the data directory defaults to `$HOME/.x402-wallet`; `address` takes no flag of its own, makes no network request, and prints the networks with their USDC contracts and a note on what to send; program name and a new description of the program; the text of `schema` says networks, not chains; `shown_argument` hides keys and URL secrets, as in the source; `help` with an unknown command name hides a URL before it puts the name in quotes (new `shown_name`), because a quote is valid inside a URL and would end the hiding too early, which the source does not do; `version` prints the x402 specification revision; `schema` lists no networks and no limits yet; `parse_limit` is new, `parse_amount` and `parse_address` are unchanged in behavior; the unit tests of `parse_amount` have five more cases (`+1`, `0x10`, `0b1`, `1_000`, `1.5_0`), and a unit test of `parse_limit` is new |
| `tests/cli.rs` | program name; tests adapted to the commands and codes of this build; the `x402_spec` field, the empty `networks` and `limits` of `schema`, URL secrets in usage errors, and a URL with a quote in it given to `help` are new checks |
| `tests/common/mod.rs` | program name; the helpers that only the commands not yet ported use are left out; the comment of `PROXY_VARIABLES` no longer says the binary has an HTTP client; a call with `ok: false` must now exit with code 1, where the source accepts any non-zero code |
| `deny.toml` | none |
| `src/keys.rs` | name of the key variable; the signing of transactions (`WalletSigner`, `signer`) and `is_wallet_key` are left out, with the unit test of the signer; the buffers that hold the key are zeroed when dropped, for which `zeroize` is a direct dependency; `init` accepts a relative data directory of one component when called as a library function |
| `tests/keys.rs` | program name and key variable; the tests of sends, of token and transaction commands, and of the key given as a transaction hash are left out, with the sends inside the test that the key is never printed; the test that `address` makes no network request counts connections at a local listener instead of a stub node, and has no network command to compare with yet; checks of the networks and the funding note of `address`, and that a missing wallet creates no directory, are new |
| `.github/workflows/ci.yml` | the steps that install a local node for the wallet tests, and the variable with its version, are left out |
| `.github/workflows/release.yml` | program and repository names |
