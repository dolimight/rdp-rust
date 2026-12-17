//! Ties the HTTP login to the TLS connection it travels in (`tls-server-end-point`, RFC 5929).
//!
//! RD Gateways require this by default and drop the connection when it is missing.

use sha2::{Digest as _, Sha256, Sha384, Sha512};
use x509_cert::Certificate;
use x509_cert::der::{self, Encode as _};

const HEADER_SIZE: usize = 32;
const PREFIX: &[u8] = b"tls-server-end-point:";

const SHA384_WITH_RSA: &str = "1.2.840.113549.1.1.12";
const SHA512_WITH_RSA: &str = "1.2.840.113549.1.1.13";
const ECDSA_WITH_SHA384: &str = "1.2.840.10045.4.3.3";
const ECDSA_WITH_SHA512: &str = "1.2.840.10045.4.3.4";

/// Builds the `SEC_CHANNEL_BINDINGS` buffer for the certificate the gateway presented.
pub(crate) fn server_end_point(certificate: &Certificate) -> Result<Vec<u8>, der::Error> {
    let encoded = certificate.to_der()?;
    let algorithm = certificate.signature_algorithm().oid.to_string();
    Ok(security_buffer(&certificate_hash(&encoded, &algorithm)))
}

/// Hashes with the algorithm of the certificate's signature, and at least with SHA-256.
fn certificate_hash(encoded: &[u8], signature_algorithm: &str) -> Vec<u8> {
    match signature_algorithm {
        SHA384_WITH_RSA | ECDSA_WITH_SHA384 => Sha384::digest(encoded).to_vec(),
        SHA512_WITH_RSA | ECDSA_WITH_SHA512 => Sha512::digest(encoded).to_vec(),
        _ => Sha256::digest(encoded).to_vec(),
    }
}

/// Only the last two fields of the header are used: length and offset of the application data.
fn security_buffer(hash: &[u8]) -> Vec<u8> {
    let length = u32::try_from(PREFIX.len() + hash.len()).expect("a hash is short");
    let mut buffer = vec![0; HEADER_SIZE];
    buffer[24..28].copy_from_slice(&length.to_le_bytes());
    buffer[28..32].copy_from_slice(&32u32.to_le_bytes());
    buffer.extend_from_slice(PREFIX);
    buffer.extend_from_slice(hash);
    buffer
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_follows_the_signature() {
        assert_eq!(certificate_hash(b"x", "1.2.840.113549.1.1.5").len(), 32);
        assert_eq!(certificate_hash(b"x", "1.2.840.113549.1.1.11").len(), 32);
        assert_eq!(certificate_hash(b"x", SHA384_WITH_RSA).len(), 48);
        assert_eq!(certificate_hash(b"x", ECDSA_WITH_SHA512).len(), 64);
    }

    #[test]
    fn buffer_points_at_the_application_data() {
        let buffer = security_buffer(&[7; 32]);
        assert_eq!(buffer[..24], [0; 24]);
        assert_eq!(buffer[24..32], [53, 0, 0, 0, 32, 0, 0, 0]);
        assert_eq!(buffer[32..53], *b"tls-server-end-point:");
        assert_eq!(buffer[53..], [7; 32]);
    }
}
