//! The order of RPC endpoints through the library: a list of several
//! endpoints, which `--rpc` cannot give the binary.

mod common;

use std::time::{Duration, Instant};

use alloy_primitives::{Address, U256};
use common::stub::{Reply, Stub, Usdc, closed_url};
use serde_json::{Value, json};
use x402_wallet::chains::{self, Network, Route};
use x402_wallet::cli;
use x402_wallet::output::Response;
use x402_wallet::rpc::{Client, RpcError};
use x402_wallet::usdc;

const OWNER: Address = Address::repeat_byte(0xab);

/// The requests of one whole set of reads.
const SET: [&str; 3] = ["eth_chainId", "eth_getBlockByNumber", "eth_call"];

fn soon() -> Instant {
    Instant::now() + Duration::from_secs(60)
}

fn network(name: &str) -> &'static Network {
    chains::parse(name).unwrap()
}

/// Node number `node` of `network`, where the balance is `units`.
fn node(network: &'static Network, node: u8, units: u64) -> Stub {
    let state = Usdc::new(network.usdc, node, units);
    Stub::chain(network.chain_id, move |request| {
        state.answer(&OWNER.to_string(), request)
    })
}

/// A node of Base that gives a block and fails on `eth_call`.
fn failing_call(failure: impl Fn() -> Reply + Send + Sync + 'static) -> Stub {
    let state = Usdc::new(network("base").usdc, 1, 111);
    Stub::chain(8453, move |request| match request.method.as_str() {
        "eth_call" => failure(),
        _ => state.answer(&OWNER.to_string(), request),
    })
}

fn client(stubs: &[&Stub]) -> Client {
    let urls: Vec<String> = stubs.iter().map(|stub| stub.url()).collect();
    Client::new(8453, &urls, soon())
}

fn balance(client: &mut Client) -> Result<U256, RpcError> {
    usdc::balance(client, network("base"), OWNER)
}

/// A way for an endpoint to fail one request.
type Failure = fn() -> Reply;

/// Every way to fail, with the reason that is reported for it.
const FAILURES: [(Failure, &str); 13] = [
    (
        || Reply::Error(-32001, "block not found".to_owned()),
        "JSON-RPC error -32001: block not found",
    ),
    (
        || Reply::Http(429, "rate limited".to_owned(), Vec::new()),
        "HTTP status 429",
    ),
    (
        || {
            let body = json!({"jsonrpc": "2.0", "id": 1, "result": format!("0x{:064x}", 9)});
            Reply::Http(403, body.to_string(), Vec::new())
        },
        "HTTP status 403",
    ),
    (
        || Reply::Http(500, "internal".to_owned(), Vec::new()),
        "HTTP status 500",
    ),
    (
        || Reply::Http(200, String::new(), Vec::new()),
        "the answer is not JSON",
    ),
    (
        || Reply::Http(200, "{}".to_owned(), Vec::new()),
        "the answer has neither result nor error",
    ),
    (
        || Reply::Http(200, "[1]".to_owned(), Vec::new()),
        "the answer has neither result nor error",
    ),
    (
        || Reply::Http(200, "x".repeat(4 * 1024 * 1024 + 1), Vec::new()),
        "the answer is too large",
    ),
    (
        || Reply::Error(-32601, "the method does not exist".to_owned()),
        "JSON-RPC error -32601: the method does not exist",
    ),
    (
        || Reply::Error(3, "execution reverted".to_owned()),
        "JSON-RPC error 3: execution reverted",
    ),
    (
        || Reply::Result(Value::Null),
        "the answer to eth_call has an unexpected form",
    ),
    // What a call of an address without a contract gives.
    (
        || Reply::Result(json!("0x")),
        "the answer to balanceOf is not a number",
    ),
    (|| Reply::Close, "connection failed"),
];

#[test]
fn a_failed_read_repeats_the_whole_set_at_the_next_endpoint() {
    for (failure, reason) in FAILURES {
        let first = failing_call(failure);
        let second = node(network("base"), 2, 222);
        // The value of the second endpoint, read at its own block: the
        // stub refuses the block hash of the first.
        assert_eq!(
            balance(&mut client(&[&first, &second])),
            Ok(U256::from(222)),
            "{reason}"
        );
        assert_eq!(first.methods(), SET, "{reason}");
        assert_eq!(second.methods(), SET, "{reason}");

        // Alone, the endpoint is reported with the reason, after one try.
        let alone = failing_call(failure);
        let Err(RpcError::Unavailable { tried }) = balance(&mut client(&[&alone])) else {
            panic!("{reason}");
        };
        assert_eq!(tried.len(), 1, "{reason}");
        assert_eq!(tried[0].host, "http://127.0.0.1");
        assert!(tried[0].reason.starts_with(reason), "{}", tried[0].reason);
        assert_eq!(alone.methods(), SET, "{reason}");
    }
}

#[test]
fn a_failed_block_or_chain_id_moves_on_as_well() {
    let blockless = Stub::chain(8453, |_| Reply::Result(Value::Null));
    let silent = Stub::start(|_| Reply::Http(502, String::new(), Vec::new()));
    let unreadable = Stub::start(|_| Reply::Result(json!(8453)));
    let last = node(network("base"), 2, 222);
    assert_eq!(
        balance(&mut client(&[&blockless, &silent, &unreadable, &last])),
        Ok(U256::from(222))
    );
    assert_eq!(blockless.methods(), SET[..2]);
    assert_eq!(silent.methods(), SET[..1]);
    assert_eq!(unreadable.methods(), SET[..1]);
}

