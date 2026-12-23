//! Checks the network table against the live networks, read-only. Every RPC
//! endpoint must report the chain id of its row and answer
//! `authorizationState` at the hash of its `safe` block. Every USDC contract
//! must answer `symbol()`, `decimals()`, `name()`, `version()` and
//! `DOMAIN_SEPARATOR()` as the row says; the domain separator is computed
//! from the row. A check without a usable answer is retried after 10, 30 and
//! 60 seconds.
//!
//! Exit codes:
//!
//! - 0: every check gives what is expected.
//! - 1: at least one answer differs from the table (`MISMATCH`). The line of
//!   each such check says what differs; fix the table now.
//! - 2: nothing differs, but at least one check got no usable answer even
//!   after the retries (`UNCHECKED`). Run again; when the same endpoint
//!   stays unchecked in two runs in a row, replace it.
//!
//! Run with: cargo run --locked --example live_check

use std::process::ExitCode;
use std::thread::sleep;
use std::time::{Duration, Instant};

use alloy_primitives::{Address, B256, U256, keccak256};
use x402_wallet::chains::{NETWORKS, Network, Route, USDC_DECIMALS, USDC_SYMBOL};
use x402_wallet::rpc::{BlockTag, RpcError};
use x402_wallet::usdc;

/// An address that signs nothing, so none of its authorizations is used.
const NOBODY: Address = Address::repeat_byte(0x11);

/// The pauses before the second, third and fourth attempt of a check that
/// got no usable answer. A rate limit of a public endpoint can last longer
/// than a few seconds.
const PAUSES: [Duration; 3] = [
    Duration::from_secs(10),
    Duration::from_secs(30),
    Duration::from_secs(60),
];

/// The outcome of one check.
enum Outcome {
    Matches,
    /// An answer differs from the table; it is not retried.
    Mismatch(String),
    /// No usable answer this time.
    Unreachable(String),
}

/// The counts of checks that differ from the table and of checks without a
/// usable answer.
#[derive(Default)]
struct Totals {
    mismatches: u32,
    unchecked: u32,
}

fn main() -> ExitCode {
    let mut totals = Totals::default();
    for network in NETWORKS {
        let name = network.name;
        for url in network.rpc {
            totals.report(
                &format!(
                    "{name} endpoint {url}: chain id {}, state at the safe block",
                    network.chain_id
                ),
                retried(|| endpoint_answers(network, url)),
            );
        }
        totals.report(
            &format!(
                "{name} USDC {}: symbol, decimals, domain \"{}\" version \"{}\"",
                network.usdc, network.domain_name, network.domain_version
            ),
            retried(|| contract_answers(network)),
        );
    }
    let Totals {
        mismatches,
        unchecked,
    } = totals;
    println!("{mismatches} checks differ from the table, {unchecked} checks got no usable answer");
    if mismatches > 0 {
        println!("result: MISMATCH, fix the table");
        ExitCode::from(1)
    } else if unchecked > 0 {
        println!("result: UNCHECKED, run again; replace an endpoint unchecked twice in a row");
        ExitCode::from(2)
    } else {
        println!("result: all checks passed");
        ExitCode::SUCCESS
    }
}

/// Runs `check` until it gives an answer, waiting [`PAUSES`] between
/// attempts.
fn retried(check: impl Fn() -> Outcome) -> Outcome {
    let mut pauses = PAUSES.iter();
    let mut attempt = 1;
    loop {
        match check() {
            Outcome::Unreachable(reason) => match pauses.next() {
                Some(pause) => {
                    println!(
                        "  attempt {attempt}: {reason}; retrying in {} s",
                        pause.as_secs()
                    );
                    attempt += 1;
                    sleep(*pause);
                }
                None => return Outcome::Unreachable(reason),
            },
            outcome => return outcome,
        }
    }
}

