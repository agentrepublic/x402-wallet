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
| `Cargo.toml` | package name, version, description and repository; the dependencies that only the wallet commands use (`alloy-consensus`, `alloy-signer`, `alloy-signer-local`, `ureq`) and the crates.io keywords and categories are left out |
| `Cargo.lock` | pruned by Cargo to the packages that the remaining dependencies need; every package has the same version and checksum as in the source lock file |
| `build.rs` | names of the two environment variables that carry the target and the commit |
| `src/main.rs` | crate name |
| `src/lib.rs` | crate name and environment variable names; only the `cli` and `output` modules; the revision of the x402 specification in `build_info` is new |
| `src/output.rs` | error codes cut to `USAGE` and `INTERNAL`, no warning codes; `node_message` and `token_symbol` replaced by `foreign_text`, which also replaces control characters; tests adapted |
| `src/cli.rs` | only the `version`, `schema` and `help` commands; the other commands, the `--home`, `--chain`, `--rpc` and `--timeout` flags and their helpers are left out; program name and a new description of the program; the text of `schema` says networks, not chains; `shown_argument` hides only URL secrets; `help` with an unknown command name hides a URL before it puts the name in quotes (new `shown_name`), because a quote is valid inside a URL and would end the hiding too early, which the source does not do; `version` prints the x402 specification revision; `schema` lists no networks and no limits yet; `parse_limit` is new, `parse_amount` and `parse_address` are unchanged in behavior; the unit tests of `parse_amount` have five more cases (`+1`, `0x10`, `0b1`, `1_000`, `1.5_0`), and a unit test of `parse_limit` is new |
| `tests/cli.rs` | program name; tests adapted to the remaining commands and codes; the `x402_spec` field, the empty `networks` and `limits` of `schema`, URL secrets in usage errors, and a URL with a quote in it given to `help` are new checks |
| `tests/common/mod.rs` | program name; the helpers that only the wallet commands use are left out; a call with `ok: false` must now exit with code 1, where the source accepts any non-zero code |
| `deny.toml` | the ignored advisory is left out, because no crate of this build matches it and the check fails on an ignore that matches nothing; a comment names the advisory and says when to restore the ignore |
| `.github/workflows/ci.yml` | the steps that install a local node for the wallet tests, and the variable with its version, are left out |
| `.github/workflows/release.yml` | program and repository names |
