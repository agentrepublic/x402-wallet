//! USDC of a network: reading balances, and the amount object of responses.

use alloy_primitives::{Address, U256};
use serde_json::{Value, json};

use crate::chains::{Network, USDC_DECIMALS, USDC_SYMBOL};
use crate::output;
use crate::rpc::{BlockTag, Client, RpcError, Unusable};

/// `balanceOf(address)`: the first four bytes of its Keccak-256 hash.
const BALANCE_OF: [u8; 4] = [0x70, 0xa0, 0x82, 0x31];

/// The USDC balance of `owner` on `network` at the latest block, in minimal
/// units.
pub fn balance(client: &mut Client, network: &Network, owner: Address) -> Result<U256, RpcError> {
    let contract = network.usdc_address();
    let mut data = BALANCE_OF.to_vec();
    data.extend_from_slice(owner.into_word().as_slice());
    client.read_set(|reader| {
        let block = reader.block_hash(BlockTag::Latest)?;
        let answer = reader.call_at(block, contract, &data)?;
        word(&answer).ok_or_else(|| Unusable("the answer to balanceOf is not a number".to_owned()))
    })
}

/// ABI-encoded data that is exactly one 32-byte word, as a number.
pub fn word(data: &[u8]) -> Option<U256> {
    (data.len() == 32).then(|| U256::from_be_slice(data))
}

/// The amount object of `units` of the USDC of `network`.
pub fn amount(network: &Network, units: U256) -> Value {
    json!({
        "symbol": USDC_SYMBOL,
        "contract": network.usdc,
        "decimals": USDC_DECIMALS,
        "amount": output::format_units(units, USDC_DECIMALS),
        "units": units.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloy_primitives::keccak256;

    #[test]
    fn the_selector_is_the_hash_of_the_signature() {
        assert_eq!(BALANCE_OF, keccak256("balanceOf(address)")[..4]);
    }

    #[test]
    fn a_number_is_exactly_one_word() {
        let mut data = [0u8; 32];
        data[31] = 7;
        assert_eq!(word(&data), Some(U256::from(7)));
        assert_eq!(word(&[]), None);
        assert_eq!(word(&data[..31]), None);
        assert_eq!(word(&[0u8; 64]), None);
    }
}
