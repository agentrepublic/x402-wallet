//! The networks the wallet pays on, the USDC contract of each, and the RPC
//! endpoints to read them through.

use alloy_primitives::{Address, B256, U256, keccak256};

use crate::output;

/// The symbol of the token the wallet pays in.
pub const USDC_SYMBOL: &str = "USDC";

/// The decimals of USDC on every network of the wallet.
pub const USDC_DECIMALS: u8 = 6;

/// A network of the wallet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Network {
    /// The short name, as `--network` accepts it.
    pub name: &'static str,
    pub chain_id: u64,
    /// The USDC contract address with the EIP-55 checksum.
    pub usdc: &'static str,
    /// The `name` of the EIP-712 domain of the USDC contract. It differs
    /// between the networks.
    pub domain_name: &'static str,
    /// The `version` of the same domain.
    pub domain_version: &'static str,
    /// The RPC endpoints, tried in this order.
    pub rpc: &'static [&'static str],
    /// The explorer page of a transaction is this prefix and the hash.
    pub explorer: &'static str,
}

/// Every network of the wallet, the main network first.
pub const NETWORKS: &[Network] = &[
    Network {
        name: "base",
        chain_id: 8453,
        usdc: "0x833589fCD6eDb6E08f4c7C32D4f71b54bdA02913",
        domain_name: "USD Coin",
        domain_version: "2",
        rpc: &[
            "https://mainnet.base.org",
            "https://base.drpc.org",
            "https://base-rpc.publicnode.com",
        ],
        explorer: "https://basescan.org/tx/",
    },
    Network {
        name: "base-sepolia",
        chain_id: 84532,
        usdc: "0x036CbD53842c5426634e7929541eC2318f3dCF7e",
        domain_name: "USDC",
        domain_version: "2",
        rpc: &[
            "https://sepolia.base.org",
            "https://base-sepolia-rpc.publicnode.com",
        ],
        explorer: "https://sepolia.basescan.org/tx/",
    },
];

impl Network {
    /// The CAIP-2 identifier, which responses use for the network.
    pub fn caip2(&self) -> String {
        format!("eip155:{}", self.chain_id)
    }

    /// The address of the USDC contract.
    pub fn usdc_address(&self) -> Address {
        Address::parse_checksummed(self.usdc, None)
            .expect("a unit test checks every address of the table")
    }

    /// The EIP-712 domain separator of the USDC contract, computed from this
    /// row of the table.
    pub fn domain_separator(&self) -> B256 {
        const DOMAIN_TYPE: &str =
            "EIP712Domain(string name,string version,uint256 chainId,address verifyingContract)";
        let words = [
            keccak256(DOMAIN_TYPE),
            keccak256(self.domain_name),
            keccak256(self.domain_version),
            U256::from(self.chain_id).into(),
            self.usdc_address().into_word(),
        ];
        keccak256(words.concat())
    }
}

/// The network that a `--network` value names: a name of the table or its
/// CAIP-2 identifier.
pub fn parse(text: &str) -> Option<&'static Network> {
    NETWORKS
        .iter()
        .find(|network| text == network.name || text == network.caip2())
}

/// A network and the RPC endpoints to ask, in order: those of the table, or
/// the one that `--rpc` gives.
#[derive(Clone)]
pub struct Route {
    pub network: &'static Network,
    pub endpoints: Vec<String>,
}

/// Shows only the scheme and host of each endpoint: the path, the query and
/// the user part of a URL from `--rpc` often carry an access key.
impl std::fmt::Debug for Route {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let endpoints: Vec<String> = self
            .endpoints
            .iter()
            .map(|url| output::rpc_host(url))
            .collect();
        formatter
            .debug_struct("Route")
            .field("network", &self.network.name)
            .field("endpoints", &endpoints)
            .finish()
    }
}

impl Route {
    /// A network with the endpoints of the table.
    pub fn from_table(network: &'static Network) -> Route {
        Route {
            network,
            endpoints: network.rpc.iter().map(|url| (*url).to_owned()).collect(),
        }
    }

    /// A client for this network and these endpoints, for a call that ends
    /// at `deadline`.
    pub fn client(&self, deadline: std::time::Instant) -> crate::rpc::Client {
        crate::rpc::Client::new(self.network.chain_id, &self.endpoints, deadline)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usdc_addresses_carry_a_valid_checksum() {
        for network in NETWORKS {
            assert_eq!(
                network.usdc_address().to_checksum(None),
                network.usdc,
                "{}",
                network.name
            );
        }
    }

    #[test]
    fn domain_separators_are_those_of_the_contracts() {
        // What DOMAIN_SEPARATOR() of each contract answered on 2026-12-13.
        let expected = [
            "0x02fa7265e7c5d81118673727957699e4d68f74cd74b7db77da710fe8a2c7834f",
            "0x71f17a3b2ff373b803d70a5a07c046c1a2bc8e89c09ef722fcb047abe94c9818",
        ];
        let computed: Vec<String> = NETWORKS
            .iter()
            .map(|network| network.domain_separator().to_string())
            .collect();
        assert_eq!(computed, expected);
    }

    #[test]
    fn network_values_are_names_and_caip2_identifiers_only() {
        for (text, chain_id) in [
            ("base", 8453),
            ("eip155:8453", 8453),
            ("base-sepolia", 84532),
            ("eip155:84532", 84532),
        ] {
            assert_eq!(
                parse(text).map(|network| network.chain_id),
                Some(chain_id),
                "{text}"
            );
        }
        for text in [
            "",
            "Base",
            "base-mainnet",
            "8453",
            "eip155:",
            "eip155:08453",
            "eip155:1",
            " base",
        ] {
            assert_eq!(parse(text), None, "{text:?}");
        }
    }

    #[test]
    fn every_network_has_at_least_two_https_endpoints() {
        for network in NETWORKS {
            assert!(network.rpc.len() >= 2, "{}", network.name);
            for url in network.rpc {
                assert!(url.starts_with("https://"), "{url}");
            }
        }
    }

    #[test]
    fn the_debug_form_of_a_route_shows_only_scheme_and_host() {
        let key = "k3y0nly4test";
        let route = Route {
            network: &NETWORKS[0],
            endpoints: vec![
                format!("https://user:{key}@rpc.example.org/v2/{key}?apikey={key}"),
                format!("not a url {key}"),
            ],
        };
        // Control: the endpoints carry the key.
        assert!(route.endpoints.iter().all(|url| url.contains(key)));
        let shown = format!("{route:?}");
        assert!(!shown.contains(key), "{shown}");
        assert!(
            shown.contains(r#"endpoints: ["https://rpc.example.org", "an invalid endpoint"]"#),
            "{shown}"
        );
    }
}
