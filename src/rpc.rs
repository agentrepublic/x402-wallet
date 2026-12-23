//! A small JSON-RPC client over HTTP: endpoints in order, a check of each
//! endpoint's chain id, and sets of reads that come from one endpoint and
//! one block.
//!
//! An endpoint is left for the next one on a network error, a timeout, any
//! HTTP status other than 200, a body that is not a JSON-RPC answer, an
//! answer of the wrong form, and any JSON-RPC error. The next endpoint then
//! gives the whole set again; values of two endpoints are never mixed.

use std::time::{Duration, Instant};

use alloy_primitives::{Address, B256, hex};
use serde_json::{Value, json};

use crate::output;

/// The longest time one request may take.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// The largest response body that is read, in bytes.
pub const MAX_BODY: u64 = 4 * 1024 * 1024;

/// An endpoint that was tried and why it gave no usable answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tried {
    /// The scheme and host of the endpoint; never its path or query.
    pub host: String,
    pub reason: String,
}

/// Why a set of reads failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RpcError {
    /// No endpoint gave the whole set.
    Unavailable { tried: Vec<Tried> },
    /// An endpoint reported another chain id. Nothing more is asked.
    WrongChain { host: String, reported: u64 },
}

/// Why one endpoint gave no usable answer; the text is for [`Tried`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unusable(pub String);

struct Endpoint {
    url: String,
    host: String,
    /// Whether `eth_chainId` of this endpoint has been checked.
    checked: bool,
}

/// A client for one network: its endpoints in order, and the deadline of the
/// whole call. After the deadline no new request starts; a request already
/// started runs to its own [`REQUEST_TIMEOUT`].
pub struct Client {
    chain_id: u64,
    endpoints: Vec<Endpoint>,
    /// The endpoint that gave the last set; the next set starts there.
    current: usize,
    deadline: Instant,
    agent: ureq::Agent,
}

impl Client {
    /// A client for the chain `chain_id` over `urls`, tried in this order.
    /// Every URL must be an `http` or `https` URL with a host.
    pub fn new(chain_id: u64, urls: &[String], deadline: Instant) -> Client {
        let config = ureq::Agent::config_builder()
            // A status other than 200 is a reason to try the next endpoint,
            // not an error of the request itself.
            .http_status_as_error(false)
            // A redirect would send the request to an address outside the list.
            .max_redirects(0)
            .timeout_global(Some(REQUEST_TIMEOUT))
            .build();
        let endpoints = urls
            .iter()
            .map(|url| Endpoint {
                url: url.clone(),
                host: output::rpc_host(url),
                checked: false,
            })
            .collect();
        Client {
            chain_id,
            endpoints,
            current: 0,
            deadline,
            agent: config.into(),
        }
    }

    /// Runs `read` against one endpoint after another, starting with the one
    /// that gave the last set, until one gives everything that `read` asks
    /// for. Each endpoint is tried once. All values of the result come from
    /// the same endpoint.
    pub fn read_set<T>(
        &mut self,
        read: impl Fn(&Reader) -> Result<T, Unusable>,
    ) -> Result<T, RpcError> {
        let mut tried = Vec::new();
        let count = self.endpoints.len();
        for step in 0..count {
            let index = (self.current + step) % count;
            let host = self.endpoints[index].host.clone();
            let reader = Reader {
                agent: &self.agent,
                url: &self.endpoints[index].url,
                deadline: self.deadline,
            };
            if !self.endpoints[index].checked {
                match reader.request("eth_chainId", json!([]), parse_quantity_u64) {
                    Ok(id) if id == self.chain_id => {}
                    Ok(reported) => return Err(RpcError::WrongChain { host, reported }),
                    Err(Unusable(reason)) => {
                        tried.push(Tried { host, reason });
                        continue;
                    }
                }
            }
            let result = read(&reader);
            self.endpoints[index].checked = true;
            match result {
                Ok(value) => {
                    self.current = index;
                    return Ok(value);
                }
                Err(Unusable(reason)) => tried.push(Tried { host, reason }),
            }
        }
        Err(RpcError::Unavailable { tried })
    }
}

/// The block tags that the wallet reads at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockTag {
    Latest,
    Safe,
}

impl BlockTag {
    const fn name(self) -> &'static str {
        match self {
            BlockTag::Latest => "latest",
            BlockTag::Safe => "safe",
        }
    }
}

/// One endpoint, whose chain id was checked, during one set of reads.
pub struct Reader<'a> {
    agent: &'a ureq::Agent,
    url: &'a str,
    deadline: Instant,
}

