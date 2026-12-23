//! Command-line parsing and the commands of this build.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use alloy_primitives::{Address, U256};
use clap::error::ErrorKind;
use clap::parser::ValueSource;
use clap::{Arg, ArgAction, ArgMatches, Command};
use serde_json::{Value, json};

use crate::build_info;
use crate::chains::{self, NETWORKS, Network, Route, USDC_DECIMALS};
use crate::keys::{self, KeyError, Wallet};
use crate::output::{self, ErrorCode, Failure, Response, Warning, WarningCode};
use crate::rpc::RpcError;
use crate::usdc;

const NAME: &str = "x402-wallet";

/// What `--help` and `schema` show as the default of `--home`.
const DEFAULT_HOME: &str = "$HOME/.x402-wallet";

/// The name of the data directory inside `HOME`.
const HOME_DIR_NAME: &str = ".x402-wallet";

/// The note of `address` on what to send to the wallet.
const FUNDING_NOTE: &str = "Send only USDC on Base. ETH is not needed.";

/// The time of a whole call, in seconds, when `--timeout` is not given.
const DEFAULT_TIMEOUT_SECS: &str = "90";

/// The longest `--timeout`, in seconds: one day.
const MAX_TIMEOUT_SECS: u64 = 86_400;

/// How often a waiting call reads the balance again.
const POLL_PERIOD: Duration = Duration::from_secs(3);

/// The hint of `RPC_UNAVAILABLE`.
const RPC_HINT: &str = "pass your own endpoint with --rpc URL";

fn network_arg() -> Arg {
    Arg::new("network")
        .long("network")
        .value_name("N")
        .help("The network: base, base-sepolia, eip155:8453 or eip155:84532")
}

fn rpc_arg() -> Arg {
    Arg::new("rpc")
        .long("rpc")
        .value_name("URL")
        .requires("network")
        .help("An http or https RPC endpoint that replaces the endpoints of the network")
}

fn timeout_arg() -> Arg {
    Arg::new("timeout")
        .long("timeout")
        .value_name("SEC")
        .default_value(DEFAULT_TIMEOUT_SECS)
        .value_parser(clap::value_parser!(u64).range(1..=MAX_TIMEOUT_SECS))
        .help("The time of the whole call in seconds, 1 to 86400")
}

/// The command-line definition. `--help` and `schema` are both generated
/// from it, so they describe the same flags.
pub fn command() -> Command {
    Command::new(NAME)
        .about(
            "A wallet for AI agents that pays x402 resources in USDC on Base. \
             Every call prints one JSON object to stdout.",
        )
        .disable_version_flag(true)
        .disable_help_subcommand(true)
        .arg(
            Arg::new("version")
                .long("version")
                .action(ArgAction::SetTrue)
                .help("Print the version; the same as the version command"),
        )
        .arg(
            Arg::new("home")
                .long("home")
                .value_name("DIR")
                .global(true)
                .default_value(DEFAULT_HOME)
                .help("The data directory, which holds the key file"),
        )
        .subcommand(Command::new("init").about(format!(
            "Create the wallet key unless it exists, and print its address. \
             With {} set, use that key and create nothing",
            keys::KEY_ENV
        )))
        .subcommand(Command::new("address").about(format!(
            "Print the address of the wallet key: {} if set, otherwise the key file, \
             and the networks and USDC contracts to fund it on. Makes no network request",
            keys::KEY_ENV
        )))
        .subcommand(
            Command::new("balance")
                .about("Print the USDC balance of the wallet: without --network, on every network")
                .arg(network_arg())
                .arg(
                    Arg::new("wait")
                        .long("wait")
                        .action(ArgAction::SetTrue)
                        .requires_all(["network", "min"])
                        .help("Wait until the balance reaches --min, or --timeout runs out"),
                )
                .arg(
                    Arg::new("min")
                        .long("min")
                        .value_name("AMOUNT")
                        .requires_all(["network", "wait"])
                        .allow_hyphen_values(true)
                        .help("The balance to wait for, in USDC, such as 1.5"),
                )
                .arg(rpc_arg())
                .arg(timeout_arg()),
        )
        .subcommand(
            Command::new("version").about("Print the version, target and commit of this build"),
        )
        .subcommand(Command::new("schema").about(
            "Print a machine-readable description of commands, flags, error codes, warnings and networks",
        ))
        .subcommand(
            Command::new("help")
                .about("Print the help of the program or of one command")
                .arg(
                    Arg::new("command")
                        .value_name("COMMAND")
                        .help("The command to describe"),
                ),
        )
}