#[test]
fn a_result_beside_an_error_of_null_is_an_answer() {
    let state = Usdc::new(network("base").usdc, 1, 111);
    let stub = Stub::start(move |request| {
        let reply = match request.method.as_str() {
            "eth_chainId" => Reply::Result(json!("0x2105")),
            _ => state.answer(&OWNER.to_string(), request),
        };
        let Reply::Result(result) = reply else {
            return reply;
        };
        let body = json!({"jsonrpc": "2.0", "id": 1, "result": result, "error": null});
        Reply::Http(200, body.to_string(), Vec::new())
    });
    assert_eq!(balance(&mut client(&[&stub])), Ok(U256::from(111)));
}

#[test]
fn a_later_set_starts_where_the_last_one_succeeded() {
    let first = failing_call(|| Reply::Http(429, String::new(), Vec::new()));
    let second = node(network("base"), 2, 222);
    let mut client = client(&[&first, &second]);
    for _ in 0..2 {
        assert_eq!(balance(&mut client), Ok(U256::from(222)));
    }
    assert_eq!(first.methods(), SET);
    // The chain id of an endpoint is asked once.
    assert_eq!(second.methods(), [&SET[..], &SET[1..]].concat());
}

#[test]
fn every_endpoint_is_tried_once_and_reported_in_order() {
    let limited = failing_call(|| Reply::Http(429, String::new(), Vec::new()));
    let missing = failing_call(|| Reply::Error(-32001, "block not found".to_owned()));
    let urls = [limited.url(), closed_url(), missing.url()];
    let Err(RpcError::Unavailable { tried }) = balance(&mut Client::new(8453, &urls, soon()))
    else {
        panic!("no endpoint gives a balance");
    };
    let reasons: Vec<&str> = tried.iter().map(|tried| tried.reason.as_str()).collect();
    assert_eq!(reasons.len(), 3);
    assert_eq!(reasons[0], "HTTP status 429");
    assert!(reasons[1].starts_with("connection failed"), "{reasons:?}");
    assert_eq!(reasons[2], "JSON-RPC error -32001: block not found");
    assert_eq!(limited.methods(), SET);
    assert_eq!(missing.methods(), SET);
}

#[test]
fn a_foreign_chain_id_stops_the_call_without_asking_further() {
    let first = failing_call(|| Reply::Http(500, String::new(), Vec::new()));
    let foreign = node(network("base-sepolia"), 1, 5);
    let third = node(network("base"), 2, 222);
    assert_eq!(
        balance(&mut client(&[&first, &foreign, &third])),
        Err(RpcError::WrongChain {
            host: "http://127.0.0.1".to_owned(),
            reported: 84532
        })
    );
    assert_eq!(foreign.methods(), ["eth_chainId"]);
    assert!(third.requests().is_empty(), "{:?}", third.methods());
}

#[test]
fn no_request_starts_after_the_deadline() {
    let stub = node(network("base"), 1, 5);
    let mut late = Client::new(8453, &[stub.url()], Instant::now());
    assert!(matches!(
        balance(&mut late),
        Err(RpcError::Unavailable { .. })
    ));
    assert!(stub.requests().is_empty(), "{:?}", stub.methods());
}

fn data(response: &Response) -> Value {
    let envelope = serde_json::to_value(response.envelope()).unwrap();
    assert_eq!(envelope["ok"], true, "{envelope}");
    envelope["data"].clone()
}

#[test]
fn a_network_that_fails_is_reported_beside_the_one_that_answers() {
    let base = node(network("base"), 1, 1_500_000);
    let sepolia = node(network("base-sepolia"), 1, 20_000_000);
    let route = |name: &str, url: String| Route {
        network: network(name),
        endpoints: vec![url],
    };
    let both = cli::balances(
        &[
            route("base", base.url()),
            route("base-sepolia", sepolia.url()),
        ],
        OWNER,
        soon(),
    );
    let entries = data(&both)["networks"].clone();
    assert_eq!(entries[0]["network"], "eip155:8453");
    assert_eq!(entries[0]["balance"]["amount"], "1.5");
    assert_eq!(entries[1]["network"], "eip155:84532");
    assert_eq!(entries[1]["balance"]["amount"], "20");
    assert_eq!(
        entries[1]["balance"]["contract"],
        network("base-sepolia").usdc
    );

    // A closed endpoint, and one of the wrong chain.
    let foreign = node(network("base"), 1, 5);
    for (url, code) in [
        (closed_url(), "RPC_UNAVAILABLE"),
        (foreign.url(), "WRONG_CHAIN"),
    ] {
        let one = cli::balances(
            &[route("base", base.url()), route("base-sepolia", url)],
            OWNER,
            soon(),
        );
        let entries = data(&one)["networks"].clone();
        assert_eq!(entries[0]["balance"]["units"], "1500000");
        assert!(entries[0].get("error").is_none(), "{entries}");
        assert_eq!(entries[1]["error"]["code"], code);
        assert!(entries[1].get("balance").is_none(), "{entries}");
    }
}
