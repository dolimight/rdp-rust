//! Enough of NTLM in SPNEGO to see whether a login carries the right channel binding, which is what
//! real gateways insist on. The password is not checked.

use anyhow::{Context as _, ensure};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use md5::{Digest as _, Md5};
use sha2::{Sha256, Sha384};

/// The answer to the first message, for the `WWW-Authenticate` header.
pub fn challenge() -> String {
    let name: Vec<u8> = "TEST".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut info = Vec::new();
    // Domain and computer, the time, and the end mark.
    for (kind, value) in [(2u16, &name[..]), (1, &name), (7, &133_800_000_000_000_000u64.to_le_bytes()), (0, &[])] {
        info.extend(kind.to_le_bytes());
        info.extend((value.len() as u16).to_le_bytes());
        info.extend(value);
    }
    let field = |length: usize, offset: usize| {
        [&(length as u16).to_le_bytes()[..], &(length as u16).to_le_bytes(), &(offset as u32).to_le_bytes()].concat()
    };
    let message = [
        &b"NTLMSSP\0\x02\0\0\0"[..],
        &field(name.len(), 56),
        &0xE289_8215u32.to_le_bytes(),
        &[1, 2, 3, 4, 5, 6, 7, 8],
        &[0; 8],
        &field(info.len(), 56 + name.len()),
        &[10, 0, 0x5D, 0x58, 0, 0, 0, 15],
        &name,
        &info,
    ]
    .concat();
    const NTLM: [u8; 12] = [6, 10, 0x2B, 6, 1, 4, 1, 0x82, 0x37, 2, 2, 10];
    let answer = [
        tagged(0xA0, &[10, 1, 1]),
        tagged(0xA1, &NTLM),
        tagged(0xA2, &tagged(4, &message)),
    ]
    .concat();
    format!("Negotiate {}", STANDARD.encode(tagged(0xA1, &tagged(0x30, &answer))))
}

/// Whether the last message is bound to the connection with this certificate.
pub fn is_bound(authorization: &str, certificate: &[u8]) -> anyhow::Result<bool> {
    let token = STANDARD.decode(authorization.strip_prefix("Negotiate ").context("not a Negotiate login")?)?;
    let start = token.windows(12).position(|part| part == b"NTLMSSP\0\x03\0\0\0").context("not the last NTLM message")?;
    let message = &token[start..];
    let length = usize::from(u16::from_le_bytes([message[20], message[21]]));
    let offset = u32::from_le_bytes(message[24..28].try_into()?) as usize;
    let response = message.get(offset..offset + length).context("a cut-off message")?;
    ensure!(length > 44, "not an NTLMv2 response");
    let mut pairs = &response[44..];
    while let [kind, 0, low, high, rest @ ..] = pairs
        && *kind != 0
    {
        let (value, next) = rest.split_at(usize::from(u16::from_le_bytes([*low, *high])));
        if *kind == 10 {
            return Ok(value == expected(certificate));
        }
        pairs = next;
    }
    Ok(false)
}

/// MD5 over the `gss_channel_bindings_struct`. The hash in it is the one the certificate is signed with.
fn expected(certificate: &[u8]) -> [u8; 16] {
    const ECDSA_WITH_SHA384: [u8; 8] = [0x2A, 0x86, 0x48, 0xCE, 0x3D, 4, 3, 3];
    let hash = match certificate.windows(8).any(|part| part == ECDSA_WITH_SHA384) {
        true => Sha384::digest(certificate).to_vec(),
        false => Sha256::digest(certificate).to_vec(),
    };
    let data = [&b"tls-server-end-point:"[..], &hash].concat();
    Md5::digest([&[0; 16][..], &(data.len() as u32).to_le_bytes(), &data].concat()).into()
}

fn tagged(tag: u8, body: &[u8]) -> Vec<u8> {
    let length = body.len();
    let head = match length {
        0..128 => vec![tag, length as u8],
        128..256 => vec![tag, 0x81, length as u8],
        _ => vec![tag, 0x82, (length >> 8) as u8, length as u8],
    };
    [head, body.to_vec()].concat()
}