/// Parses the arguments, including the program name, and runs the command.
pub fn run<I, T>(args: I) -> Response
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    let matches = match command().try_get_matches_from(args) {
        Ok(matches) => matches,
        Err(error) => return parse_failure(&error),
    };
    let version_flag = matches.get_flag("version");
    match (matches.subcommand(), version_flag) {
        (Some(("version", _)), false) | (None, true) => Response::success(version()),
        (Some(("schema", _)), false) => Response::success(schema()),
        (Some(("init", sub)), false) => wallet_command(sub, keys::init, true),
        (Some(("address", sub)), false) => address(sub),
        (Some(("balance", sub)), false) => balance(sub),
        (Some(("help", help_matches)), false) => help(
            help_matches
                .get_one::<String>("command")
                .map(String::as_str),
        ),
        (None, false) => Response::failure(Failure::new(
            ErrorCode::Usage,
            "no command given",
            format!("run: {NAME} schema"),
        )),
        (Some(_), true) => Response::failure(Failure::new(
            ErrorCode::Usage,
            "--version cannot be combined with a command",
            format!("run: {NAME} version"),
        )),
        (Some((other, _)), false) => {
            // Every subcommand of `command()` has an arm above; clap rejects
            // names that are not subcommands before this point.
            Response::failure(Failure::new(
                ErrorCode::Internal,
                format!("command {other} has no handler"),
                "",
            ))
        }
    }
}

/// The help of the program, or of `name` when given. It is the same text
/// that `--help` prints.
fn help(name: Option<&str>) -> Response {
    let mut root = command();
    root.build();
    let text = match name {
        None => root.render_help(),
        Some(name) => match root.find_subcommand_mut(name) {
            Some(sub) => sub.render_help(),
            None => {
                return Response::failure(Failure::new(
                    ErrorCode::Usage,
                    // The name is an argument; it may be an RPC URL with an access key.
                    // A URL is hidden before the quotes go around it, because a quote
                    // is valid inside a URL and would end the hiding too early.
                    shown_argument(&format!("unknown command '{}'", shown_name(name))),
                    format!("run: {NAME} help"),
                ));
            }
        },
    };
    Response::success(json!({ "help": text.to_string() }))
}

fn parse_failure(error: &clap::Error) -> Response {
    let rendered = error.to_string();
    if error.kind() == ErrorKind::DisplayHelp {
        return Response::success(json!({ "help": rendered }));
    }
    let first_line = rendered.lines().next().unwrap_or_default();
    let message = first_line.strip_prefix("error: ").unwrap_or(first_line);
    Response::failure(Failure::new(
        ErrorCode::Usage,
        // The message repeats arguments; one may be an RPC URL with an
        // access key, passed by mistake.
        shown_argument(message),
        format!("run: {NAME} --help"),
    ))
}

/// Text from the command line as a message may repeat it: without keys and
/// without the path, query or user part of URLs.
fn shown_argument(text: &str) -> String {
    keys::hide_keys(&output::hide_urls(text))
}

/// The name given to `help`, with a URL reduced to its scheme and host.
fn shown_name(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        output::rpc_endpoint_for_display(name).unwrap_or_else(|| "<url>".to_owned())
    } else {
        name.to_owned()
    }
}

/// Runs `init` or `address`: both take the data directory and the key
/// variable, and print the same fields; `init` also prints `created`.
fn wallet_command(
    matches: &ArgMatches,
    action: fn(&Path, Option<OsString>) -> Result<Wallet, KeyError>,
    report_created: bool,
) -> Response {
    match wallet_data(matches, action, report_created) {
        Ok(response) => response,
        Err(failure) => Response::failure(failure),
    }
}

