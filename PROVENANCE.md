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
| `Cargo.toml` | package name, version, description and repository; the dependencies that only the commands not yet ported use (`alloy-consensus`, `alloy-signer`) and the crates.io keywords and categories are left out; `zeroize` is a new direct dependency; the comment on `ureq` is new |
| `Cargo.lock` | pruned by Cargo to the packages that the remaining dependencies need; every package has the same version and checksum as in the source lock file |
| `build.rs` | names of the two environment variables that carry the target and the commit |
| `src/main.rs` | crate name |
| `src/lib.rs` | crate name and environment variable names; only the `chains`, `cli`, `keys`, `output` and `rpc` modules, and the new `usdc` module; the revision of the x402 specification in `build_info` is new |
| `src/output.rs` | error codes cut to `USAGE`, `INTERNAL`, `IO_ERROR`, `NO_WALLET`, `INVALID_KEY`, `INVALID_AMOUNT`, `INVALID_ADDRESS`, `RPC_UNAVAILABLE` and `WRONG_CHAIN`, with `UNKNOWN_NETWORK` in place of `UNKNOWN_CHAIN`; warning codes to `INSECURE_PERMISSIONS`; `node_message` and `token_symbol` replaced by `foreign_text`, which also replaces control characters; `text_of_node` takes the place of `hide_rpc_url`: when the URL of an endpoint has more than a scheme, a host and a port, the text of the node is not shown at all, where the source cuts the parts of the URL out of it; `rpc_host` and `Failure::body` are new and hold what the source repeats in several places; tests adapted |
| `src/cli.rs` | only the `init`, `address`, `balance`, `version`, `schema` and `help` commands; the other commands and their helpers are left out; `--network` takes the place of `--chain` and names only the networks of the table, also with `--rpc`; `balance` reads USDC only, has no `--token`, asks every network without `--network`, checks every flag before the first request, reports exposed permissions, and gives `RPC_UNAVAILABLE` when no network answers; the data directory defaults to `$HOME/.x402-wallet`; `address` takes no flag of its own, makes no network request, and prints the networks with their USDC contracts and a note on what to send; program name and a new description of the program; the text of `schema` says networks, not chains; `shown_argument` hides keys and URL secrets, as in the source; `help` with an unknown command name hides a URL before it puts the name in quotes (new `shown_name`), because a quote is valid inside a URL and would end the hiding too early, which the source does not do; `version` prints the x402 specification revision; `schema` lists the networks with the EIP-712 domain of USDC, and no limits yet; `parse_limit` is new, `parse_amount` and `parse_address` are unchanged in behavior; the unit tests of `parse_amount` have five more cases (`+1`, `0x10`, `0b1`, `1_000`, `1.5_0`), and a unit test of `parse_limit` is new |
| `tests/cli.rs` | program name; tests adapted to the commands and codes of this build; the `x402_spec` field, the `networks` and the empty `limits` of `schema`, URL secrets in usage errors, and a URL with a quote in it given to `help` are new checks |
| `tests/common/mod.rs` | program name; name of the key variable; the helpers of the local test node are left out; `command` also removes `NO_PROXY` and `no_proxy`; a call with `ok: false` must now exit with code 1, where the source accepts any non-zero code |
| `deny.toml` | none |
| `src/chains.rs` | two networks, Base and Base Sepolia, with the USDC contract, its EIP-712 domain, the endpoints and the explorer; fee models, other tokens and networks outside the table are left out; a network is named only by its name or its CAIP-2 identifier; `domain_separator` is new; the source `Network` is `Route` here, and its debug form names the network instead of printing the whole row; tests adapted |
| `src/rpc.rs` | requests are grouped into sets (`Client::read_set`, `Reader`): a set comes from one endpoint, and a failure of any read repeats the whole set at the next one; contract calls name the block by its hash; every JSON-RPC error moves on, also a revert, which the source takes for an answer; the sending of transactions, `search`, `call_at` for an endpoint and the parsing of 256-bit quantities are left out; data with a second `0x` is refused; text of a node goes through `text_of_node` and `foreign_text`; an `error` of null beside a result is ignored; tests adapted |
| `src/usdc.rs` | from `src/erc20.rs`: only the balance of USDC and its amount object; an answer that is not exactly one word is refused, where the source reads the first word of a longer one |
| `tests/common/stub.rs` | `Usdc`, the state of a USDC contract that answers only calls at its newest block hash, is new |
| `tests/balance.rs` | from `tests/chains.rs`: the tests of `balance`, on stub endpoints instead of a local node; new checks of the block hash, of the endpoints of both networks in order, of the flags, of the wallet key, of an access key that a node repeats in another form, and of exposed permissions |
| `tests/rpc.rs` | the tests of the order of endpoints, for sets of reads; the tests of transactions are left out; new checks of `-32001`, of an unreadable or too large answer, of the deadline, and of what a later set asks |
| `examples/live_check.rs` | the dry run of `send` is left out; the name, version and domain separator of USDC, and a read at the hash of the safe block at every endpoint, are new; answers are compared in their ABI encoding |
| `.github/workflows/live-check.yml` | the comment that says what is checked |
| `src/keys.rs` | name of the key variable; the signing of transactions (`WalletSigner`, `signer`) and `is_wallet_key` are left out, with the unit test of the signer; the buffers that hold the key are zeroed when dropped, for which `zeroize` is a direct dependency; `init` accepts a relative data directory of one component when called as a library function |
| `tests/keys.rs` | program name and key variable; the tests of sends, of token and transaction commands, and of the key given as a transaction hash are left out, with the sends inside the test that the key is never printed; the test that `address` makes no network request counts connections at a local listener instead of a stub node, and compares with `balance`; checks of the networks and the funding note of `address`, and that a missing wallet creates no directory, are new |
| `.github/workflows/ci.yml` | the steps that install a local node for the wallet tests, and the variable with its version, are left out |
| `.github/workflows/release.yml` | program and repository names |
