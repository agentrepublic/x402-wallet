//! Calls of the built binary that read balances, on stub endpoints.

mod common;

use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::path::Path;
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::{Duration, Instant};

use common::stub::{Reply, Request, Stub, Usdc, closed_url};
use common::{
    Call, PROXY_VARIABLES, Scratch, check_output, command, new_wallet, run_command, run_in,
};
use serde_json::{Value, json};

const BASE_USDC: &str = "0x833589fCD6eDb6E08f4c7C32D4f71b54bdA02913";
const SEPOLIA_USDC: &str = "0x036CbD53842c5426634e7929541eC2318f3dCF7e";

fn usdc(contract: &str, amount: &str, units: &str) -> Value {
    json!({"symbol": "USDC", "contract": contract, "decimals": 6, "amount": amount, "units": units})
}

/// A node of Base where `owner` holds the balance of `state`.
fn base_node(owner: &str, state: &Arc<Usdc>) -> Stub {
    let (owner, state) = (owner.to_owned(), Arc::clone(state));
    Stub::chain(8453, move |request| state.answer(&owner, request))
}

/// `balance --network base --wait` with these limits.
fn wait_args<'a>(url: &'a str, min: &'a str, timeout: &'a str) -> Vec<&'a str> {
    vec![
        "balance",
        "--network",
        "base",
        "--wait",
        "--min",
        min,
        "--timeout",
        timeout,
        "--rpc",
        url,
    ]
}

/// Starts the binary in the background; [`finish`] collects its call.
fn spawn(home: &Path, args: &[&str]) -> Child {
    command(args)
        .arg("--home")
        .arg(home)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the binary starts")
}

fn finish(child: Child) -> Call {
    check_output(child.wait_with_output().expect("the binary ends"))
}

/// How many times the stub was asked for a balance.
fn balance_reads(stub: &Stub) -> usize {
    stub.methods().iter().filter(|m| *m == "eth_call").count()
}

/// Waits until `condition` holds.
fn until(what: &str, condition: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !condition() {
        assert!(Instant::now() < deadline, "{what}");
        sleep(Duration::from_millis(20));
    }
}

#[test]
fn balance_is_read_at_a_block_hash_of_the_named_network() {
    let scratch = Scratch::new("balance");
    let (home, address) = new_wallet(&scratch);
    for (names, chain_id, contract) in [
        (["base", "eip155:8453"], 8453, BASE_USDC),
        (["base-sepolia", "eip155:84532"], 84532, SEPOLIA_USDC),
    ] {
        let state = Usdc::new(contract, 1, 1_500_000);
        let owner = address.clone();
        let node = Stub::chain(chain_id, move |request| state.answer(&owner, request));
        for name in names {
            let url = node.url();
            let call = run_in(&home, &["balance", "--network", name, "--rpc", &url]);
            assert_eq!(
                *call.data(),
                json!({
                    "address": address,
                    "networks": [{
                        "network": format!("eip155:{chain_id}"),
                        "balance": usdc(contract, "1.5", "1500000"),
                    }],
                }),
                "{name}"
            );
        }
        // The stub refuses a call by a tag; the hash it accepted came first.
        assert_eq!(
            node.methods()[..3],
            ["eth_chainId", "eth_getBlockByNumber", "eth_call"]
        );
    }
}

