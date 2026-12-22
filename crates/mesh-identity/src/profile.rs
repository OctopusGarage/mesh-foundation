//! Wire identity for a host-selected protocol. Never take domains from a peer.
use sha2::{Digest, Sha256};

/// Fixed domain prefixes preserve a protocol's existing IDs and signed bytes.
/// Use distinct, nonempty prefixes. IDs alone grant no authority.
pub struct IdentityProfile {
    pub account_domain: &'static [u8],
    pub device_domain: &'static [u8],
    pub certificate_domain: &'static [u8],
}

impl IdentityProfile {
    pub fn account_id(&self, account: &[u8; 32]) -> String {
        fingerprint(self.account_domain, account)
    }

    pub fn device_id(&self, device: &[u8; 32]) -> String {
        fingerprint(self.device_domain, device)
    }

    /// Canonical bytes for both issuer signing and verifier input.
    pub fn certificate_message(&self, account: &[u8; 32], device: &[u8; 32]) -> Vec<u8> {
        [self.certificate_domain, account, device].concat()
    }
}

fn fingerprint(domain: &[u8], key: &[u8; 32]) -> String {
    let digest = Sha256::new()
        .chain_update(domain)
        .chain_update(key)
        .finalize();
    hex::encode(&digest[..16])
}

#[test]
fn foundation_wire_domains_are_stable() {
    let key = [7; 32];
    assert_eq!(
        crate::FOUNDATION.account_id(&key),
        "3d9644b589266b416755f023190a19cf"
    );
    assert_eq!(
        crate::FOUNDATION.device_id(&key),
        "7d52c853585c894059edb2175e8e8c25"
    );
    let mut original = b"mesh-foundation-device-cert-v1".to_vec();
    original.extend_from_slice(&key);
    original.extend_from_slice(&[8; 32]);
    assert_eq!(
        crate::FOUNDATION.certificate_message(&key, &[8; 32]),
        original
    );
}