fn wallet_data(
    matches: &ArgMatches,
    action: fn(&Path, Option<OsString>) -> Result<Wallet, KeyError>,
    report_created: bool,
) -> Result<Response, Failure> {
    let home = home(matches)?;
    let wallet = action(&home, std::env::var_os(keys::KEY_ENV)).map_err(key_failure)?;
    let mut data = json!({
        "address": wallet.address,
        "home": home.to_str(),
        "key_source": wallet.source.name(),
    });
    if report_created {
        data["created"] = json!(wallet.created);
    }
    let mut response = Response::success(data);
    response.warnings = permission_warnings(&wallet);
    Ok(response)
}

fn permission_warnings(wallet: &Wallet) -> Vec<Warning> {
    wallet
        .exposed
        .iter()
        .map(|exposed| Warning {
            code: WarningCode::InsecurePermissions,
            message: format!(
                "{path} can be accessed by other users; run: chmod {mode:o} {quoted}",
                path = exposed.path.display(),
                mode = exposed.private_mode,
                quoted = shell_quote(&exposed.path.display().to_string()),
            ),
        })
        .collect()
}

/// `address`: the fields of [`wallet_data`], the networks with their USDC
/// contracts, and what to send. Reads only the key; no network request.
fn address(matches: &ArgMatches) -> Response {
    let mut response = match wallet_data(matches, keys::load, false) {
        Ok(response) => response,
        Err(failure) => return Response::failure(failure),
    };
    if let Ok(data) = &mut response.result {
        let networks: Vec<Value> = NETWORKS
            .iter()
            .map(|network| {
                json!({
                    "network": network.caip2(),
                    "chain_id": network.chain_id,
                    "usdc": network.usdc,
                })
            })
            .collect();
        data["networks"] = json!(networks);
        data["funding_note"] = json!(FUNDING_NOTE);
    }
    response
}

/// `balance`: checks the arguments and the wallet before any request.
fn balance(matches: &ArgMatches) -> Response {
    match balance_request(matches) {
        Ok(request) => {
            let deadline = deadline(matches);
            let mut response = match (request.route, request.min) {
                (Some(route), Some(min)) => wait_for_balance(&route, request.owner, min, deadline),
                (Some(route), None) => balance_on(&route, request.owner, deadline),
                (None, _) => {
                    let routes: Vec<Route> = NETWORKS.iter().map(Route::from_table).collect();
                    balances(&routes, request.owner, deadline)
                }
            };
            response.warnings.extend(request.warnings);
            response
        }
        Err(failure) => Response::failure(failure),
    }
}

/// What a call of `balance` asks for.
struct BalanceRequest {
    /// The network and its endpoints; `None` for every network.
    route: Option<Route>,
    /// The balance to wait for, in minimal units; `None` without `--wait`.
    min: Option<U256>,
    owner: Address,
    warnings: Vec<Warning>,
}

fn balance_request(matches: &ArgMatches) -> Result<BalanceRequest, Failure> {
    let route = route(matches)?;
    let min = match matches.get_one::<String>("min") {
        Some(text) => Some(parse_amount(text, USDC_DECIMALS).ok_or_else(|| {
            Failure::new(
                ErrorCode::InvalidAmount,
                format!(
                    "--min must be a number above zero, such as 1.5, with at most \
                     {USDC_DECIMALS} digits after the point"
                ),
                "write digits with an optional point; no sign, exponent, spaces or commas",
            )
        })?),
        None => None,
    };
    let home = home(matches)?;
    let wallet = keys::load(&home, std::env::var_os(keys::KEY_ENV)).map_err(key_failure)?;
    let owner = parse_address(&wallet.address).ok_or_else(|| {
        Failure::new(
            ErrorCode::Internal,
            "the wallet address could not be read back",
            "",
        )
    })?;
    Ok(BalanceRequest {
        route,
        min,
        owner,
        warnings: permission_warnings(&wallet),
    })
}