#[test]
fn without_a_network_both_are_asked_at_every_endpoint_in_order() {
    let scratch = Scratch::new("both");
    let (home, _) = new_wallet(&scratch);
    // A proxy that notes the host each tunnel is asked for and refuses it.
    let listener = TcpListener::bind("127.0.0.1:0").expect("a local port is free");
    let proxy = format!("http://{}/", listener.local_addr().unwrap());
    let asked = Arc::new(Mutex::new(Vec::new()));
    std::thread::spawn({
        let asked = Arc::clone(&asked);
        move || {
            for stream in listener.incoming().flatten() {
                let mut line = String::new();
                let _ = BufReader::new(stream).read_line(&mut line);
                asked.lock().unwrap().push(line.trim().to_owned());
            }
        }
    });
    let mut process = command(["balance"]);
    process.arg("--home").arg(&home).env("HTTPS_PROXY", &proxy);
    let call = run_command(&mut process);
    let error = call.error();
    assert_eq!(error["code"], "RPC_UNAVAILABLE");
    assert_eq!(error["retryable"], true);
    let networks = error["details"]["networks"].as_array().unwrap();
    let expected: [(&str, &[&str]); 2] = [
        (
            "eip155:8453",
            &[
                "mainnet.base.org",
                "base.drpc.org",
                "base-rpc.publicnode.com",
            ],
        ),
        (
            "eip155:84532",
            &["sepolia.base.org", "base-sepolia-rpc.publicnode.com"],
        ),
    ];
    assert_eq!(networks.len(), expected.len());
    let asked = asked.lock().unwrap().clone();
    for (entry, (network, hosts)) in networks.iter().zip(expected) {
        assert_eq!(entry["network"], network);
        assert!(entry.get("balance").is_none(), "{entry}");
        assert_eq!(entry["error"]["code"], "RPC_UNAVAILABLE");
        let tried: Vec<String> = entry["error"]["details"]["tried"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tried| tried["host"].as_str().unwrap().to_owned())
            .collect();
        let expected: Vec<String> = hosts.iter().map(|host| format!("https://{host}")).collect();
        assert_eq!(tried, expected);
        for host in hosts {
            let tunnel = format!("CONNECT {host}:443 HTTP/1.1");
            assert!(asked.contains(&tunnel), "{tunnel}: {asked:?}");
        }
    }
    assert_eq!(asked.len(), 5, "{asked:?}");
}

#[test]
fn funding_path_from_address_to_arrival() {
    let scratch = Scratch::new("path");
    let (home, address) = new_wallet(&scratch);
    let shown = run_in(&home, &["address"]);
    assert_eq!(shown.data()["address"], address.as_str());
    let contract = shown.data()["networks"][0]["usdc"].as_str().unwrap();
    assert_eq!(contract, BASE_USDC);

    let state = Usdc::new(BASE_USDC, 1, 0);
    let node = base_node(shown.data()["address"].as_str().unwrap(), &state);
    let url = node.url();
    let waiting = spawn(&home, &wait_args(&url, "2.5", "60"));
    until("the first read", || balance_reads(&node) == 1);
    state.set_units(2_500_000);
    let arrived = finish(waiting);
    assert_eq!(
        *arrived.data(),
        json!({
            "address": address,
            "networks": [{
                "network": "eip155:8453",
                "balance": usdc(BASE_USDC, "2.5", "2500000"),
            }],
            "wait": {"reached": true, "min": usdc(BASE_USDC, "2.5", "2500000")},
        })
    );
    assert_eq!(balance_reads(&node), 2);
}

#[test]
fn a_wait_ends_at_equality_or_when_the_time_runs_out() {
    let scratch = Scratch::new("wait");
    let (home, address) = new_wallet(&scratch);
    let state = Usdc::new(BASE_USDC, 1, 2_000_000);
    let node = base_node(&address, &state);
    let url = node.url();

    // Equal to the minimum: reached at the first read.
    let equal = run_in(&home, &wait_args(&url, "2", "60"));
    assert_eq!(equal.data()["wait"]["reached"], true);
    assert_eq!(balance_reads(&node), 1);

    // One unit short until the time runs out: not an error.
    let started = Instant::now();
    let short = run_in(&home, &wait_args(&url, "2.000001", "4"));
    assert!(started.elapsed() >= Duration::from_secs(4));
    assert_eq!(
        short.data()["wait"],
        json!({"reached": false, "min": usdc(BASE_USDC, "2.000001", "2000001")})
    );
    assert_eq!(
        short.data()["networks"][0]["balance"],
        usdc(BASE_USDC, "2", "2000000")
    );
    // Asked at the start and after 3 seconds, and not after the deadline.
    assert_eq!(balance_reads(&node), 3);
}

