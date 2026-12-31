//! The certificate of the server: a P-256 key that signs itself, in DER by hand.

use ring::rand::{SecureRandom, SystemRandom};
use ring::signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair};

/// Phones refuse a certificate valid for more than 825 days.
const DAYS: u64 = 800;
/// Made again at this age, well before the end.
pub const RENEW: u64 = 700 * 86400;

/// `made` is in seconds since 1970. Gives the PKCS#8 key and the certificate.
pub fn make(made: u64) -> Option<(Vec<u8>, Vec<u8>)> {
    let random = SystemRandom::new();
    let kind = &ECDSA_P256_SHA256_ASN1_SIGNING;
    let key = EcdsaKeyPair::generate_pkcs8(kind, &random).ok()?;
    let pair = EcdsaKeyPair::from_pkcs8(kind, key.as_ref(), &random).ok()?;
    let mut serial = [0; 16];
    random.fill(&mut serial).ok()?;
    // Positive, with no useless zero in front.
    serial[0] = serial[0] & 0x7f | 0x40;

    let ecdsa_sha256 = seq(&[&oid(&[0x2a, 0x86, 0x48, 0xce, 0x3d, 4, 3, 2])]);
    // Anyone on the network can read this: the name says nothing of the PC.
    let common_name = seq(&[&oid(&[0x55, 4, 3]), &der(0x0c, &[b"ilot"])]);
    let name = seq(&[&der(0x31, &[&common_name])]);
    let validity = seq(&[
        &der(0x17, &[utc(made.saturating_sub(86400)).as_bytes()]),
        &der(0x17, &[utc(made + DAYS * 86400).as_bytes()]),
    ]);
    let public = seq(&[
        &seq(&[
            &oid(&[0x2a, 0x86, 0x48, 0xce, 0x3d, 2, 1]),
            &oid(&[0x2a, 0x86, 0x48, 0xce, 0x3d, 3, 1, 7]),
        ]),
        &der(3, &[&[0], pair.public_key().as_ref()]),
    ]);
    let alt_name = der(4, &[&seq(&[&der(0x82, &[b"ilot"])])]);
    let server_only = der(4, &[&seq(&[&oid(&[0x2b, 6, 1, 5, 5, 7, 3, 1])])]);
    let extensions = seq(&[
        &seq(&[&oid(&[0x55, 0x1d, 0x11]), &alt_name]),
        &seq(&[&oid(&[0x55, 0x1d, 0x25]), &server_only]),
    ]);
    let content = seq(&[
        &der(0xa0, &[&der(2, &[&[2]])]),
        &der(2, &[&serial]),
        &ecdsa_sha256,
        &name,
        &validity,
        &name,
        &public,
        &der(0xa3, &[&extensions]),
    ]);
    let signature = pair.sign(&random, &content).ok()?;
    let certificate = seq(&[
        &content,
        &ecdsa_sha256,
        &der(3, &[&[0], signature.as_ref()]),
    ]);
    Some((key.as_ref().to_vec(), certificate))
}

fn der(tag: u8, parts: &[&[u8]]) -> Vec<u8> {
    let content = parts.concat();
    let mut out = vec![tag];
    match content.len() {
        n @ 0..0x80 => out.push(n as u8),
        n @ 0x80..0x100 => out.extend([0x81, n as u8]),
        n => out.extend([0x82, (n >> 8) as u8, n as u8]),
    }
    out.extend(content);
    out
}

fn seq(parts: &[&[u8]]) -> Vec<u8> {
    der(0x30, parts)
}

fn oid(bytes: &[u8]) -> Vec<u8> {
    der(6, &[bytes])
}

/// A UTCTime, right until 2049.
fn utc(seconds: u64) -> String {
    let (mut days, time) = (seconds / 86400, seconds % 86400);
    let leap = |y: u64| y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400));
    let mut year = 1970;
    while days >= 365 + leap(year) as u64 {
        days -= 365 + leap(year) as u64;
        year += 1;
    }
    let february = 28 + leap(year) as u64;
    let mut month = 1;
    for length in [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31] {
        if days < length {
            break;
        }
        days -= length;
        month += 1;
    }
    format!(
        "{:02}{month:02}{:02}{:02}{:02}{:02}Z",
        year % 100,
        days + 1,
        time / 3600,
        time / 60 % 60,
        time % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(utc(0), "700101000000Z");
        assert_eq!(utc(951_782_400), "000229000000Z");
        assert_eq!(utc(1_798_761_599), "261231235959Z");
        assert_eq!(utc(1_798_761_600), "270101000000Z");
    }

    #[test]
    fn long_contents_announce_their_length() {
        assert_eq!(der(4, &[&[7; 200]])[..3], [4, 0x81, 200]);
        assert_eq!(der(4, &[&[7; 300]])[..4], [4, 0x82, 1, 44]);
    }
}