/// The network and endpoints that `--network` and `--rpc` name, or `None`
/// without `--network`.
fn route(matches: &ArgMatches) -> Result<Option<Route>, Failure> {
    let Some(text) = matches.get_one::<String>("network") else {
        return Ok(None);
    };
    let network = chains::parse(text).ok_or_else(|| {
        let known: Vec<&str> = NETWORKS.iter().map(|network| network.name).collect();
        Failure::new(
            ErrorCode::UnknownNetwork,
            shown_argument(&format!("unknown network '{}'", shown_name(text))),
            format!("known networks: {}", known.join(", ")),
        )
    })?;
    let mut route = Route::from_table(network);
    if let Some(url) = matches.get_one::<String>("rpc") {
        if output::rpc_endpoint_for_display(url).is_none() {
            return Err(Failure::new(
                ErrorCode::Usage,
                "--rpc must be an http or https URL with a host",
                format!("run: {NAME} balance --help"),
            ));
        }
        route.endpoints = vec![url.clone()];
    }
    Ok(Some(route))
}

/// The deadline of the whole call, from `--timeout`.
fn deadline(matches: &ArgMatches) -> Instant {
    let seconds = matches
        .get_one::<u64>("timeout")
        .copied()
        .expect("--timeout has a default value");
    Instant::now() + Duration::from_secs(seconds)
}

/// The failure of reading `network`.
fn rpc_failure(network: &Network, error: RpcError) -> Failure {
    match error {
        RpcError::Unavailable { tried } => {
            let mut failure = Failure::new(
                ErrorCode::RpcUnavailable,
                format!("no RPC endpoint of {} gave a usable answer", network.name),
                RPC_HINT,
            );
            let tried: Vec<Value> = tried
                .into_iter()
                .map(|tried| json!({"host": tried.host, "reason": tried.reason}))
                .collect();
            failure.details.insert("tried".to_owned(), json!(tried));
            failure
        }
        RpcError::WrongChain { host, reported } => {
            let mut failure = Failure::new(
                ErrorCode::WrongChain,
                format!(
                    "the RPC endpoint {host} serves chain {reported}, not {} ({})",
                    network.chain_id, network.name
                ),
                "pass an endpoint of this network with --rpc URL, or the matching --network",
            );
            failure.details.insert("host".to_owned(), json!(host));
            failure
                .details
                .insert("reported_chain_id".to_owned(), json!(reported));
            failure
        }
    }
}

/// The entry of a network in an answer of `balance`.
fn balance_entry(network: &Network, units: U256) -> Value {
    json!({"network": network.caip2(), "balance": usdc::amount(network, units)})
}

/// The balance on one network.
fn balance_on(route: &Route, owner: Address, deadline: Instant) -> Response {
    match usdc::balance(&mut route.client(deadline), route.network, owner) {
        Ok(units) => Response::success(json!({
            "address": owner.to_checksum(None),
            "networks": [balance_entry(route.network, units)],
        })),
        Err(error) => Response::failure(rpc_failure(route.network, error)),
    }
}

/// The balances on several networks, read at the same time. A network that
/// fails gets `error` instead of `balance`; the call fails only when every
/// network fails.
pub fn balances(routes: &[Route], owner: Address, deadline: Instant) -> Response {
    let results: Vec<Result<U256, RpcError>> = std::thread::scope(|scope| {
        let reads: Vec<_> = routes
            .iter()
            .map(|route| {
                scope
                    .spawn(move || usdc::balance(&mut route.client(deadline), route.network, owner))
            })
            .collect();
        reads
            .into_iter()
            .map(|read| {
                read.join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
            })
            .collect()
    });
    let any_answer = results.iter().any(Result::is_ok);
    let entries: Vec<Value> = routes
        .iter()
        .zip(results)
        .map(|(route, result)| match result {
            Ok(units) => balance_entry(route.network, units),
            Err(error) => json!({
                "network": route.network.caip2(),
                "error": rpc_failure(route.network, error).body(),
            }),
        })
        .collect();
    if any_answer {
        return Response::success(json!({
            "address": owner.to_checksum(None),
            "networks": entries,
        }));
    }
    let mut failure = Failure::new(
        ErrorCode::RpcUnavailable,
        "no network gave a balance; details.networks has the reason of each",
        "pass your own endpoint with --network N --rpc URL",
    );
    failure
        .details
        .insert("networks".to_owned(), json!(entries));
    Response::failure(failure)
}