/// A node of Base that answers `eth_call` with HTTP 500 where `fails` says
/// so for the number of the read, counted from zero.
fn unsteady_node(
    owner: &str,
    state: &Arc<Usdc>,
    fails: impl Fn(usize) -> bool + Send + Sync + 'static,
) -> Stub {
    let (owner, state) = (owner.to_owned(), Arc::clone(state));
    let reads = AtomicUsize::new(0);
    Stub::chain(8453, move |request| {
        if request.method == "eth_call" && fails(reads.fetch_add(1, Ordering::SeqCst)) {
            Reply::Http(500, "busy".to_owned(), Vec::new())
        } else {
            state.answer(&owner, request)
        }
    })
}

#[test]
fn a_wait_continues_through_temporary_failures() {
    let scratch = Scratch::new("unsteady");
    let (home, address) = new_wallet(&scratch);

    // A balance, a failure, and then the money.
    let state = Usdc::new(BASE_USDC, 1, 0);
    let node = unsteady_node(&address, &state, |read| read == 1);
    let url = node.url();
    let waiting = spawn(&home, &wait_args(&url, "1", "60"));
    until("the failed read", || balance_reads(&node) == 2);
    state.set_units(1_000_000);
    assert_eq!(finish(waiting).data()["wait"]["reached"], true);
    assert_eq!(balance_reads(&node), 3);
}

#[test]
fn a_wait_fails_only_when_no_read_gave_a_balance() {
    let scratch = Scratch::new("down");
    let (home, address) = new_wallet(&scratch);
    let state = Usdc::new(BASE_USDC, 1, 7);

    let down = unsteady_node(&address, &state, |_| true);
    let call = run_in(&home, &wait_args(&down.url(), "1", "4"));
    assert_eq!(call.error()["code"], "RPC_UNAVAILABLE");
    assert_eq!(balance_reads(&down), 2);

    // One balance and failures after it: the last balance, and no error.
    let once = unsteady_node(&address, &state, |read| read > 0);
    let call = run_in(&home, &wait_args(&once.url(), "1", "4"));
    assert_eq!(call.data()["wait"]["reached"], false);
    assert_eq!(call.data()["networks"][0]["balance"]["units"], "7");
    assert_eq!(balance_reads(&once), 2);
}

#[test]
fn values_and_combinations_of_flags_are_checked_before_any_request() {
    let scratch = Scratch::new("flags");
    let (home, _) = new_wallet(&scratch);
    let node = Stub::start(|_| Reply::Close);
    let url = node.url();
    let base = ["--network", "base", "--rpc", url.as_str()];
    let with = |extra: &[&'static str]| -> Vec<String> {
        base.iter()
            .chain(extra)
            .map(|text| (*text).to_owned())
            .collect()
    };
    let own = |args: &[&str]| -> Vec<String> { args.iter().map(|a| (*a).to_owned()).collect() };
    let mut cases = vec![
        (with(&["--wait"]), "USAGE"),
        (with(&["--min", "1"]), "USAGE"),
        (own(&["--min", "1"]), "USAGE"),
        (own(&["--wait"]), "USAGE"),
        (own(&["--wait", "--min", "1"]), "USAGE"),
        (own(&["--rpc", &url]), "USAGE"),
        (
            own(&["--network", "base", "--rpc", "ws://127.0.0.1/"]),
            "USAGE",
        ),
        (own(&["--network", "base", "--rpc", "127.0.0.1"]), "USAGE"),
        (with(&["--timeout", "0"]), "USAGE"),
        (with(&["--timeout", "86401"]), "USAGE"),
        (with(&["--timeout", "1.5"]), "USAGE"),
        (own(&["--network", ""]), "UNKNOWN_NETWORK"),
    ];
    for network in [
        "base-mainnet",
        "Base",
        "8453",
        "eip155:1",
        "ethereum",
        "eip155:08453",
    ] {
        cases.push((
            own(&["--network", network, "--rpc", &url]),
            "UNKNOWN_NETWORK",
        ));
    }
    for min in [
        "0",
        "0.000000",
        "-1",
        "1e3",
        "1,5",
        "0.0000001",
        "",
        "all",
        "115792089237316195423570985008687907853269984665640564039457584007913129639936",
    ] {
        let mut args = with(&["--wait", "--min"]);
        args.push(min.to_owned());
        cases.push((args, "INVALID_AMOUNT"));
    }
    for (args, code) in cases {
        let mut full = vec!["balance".to_owned()];
        full.extend(args);
        let call = run_in(&home, &full);
        assert_eq!(call.error()["code"], code, "{full:?}: {}", call.envelope);
    }
    assert!(node.requests().is_empty(), "{:?}", node.methods());

    // Control: the same endpoint is asked when the flags are right.
    let call = run_in(&home, &["balance", "--network", "base", "--rpc", &url]);
    assert_eq!(call.error()["code"], "RPC_UNAVAILABLE");
    assert!(!node.requests().is_empty());
}

