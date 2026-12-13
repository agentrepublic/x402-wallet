//! Command-line parsing and the commands of this build.

use std::ffi::OsString;

use alloy_primitives::{Address, U256};
use clap::error::ErrorKind;
use clap::{Arg, ArgAction, Command};
use serde_json::{Value, json};

use crate::build_info;
use crate::output::{self, ErrorCode, Failure, Response, WarningCode};

const NAME: &str = "x402-wallet";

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

/// Text from the command line as a message may repeat it: without the path,
/// query or user part of URLs.
fn shown_argument(text: &str) -> String {
    output::hide_urls(text)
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
        // This build reads no network and enforces no bound yet; the two
        // entries describe what the build does, so they are empty.
        "networks": [],
        "limits": {},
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