/// Sleeps until the next poll. Returns `false` when the deadline has
/// passed, so that no new request starts.
fn pause(deadline: Instant) -> bool {
    std::thread::sleep(POLL_PERIOD.min(deadline.saturating_duration_since(Instant::now())));
    Instant::now() < deadline
}

/// `balance --wait`: reads the balance until it reaches `min` or the
/// deadline passes. A failed read does not end the wait; the call fails with
/// `RPC_UNAVAILABLE` only when no read gave a balance. An endpoint of
/// another chain ends it at once.
fn wait_for_balance(route: &Route, owner: Address, min: U256, deadline: Instant) -> Response {
    let network = route.network;
    let mut client = route.client(deadline);
    let answer = |units: U256| {
        Response::success(json!({
            "address": owner.to_checksum(None),
            "networks": [balance_entry(network, units)],
            "wait": {"reached": units >= min, "min": usdc::amount(network, min)},
        }))
    };
    let mut last = usdc::balance(&mut client, network, owner);
    loop {
        match last {
            Ok(units) if units >= min => return answer(units),
            Err(error @ RpcError::WrongChain { .. }) => {
                return Response::failure(rpc_failure(network, error));
            }
            Ok(_) | Err(RpcError::Unavailable { .. }) => {}
        }
        if !pause(deadline) {
            return match last {
                Ok(units) => answer(units),
                Err(error) => Response::failure(rpc_failure(network, error)),
            };
        }
        match usdc::balance(&mut client, network, owner) {
            // A balance that was read stays the last known one.
            Err(RpcError::Unavailable { .. }) if last.is_ok() => {}
            next => last = next,
        }
    }
}

/// `text` as one shell word: in single quotes, each `'` written as `'\''`.
fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// The absolute data directory: `--home`, or `$HOME/.x402-wallet`.
fn home(matches: &ArgMatches) -> Result<PathBuf, Failure> {
    let given = match matches.value_source("home") {
        Some(ValueSource::CommandLine) => matches.get_one::<String>("home").cloned(),
        _ => None,
    };
    let path = match given {
        Some(text) if text.is_empty() => {
            return Err(Failure::new(
                ErrorCode::Usage,
                "--home is empty",
                format!("run: {NAME} --help"),
            ));
        }
        Some(text) => PathBuf::from(text),
        None => match std::env::var("HOME") {
            Ok(home) if !home.is_empty() => PathBuf::from(home).join(HOME_DIR_NAME),
            _ => {
                return Err(Failure::new(
                    ErrorCode::Usage,
                    "HOME is not set, and --home is not given",
                    "pass the data directory with --home DIR",
                ));
            }
        },
    };
    let absolute = std::path::absolute(&path).map_err(|error| {
        Failure::new(
            ErrorCode::IoError,
            format!("cannot make {} absolute: {error}", path.display()),
            "",
        )
    })?;
    if absolute.to_str().is_none() {
        return Err(Failure::new(
            ErrorCode::Usage,
            "the data directory path is not valid UTF-8",
            "pass the data directory with --home DIR",
        ));
    }
    Ok(absolute)
}