#[test]
fn an_endpoint_of_another_chain_ends_the_call() {
    let scratch = Scratch::new("wrong-chain");
    let (home, address) = new_wallet(&scratch);
    let state = Usdc::new(BASE_USDC, 1, 5);
    let foreign = Stub::chain(84532, move |request| state.answer(&address, request));
    let url = foreign.url();
    for args in [
        vec!["balance", "--network", "base", "--rpc", &url],
        wait_args(&url, "1", "60"),
    ] {
        let started = Instant::now();
        let call = run_in(&home, &args);
        let error = call.error();
        assert_eq!(error["code"], "WRONG_CHAIN", "{args:?}");
        assert_eq!(
            error["details"],
            json!({"host": "http://127.0.0.1", "reported_chain_id": 84532})
        );
        assert!(started.elapsed() < Duration::from_secs(20), "{args:?}");
    }
    assert_eq!(foreign.methods(), ["eth_chainId", "eth_chainId"]);
}

#[test]
fn an_unusable_endpoint_is_named_with_the_reason_and_a_hint() {
    let scratch = Scratch::new("unavailable");
    let (home, _) = new_wallet(&scratch);
    let call = run_in(
        &home,
        &["balance", "--network", "base", "--rpc", &closed_url()],
    );
    let error = call.error();
    assert_eq!(error["code"], "RPC_UNAVAILABLE");
    assert_eq!(error["retryable"], true);
    assert_eq!(error["hint"], "pass your own endpoint with --rpc URL");
    let tried = error["details"]["tried"].as_array().unwrap();
    assert_eq!(tried.len(), 1);
    assert_eq!(tried[0]["host"], "http://127.0.0.1");
    let reason = tried[0]["reason"].as_str().unwrap();
    assert!(reason.starts_with("connection failed"), "{reason}");
}

#[test]
fn text_of_a_node_is_printed_cut_and_without_control_characters() {
    let scratch = Scratch::new("node-text");
    let (home, _) = new_wallet(&scratch);
    let message = format!("bad\n{{\"ok\": true}}\u{1b}[31m{}", "x".repeat(400));
    let node = Stub::chain(8453, move |_| Reply::Error(-32000, message.clone()));
    let url = node.url();
    let call = run_in(&home, &["balance", "--network", "base", "--rpc", &url]);
    let error = call.error();
    let reason = error["details"]["tried"][0]["reason"].as_str().unwrap();
    assert!(
        reason.starts_with("JSON-RPC error -32000: bad {\"ok\": true} [31mxxx"),
        "{reason}"
    );
    assert_eq!(reason.chars().count(), 300);
    assert!(!reason.chars().any(char::is_control), "{reason:?}");
    assert!(!error["hint"].as_str().unwrap().contains("bad"));
}