impl Totals {
    /// Prints the outcome of one check and counts it.
    fn report(&mut self, what: &str, outcome: Outcome) {
        match outcome {
            Outcome::Matches => println!("ok         {what}"),
            Outcome::Mismatch(detail) => {
                println!("MISMATCH   {what}: {detail}");
                self.mismatches += 1;
            }
            Outcome::Unreachable(reason) => {
                println!(
                    "UNCHECKED  {what}: no usable answer after {} attempts: {reason}",
                    PAUSES.len() + 1
                );
                self.unchecked += 1;
            }
        }
    }
}

fn soon() -> Instant {
    Instant::now() + Duration::from_secs(60)
}

/// The first four bytes of the hash of a function signature.
fn selector(signature: &str) -> [u8; 4] {
    keccak256(signature)[..4]
        .try_into()
        .expect("a hash has more than four bytes")
}

/// One endpoint: its chain id, which the client checks before the first
/// read, and a read at the hash of the `safe` block.
fn endpoint_answers(network: &'static Network, url: &str) -> Outcome {
    let route = Route {
        network,
        endpoints: vec![url.to_owned()],
    };
    let mut data = selector("authorizationState(address,bytes32)").to_vec();
    data.extend_from_slice(NOBODY.into_word().as_slice());
    data.extend_from_slice(B256::ZERO.as_slice());
    let state = route.client(soon()).read_set(|reader| {
        let block = reader.block_hash(BlockTag::Safe)?;
        reader.call_at(block, network.usdc_address(), &data)
    });
    match state {
        Ok(answer) if usdc::word(&answer) == Some(U256::ZERO) => Outcome::Matches,
        Ok(answer) => Outcome::Mismatch(format!(
            "authorizationState of an unused authorization is {}",
            shown(&answer)
        )),
        Err(error) => rpc_outcome(error),
    }
}

/// The USDC contract of a network against its row.
fn contract_answers(network: &'static Network) -> Outcome {
    let answers = Route::from_table(network)
        .client(soon())
        .read_set(|reader| {
            let block = reader.block_hash(BlockTag::Latest)?;
            let ask =
                |signature| reader.call_at(block, network.usdc_address(), &selector(signature));
            Ok([
                ("symbol", ask("symbol()")?, abi_string(USDC_SYMBOL)),
                ("name", ask("name()")?, abi_string(network.domain_name)),
                (
                    "version",
                    ask("version()")?,
                    abi_string(network.domain_version),
                ),
                (
                    "decimals",
                    ask("decimals()")?,
                    U256::from(USDC_DECIMALS).to_be_bytes_vec(),
                ),
                (
                    "DOMAIN_SEPARATOR",
                    ask("DOMAIN_SEPARATOR()")?,
                    network.domain_separator().to_vec(),
                ),
            ])
        });
    let answers = match answers {
        Ok(answers) => answers,
        Err(error) => return rpc_outcome(error),
    };
    let differences: Vec<String> = answers
        .iter()
        .filter(|(_, answer, expected)| answer != expected)
        .map(|(what, answer, expected)| {
            format!("{what} is {}, not {}", shown(answer), shown(expected))
        })
        .collect();
    if differences.is_empty() {
        Outcome::Matches
    } else {
        Outcome::Mismatch(differences.join("; "))
    }
}

/// The ABI encoding of a function result that is one string.
fn abi_string(text: &str) -> Vec<u8> {
    let mut data = U256::from(32).to_be_bytes_vec();
    data.extend(U256::from(text.len()).to_be_bytes_vec());
    data.extend_from_slice(text.as_bytes());
    data.resize(64 + text.len().next_multiple_of(32), 0);
    data
}

/// An answer in hexadecimal digits, cut to the length of a short string.
fn shown(answer: &[u8]) -> String {
    alloy_primitives::hex::encode_prefixed(&answer[..answer.len().min(128)])
}

fn rpc_outcome(error: RpcError) -> Outcome {
    match error {
        RpcError::WrongChain { host, reported } => {
            Outcome::Mismatch(format!("{host} reports chain id {reported}"))
        }
        RpcError::Unavailable { tried } => Outcome::Unreachable(
            tried
                .iter()
                .map(|tried| format!("{}: {}", tried.host, tried.reason))
                .collect::<Vec<_>>()
                .join("; "),
        ),
    }
}