/// The failure of a call that could not get the wallet key. No message
/// holds the key or any part of it.
pub fn key_failure(error: KeyError) -> Failure {
    match error {
        KeyError::NoWallet { file } => Failure::new(
            ErrorCode::NoWallet,
            format!(
                "there is no wallet key: {} is not set and {} does not exist",
                keys::KEY_ENV,
                file.display()
            ),
            format!("run: {NAME} init"),
        ),
        KeyError::InvalidKeyInEnv => Failure::new(
            ErrorCode::InvalidKey,
            format!("{} is set but does not hold a valid key", keys::KEY_ENV),
            "a key is 64 hexadecimal digits, with or without 0x, of a valid secp256k1 private key",
        ),
        KeyError::InvalidKeyInFile { file } => Failure::new(
            ErrorCode::InvalidKey,
            format!("{} does not hold a valid key", file.display()),
            "a key is 64 hexadecimal digits, with or without 0x, of a valid secp256k1 private key",
        ),
        KeyError::Io {
            action,
            path,
            error,
        } => {
            let hint = if action == keys::CREATE_HOME && error.kind() == io::ErrorKind::NotFound {
                "create the parent directory first; only the last directory of the path is created"
            } else {
                ""
            };
            Failure::new(
                ErrorCode::IoError,
                format!("cannot {action} {}: {error}", path.display()),
                hint,
            )
        }
    }
}

fn version() -> Value {
    json!({
        "version": build_info::VERSION,
        "target": build_info::TARGET,
        "commit": build_info::commit(),
        "x402_spec": build_info::X402_SPEC,
    })
}

/// The machine-readable description of this build.
pub fn schema() -> Value {
    let mut root = command();
    root.build();
    let commands: Vec<Value> = root
        .get_subcommands()
        .map(|sub| {
            json!({
                "name": sub.get_name(),
                "about": sub.get_about().map(ToString::to_string).unwrap_or_default(),
                "flags": flags(sub),
            })
        })
        .collect();
    let errors: Vec<Value> = ErrorCode::ALL
        .iter()
        .map(|code| json!({ "code": code, "retryable": code.retryable() }))
        .collect();
    json!({
        "name": NAME,
        "version": build_info::VERSION,
        "global_flags": flags(&root),
        "commands": commands,
        "errors": errors,
        "warnings": WarningCode::ALL,
        "networks": NETWORKS.iter().map(network_schema).collect::<Vec<_>>(),
        // This build enforces no spending limit yet.
        "limits": {},
    })
}

fn network_schema(network: &Network) -> Value {
    json!({
        "name": network.name,
        "network": network.caip2(),
        "chain_id": network.chain_id,
        "usdc": network.usdc,
        "domain": {"name": network.domain_name, "version": network.domain_version},
        "explorer": network.explorer,
    })
}

fn flags(command: &Command) -> Vec<Value> {
    command
        .get_arguments()
        .filter(|arg| !arg.is_positional() && !arg.is_hide_set())
        .map(|arg| {
            let takes_value = arg.get_action().takes_values();
            // A switch has no value to default to; clap stores "false" for it.
            let default = match arg.get_default_values() {
                _ if !takes_value => Value::Null,
                [] => Value::Null,
                [one] => json!(one.to_string_lossy()),
                many => json!(
                    many.iter()
                        .map(|value| value.to_string_lossy())
                        .collect::<Vec<_>>()
                ),
            };
            json!({
                "name": arg.get_long().map(|long| format!("--{long}")),
                "short": arg.get_short().map(|short| format!("-{short}")),
                "takes_value": takes_value,
                "default": default,
                "about": arg.get_help().map(ToString::to_string).unwrap_or_default(),
            })
        })
        .collect()
}

/// Parses an address: `0x` and 40 hexadecimal digits. Mixed case must carry
/// a valid EIP-55 checksum; one case is accepted as is.
pub fn parse_address(text: &str) -> Option<Address> {
    let digits = text.strip_prefix("0x")?;
    if digits.len() != 40 || !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let has_lower = digits.bytes().any(|byte| byte.is_ascii_lowercase());
    let has_upper = digits.bytes().any(|byte| byte.is_ascii_uppercase());
    if has_lower && has_upper {
        Address::parse_checksummed(text, None).ok()
    } else {
        digits.parse().ok()
    }
}