#[test]
fn access_keys_of_an_endpoint_never_reach_the_output() {
    let scratch = Scratch::new("rpc-key");
    let (home, address) = new_wallet(&scratch);
    let key = "k3y0nly4t3st";
    let working = base_node(&address, &Usdc::new(BASE_USDC, 1, 5));
    let foreign = Stub::chain(1, |_| Reply::Close);
    // A node that repeats the URL it was asked at and its parts.
    let given = Arc::new(Mutex::new(String::new()));
    let repeating = Stub::chain(8453, {
        let given = Arc::clone(&given);
        move |request: &Request| {
            let url = given.lock().unwrap().clone();
            Reply::Error(-32000, format!("refused {url}, that is {}", request.target))
        }
    });
    let cases = [
        (working.url(), None),
        (closed_url(), Some("RPC_UNAVAILABLE")),
        (foreign.url(), Some("WRONG_CHAIN")),
        (repeating.url(), Some("RPC_UNAVAILABLE")),
    ];
    for (base, expected) in &cases {
        let authority = base.trim_start_matches("http://").trim_end_matches('/');
        for url in [
            format!("http://{authority}/v2/{key}"),
            format!("http://{authority}/?apikey={key}"),
            format!("http://user:{key}@{authority}/"),
        ] {
            // Control: the argument carries the key.
            assert!(url.contains(key));
            given.lock().unwrap().clone_from(&url);
            let call = run_in(&home, &["balance", "--network", "base", "--rpc", &url]);
            match expected {
                None => assert!(call.is_ok(), "{url}: {}", call.envelope),
                Some(code) => {
                    assert_eq!(call.error()["code"], *code, "{url}");
                    // The error names the endpoint, so the output can carry it.
                    assert!(call.stdout.contains("http://127.0.0.1"), "{}", call.stdout);
                }
            }
            assert!(!call.stdout.contains(key), "stdout: {url}: {}", call.stdout);
            assert!(!call.stderr.contains(key), "stderr: {url}: {}", call.stderr);
        }
    }
    // Control: the node did receive the key and did repeat its URL.
    assert!(repeating.requests().iter().any(|r| r.target.contains(key)));
}

#[test]
fn an_access_key_that_a_node_repeats_in_any_form_is_not_printed() {
    let scratch = Scratch::new("rpc-key-forms");
    let (home, _) = new_wallet(&scratch);
    let key = "k3y%2Bonly4t3st";
    // The key as it was given, in another case, decoded, and cut short.
    let forms = [key, "K3Y%2BONLY4T3ST", "k3y+only4t3st", "only4t"];
    let said = Arc::new(Mutex::new(""));
    let node = Stub::chain(8453, {
        let said = Arc::clone(&said);
        move |_| Reply::Error(-32000, format!("invalid api key {}", said.lock().unwrap()))
    });
    let host = format!("127.0.0.1:{}", node.port());
    for url in [
        format!("http://{host}/v2/{key}"),
        format!("http://{host}/{key}/"),
        format!("http://{host}/?apikey={key}"),
        format!("http://{host}?{key}"),
        format!("http://{host}/#{key}"),
        format!("http://user:{key}@{host}/"),
        format!("http://{key}@{host}"),
    ] {
        for form in forms {
            *said.lock().unwrap() = form;
            let call = run_in(&home, &["balance", "--network", "base", "--rpc", &url]);
            let reason = &call.error()["details"]["tried"][0]["reason"];
            // The code of the error still tells what happened.
            let reason = reason.as_str().unwrap();
            assert!(reason.starts_with("JSON-RPC error -32000"), "{reason}");
            for text in [&call.stdout, &call.stderr] {
                assert!(
                    !text.to_lowercase().contains("only4t"),
                    "{url}, {form}: {text}"
                );
            }
        }
    }
    // Control: with nothing to hide in the URL, the same text is printed.
    let url = format!("http://{host}/");
    let call = run_in(&home, &["balance", "--network", "base", "--rpc", &url]);
    assert!(
        call.stdout.contains("invalid api key only4t"),
        "{}",
        call.stdout
    );
}

#[test]
fn the_wallet_key_never_reaches_the_output_or_a_node() {
    // A publicly known development key of the test node `anvil` (Foundry).
    const KEY: &str = "ac0974bec39a17e36ba4a6b4d238ff944bacb478cbed5efcae784d7bf4f2ff80";
    const ADDRESS: &str = "0xf39Fd6e51aad88F6F4ce6aB8827279cffFb92266";
    let scratch = Scratch::new("key");
    let home = scratch.home("none");
    let sent = Arc::new(Mutex::new(String::new()));
    let state = Usdc::new(BASE_USDC, 1, 5);
    let node = Stub::chain(8453, {
        let sent = Arc::clone(&sent);
        move |request| {
            sent.lock().unwrap().push_str(&format!("{request:?}"));
            state.answer(ADDRESS, request)
        }
    });
    let url = node.url();
    let mut process = command(["balance", "--network", "base", "--rpc", &url, "--home"]);
    process.arg(&home).env("X402_WALLET_KEY", KEY);
    let call = run_command(&mut process);
    assert_eq!(call.data()["address"], ADDRESS);
    let sent = sent.lock().unwrap().clone();
    // Control: the requests are recorded; they carry the address.
    assert!(sent.contains(&ADDRESS[2..].to_lowercase()), "{sent}");
    for text in [&call.stdout, &call.stderr, &sent] {
        assert!(!text.to_lowercase().contains(KEY));
    }
    // With the key from the variable, no data directory appears.
    assert!(!home.exists());
}