impl Reader<'_> {
    /// The hash of the block that `tag` names now.
    pub fn block_hash(&self, tag: BlockTag) -> Result<B256, Unusable> {
        self.request(
            "eth_getBlockByNumber",
            json!([tag.name(), false]),
            |block| {
                let bytes = parse_data(block.get("hash")?)?;
                B256::try_from(bytes.as_slice()).ok()
            },
        )
    }

    /// Calls a view function of `contract` at the block with this hash
    /// (EIP-1898). An endpoint that does not have the block, or no longer
    /// has it in its chain, gives an error instead of a value of another
    /// block.
    pub fn call_at(
        &self,
        block: B256,
        contract: Address,
        data: &[u8],
    ) -> Result<Vec<u8>, Unusable> {
        let params = json!([
            {"to": contract.to_checksum(None), "data": hex::encode_prefixed(data)},
            {"blockHash": block.to_string(), "requireCanonical": true},
        ]);
        self.request("eth_call", params, parse_data)
    }

    /// Sends one JSON-RPC request and decodes its `result`.
    fn request<T>(
        &self,
        method: &str,
        params: Value,
        decode: impl Fn(&Value) -> Option<T>,
    ) -> Result<T, Unusable> {
        let result = self.result(method, &params).map_err(Unusable)?;
        decode(&result)
            .ok_or_else(|| Unusable(format!("the answer to {method} has an unexpected form")))
    }

    /// The `result` of one JSON-RPC request, or the reason why there is none.
    fn result(&self, method: &str, params: &Value) -> Result<Value, String> {
        if Instant::now() >= self.deadline {
            return Err("not asked: the time of the call ran out".to_owned());
        }
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        let mut response = self
            .agent
            .post(self.url)
            .header("content-type", "application/json")
            .send(body.to_string())
            .map_err(|error| transport_reason(&error))?;
        let status = response.status().as_u16();
        if status != 200 {
            return Err(format!("HTTP status {status}"));
        }
        let text = response
            .body_mut()
            .with_config()
            .limit(MAX_BODY)
            .read_to_string()
            .map_err(|error| transport_reason(&error))?;
        let answer: Value =
            serde_json::from_str(&text).map_err(|_| "the answer is not JSON".to_owned())?;
        // JSON-RPC 2.0 has no `error` beside a result; some nodes send null.
        if let Some(error) = answer.get("error").filter(|error| !error.is_null()) {
            return Err(self.error_reason(error));
        }
        answer
            .get("result")
            .cloned()
            .ok_or_else(|| "the answer has neither result nor error".to_owned())
    }

    /// The reason for a JSON-RPC `error` object: its code, and the message
    /// of the node when the URL of the endpoint cannot carry an access key.
    fn error_reason(&self, error: &Value) -> String {
        let code = match error.get("code").and_then(Value::as_i64) {
            Some(code) => code.to_string(),
            None => "without a code".to_owned(),
        };
        let message = error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or_default();
        match output::text_of_node(message, self.url) {
            Some(message) => output::foreign_text(&format!("JSON-RPC error {code}: {message}")),
            None => format!(
                "JSON-RPC error {code}; the text of the node is not shown, \
                 because it may repeat an access key of the URL"
            ),
        }
    }
}

/// A short reason for a transport failure. It names no part of the URL.
fn transport_reason(error: &ureq::Error) -> String {
    match error {
        ureq::Error::Timeout(_) => "no answer in time".to_owned(),
        ureq::Error::HostNotFound => "host not found".to_owned(),
        ureq::Error::ConnectionFailed => "connection failed".to_owned(),
        ureq::Error::Io(io) => format!("connection failed: {}", io.kind()),
        ureq::Error::Tls(_) | ureq::Error::Rustls(_) | ureq::Error::Pem(_) => {
            "TLS failed".to_owned()
        }
        ureq::Error::BodyExceedsLimit(_) => "the answer is too large".to_owned(),
        ureq::Error::ConnectProxyFailed(_) | ureq::Error::InvalidProxyUrl => {
            "the proxy failed".to_owned()
        }
        _ => "the request failed".to_owned(),
    }
}

/// Parses a JSON-RPC quantity (`"0x..."`; leading zeros are accepted) that
/// fits in 64 bits. The parser of the standard library would also take a
/// sign.
fn parse_quantity_u64(value: &Value) -> Option<u64> {
    let digits = value.as_str()?.strip_prefix("0x")?;
    let valid = !digits.is_empty()
        && digits.len() <= 16
        && digits.bytes().all(|byte| byte.is_ascii_hexdigit());
    if !valid {
        return None;
    }
    u64::from_str_radix(digits, 16).ok()
}

/// Parses JSON-RPC data (`"0x..."`, an even number of hexadecimal digits).
fn parse_data(value: &Value) -> Option<Vec<u8>> {
    let digits = value.as_str()?.strip_prefix("0x")?;
    // The decoder alone would take a second prefix.
    if !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    hex::decode(digits).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quantities_and_data() {
        assert_eq!(parse_quantity_u64(&json!("0x2105")), Some(8453));
        assert_eq!(parse_quantity_u64(&json!("0x0")), Some(0));
        assert_eq!(
            parse_quantity_u64(&json!("0xffffffffffffffff")),
            Some(u64::MAX)
        );
        let bad = [
            json!("2105"),
            json!("0x"),
            json!(8453),
            json!("0xg"),
            json!("0x+1"),
            json!("0x-1"),
            json!("0x1_0"),
            json!("0x 1"),
            json!("0X1"),
            json!("0x1ffffffffffffffff"),
        ];
        for value in &bad {
            assert_eq!(parse_quantity_u64(value), None, "{value}");
        }
        assert_eq!(parse_data(&json!("0x")), Some(vec![]));
        assert_eq!(parse_data(&json!("0x0a0b")), Some(vec![10, 11]));
        assert_eq!(parse_data(&json!("0x0")), None);
        assert_eq!(parse_data(&json!("0x0x0a")), None);
        assert_eq!(parse_data(&json!("0a0b")), None);
    }
}