/// Parses an amount of an asset with `decimals`: digits with an optional
/// fraction, without sign, exponent, spaces or commas. More fraction
/// digits than `decimals`, zero, and 2^256 or more are refused.
pub fn parse_amount(text: &str, decimals: u8) -> Option<U256> {
    parse_limit(text, decimals).filter(|units| *units > U256::ZERO)
}

/// Parses a spending limit: the same as [`parse_amount`], except that zero
/// is accepted.
pub fn parse_limit(text: &str, decimals: u8) -> Option<U256> {
    let (whole, fraction) = match text.split_once('.') {
        Some((whole, fraction)) => (whole, fraction),
        None => (text, ""),
    };
    let digits_only = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
    if whole.is_empty() || !digits_only(whole) || !digits_only(fraction) {
        return None;
    }
    if text.contains('.') && fraction.is_empty() {
        return None;
    }
    let decimals = usize::from(decimals);
    if fraction.len() > decimals {
        return None;
    }
    let scale = U256::from(10).checked_pow(U256::from(decimals))?;
    let whole: U256 = whole.parse().ok()?;
    let fraction_units: U256 = if fraction.is_empty() {
        U256::ZERO
    } else {
        let padded = format!("{fraction:0<decimals$}");
        padded.parse().ok()?
    };
    whole.checked_mul(scale)?.checked_add(fraction_units)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amounts_are_digits_with_an_optional_fraction_within_the_decimals() {
        let max = "115792089237316195423570985008687907853269984665640564039457584007913129639935";
        let cases: [(&str, u8, Option<U256>); 19] = [
            ("1.5", 6, Some(U256::from(1_500_000))),
            ("0.000001", 6, Some(U256::from(1))),
            ("0.0000001", 6, None),
            ("1e3", 6, None),
            ("-1", 6, None),
            ("0", 6, None),
            ("0.000000", 6, None),
            ("1,5", 6, None),
            (" 1", 6, None),
            ("1.", 6, None),
            (".5", 6, None),
            // Forms that the number parser behind the digit check would take.
            ("+1", 6, None),
            ("0x10", 6, None),
            ("0b1", 6, None),
            ("1_000", 6, None),
            ("1.5_0", 6, None),
            (max, 0, Some(U256::MAX)),
            (
                "115792089237316195423570985008687907853269984665640564039457584007913129639936",
                0,
                None,
            ),
            (
                "115792089237316195423570985008687907853269984665640564039457584007913129639935",
                1,
                None,
            ),
        ];
        for (text, decimals, expected) in cases {
            assert_eq!(
                parse_amount(text, decimals),
                expected,
                "{text} with {decimals}"
            );
        }
    }

    #[test]
    fn a_limit_is_an_amount_that_may_be_zero() {
        let cases: [(&str, Option<U256>); 8] = [
            ("0", Some(U256::ZERO)),
            ("0.000000", Some(U256::ZERO)),
            ("0.1", Some(U256::from(100_000))),
            ("1", Some(U256::from(1_000_000))),
            ("0.0000001", None),
            ("-0", None),
            ("1e3", None),
            ("", None),
        ];
        for (text, expected) in cases {
            assert_eq!(parse_limit(text, 6), expected, "{text}");
        }
        // The same inputs as amounts: zero is refused, the rest agrees.
        assert_eq!(parse_amount("0", 6), None);
        assert_eq!(parse_amount("0.1", 6), Some(U256::from(100_000)));
    }

    #[test]
    fn addresses_need_a_valid_checksum_when_their_case_is_mixed() {
        let valid = "0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48";
        let expected: Address = valid.parse().unwrap();
        assert_eq!(parse_address(valid), Some(expected));
        assert_eq!(parse_address(&valid.to_lowercase()), Some(expected));
        assert_eq!(
            parse_address(&format!("0x{}", valid[2..].to_uppercase())),
            Some(expected)
        );
        for broken in [
            "0xa0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48",
            "0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB4",
            "A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48",
            "0xG0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48",
            "vitalik.eth",
            "",
        ] {
            assert_eq!(parse_address(broken), None, "{broken}");
        }
    }
}