#[test]
fn exposed_key_is_reported_by_balance_too() {
    use std::os::unix::fs::PermissionsExt;

    let scratch = Scratch::new("exposed");
    let (home, address) = new_wallet(&scratch);
    let node = base_node(&address, &Usdc::new(BASE_USDC, 1, 5));
    let url = node.url();
    let args = ["balance", "--network", "base", "--rpc", &url];
    assert_eq!(run_in(&home, &args).envelope["warnings"], json!([]));
    std::fs::set_permissions(home.join("key"), std::fs::Permissions::from_mode(0o644)).unwrap();
    let call = run_in(&home, &args);
    assert!(call.is_ok());
    assert_eq!(call.envelope["warnings"][0]["code"], "INSECURE_PERMISSIONS");
}

#[test]
fn redirects_are_not_followed_and_proxy_variables_are_used() {
    let scratch = Scratch::new("redirect");
    let (home, address) = new_wallet(&scratch);
    let state = Usdc::new(BASE_USDC, 1, 5);
    let target = base_node(&address, &state);
    for status in [301, 307, 308] {
        let location = target.url();
        let redirecting = Stub::start(move |_| {
            Reply::Http(
                status,
                String::new(),
                vec![("location".to_owned(), location.clone())],
            )
        });
        let url = redirecting.url();
        let call = run_in(&home, &["balance", "--network", "base", "--rpc", &url]);
        assert_eq!(call.error()["code"], "RPC_UNAVAILABLE");
        assert_eq!(
            call.error()["details"]["tried"][0]["reason"],
            format!("HTTP status {status}")
        );
        assert_eq!(redirecting.requests().len(), 1);
        assert!(target.requests().is_empty(), "{:?}", target.methods());
    }

    // An endpoint behind a proxy from the environment is reached through it.
    let proxy = base_node(&address, &state);
    let mut process = command(["balance", "--network", "base"]);
    process
        .args(["--rpc", "http://rpc.invalid/v1", "--home"])
        .arg(&home)
        .env("HTTP_PROXY", proxy.url());
    let call = run_command(&mut process);
    assert!(call.is_ok(), "{}", call.envelope);
    let targets: Vec<String> = proxy.requests().into_iter().map(|r| r.target).collect();
    // The client opens a tunnel to the endpoint through the proxy.
    assert_eq!(targets, ["CONNECT rpc.invalid:80 /v1"; 3]);
}

#[test]
fn socks_proxies_from_the_environment_are_used_not_bypassed() {
    let scratch = Scratch::new("socks");
    let (home, address) = new_wallet(&scratch);
    let node = base_node(&address, &Usdc::new(BASE_USDC, 1, 5));
    let url = node.url();
    let args = ["balance", "--network", "base", "--rpc", url.as_str()];
    // Nothing listens at the proxy address, so a call through it fails.
    let closed = closed_url();
    let proxy = closed.trim_start_matches("http://").trim_end_matches('/');
    for scheme in ["socks5", "socks4", "socks"] {
        for variable in &PROXY_VARIABLES[..3] {
            let mut process = command(args);
            process
                .arg("--home")
                .arg(&home)
                .env(variable, format!("{scheme}://{proxy}"))
                .env_remove("NO_PROXY")
                .env_remove("no_proxy");
            let call = run_command(&mut process);
            assert_eq!(
                call.error()["code"],
                "RPC_UNAVAILABLE",
                "{variable}={scheme}://{proxy}"
            );
        }
    }
    // No request went around the proxy straight to the endpoint.
    assert!(node.requests().is_empty(), "{:?}", node.methods());

    // Control: without a proxy variable the same call reaches the endpoint.
    assert!(run_in(&home, &args).is_ok());
    assert_eq!(node.requests().len(), 3);
}
