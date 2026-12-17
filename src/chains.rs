//! The networks the wallet pays on and the USDC contract of each.

/// A network of the wallet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Network {
    /// The short name, as `--network` will accept it.
    pub name: &'static str,
    pub chain_id: u64,
    /// The USDC contract address with the EIP-55 checksum.
    pub usdc: &'static str,
}

impl Network {
    /// The CAIP-2 identifier, which responses use for the network.
    pub fn caip2(&self) -> String {
        format!("eip155:{}", self.chain_id)
    }
}

/// Every network of the wallet, the main network first.
pub const NETWORKS: &[Network] = &[
    Network {
        name: "base",
        chain_id: 8453,
        usdc: "0x833589fCD6eDb6E08f4c7C32D4f71b54bdA02913",
    },
    Network {
        name: "base-sepolia",
        chain_id: 84532,
        usdc: "0x036CbD53842c5426634e7929541eC2318f3dCF7e",
    },
];

#[cfg(test)]
mod tests {
    use super::*;
    use alloy_primitives::Address;

    #[test]
    fn usdc_addresses_carry_a_valid_checksum() {
        for network in NETWORKS {
            let address = Address::parse_checksummed(network.usdc, None)
                .unwrap_or_else(|_| panic!("{}: {}", network.name, network.usdc));
            assert_eq!(address.to_checksum(None), network.usdc, "{}", network.name);
        }
    }

    #[test]
    fn networks_are_named_by_caip2() {
        let ids: Vec<String> = NETWORKS.iter().map(Network::caip2).collect();
        assert_eq!(ids, ["eip155:8453", "eip155:84532"]);
    }
}
