//! Pure-Rust RSA PKCS#1 v1.5 SHA-256 signature verification, strict RFC 4648 base64,
//! and `<RSAKeyValue>` public-key XML parsing.

use std::cmp::Ordering;
use std::path::Path;

use sha2::{Digest, Sha256};
use thiserror::Error;

/// Embedded production update-signing public keys (primary + backup, RSA-3072).
pub const EMBEDDED_PUBLIC_KEYS_XML: &str = include_str!("../keys/public-keys.xml");

/// Maximum allowed size of an external public-key XML file (64 KiB).
const MAX_KEY_FILE_BYTES: u64 = 64 * 1024;

/// DER-encoded DigestInfo prefix for SHA-256 with NULL parameters (RFC 8017 §9.2):
/// `3031300d060960864801650304020105000420` (19 bytes).
const DIGEST_INFO_SHA256: [u8; 19] = [
    0x30, 0x31, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01, 0x05,
    0x00, 0x04, 0x20,
];

/// Minimum RSA modulus length in bytes for PKCS#1 v1.5 SHA-256:
/// `0x00 0x01` (2) + at least 8 bytes `0xFF` (8) + `0x00` (1) + DigestInfo (19) + SHA-256 (32) = 62.
const MIN_MODULUS_BYTES: usize = 2 + 8 + 1 + DIGEST_INFO_SHA256.len() + 32;

/// Errors returned while decoding base64 or parsing RSA public keys.
#[derive(Debug, Error)]
pub enum RsaKeyError {
    #[error("invalid base64 encoding")]
    InvalidBase64,
    #[error("key file contains private key material and was rejected")]
    PrivateKeyRejected,
    #[error("malformed public-key XML: {0}")]
    MalformedXml(String),
    #[error("no valid public keys found in XML")]
    NoKeys,
    #[error("invalid RSA public key parameters: {0}")]
    InvalidKey(String),
    #[error("failed to read public-key file: {0}")]
    Io(#[from] std::io::Error),
}

/// An RSA public key (unsigned big-endian modulus and exponent).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RsaPublicKey {
    pub modulus: Vec<u8>,
    pub exponent: Vec<u8>,
}

impl RsaPublicKey {
    /// Verifies a raw PKCS#1 v1.5 SHA-256 signature over `data` against this key.
    pub fn verify_raw(&self, data: &[u8], sig: &[u8]) -> bool {
        verify_pkcs1v15_sha256(data, sig, &self.modulus, &self.exponent)
    }
}

/// Strict RFC 4648 standard base64 decoder.
///
/// Rejects whitespace, non-alphabet characters, lengths not divisible by 4,
/// misplaced padding, and non-zero canonical padding bits.
pub fn decode_base64_strict(input: &str) -> Result<Vec<u8>, RsaKeyError> {
    let bytes = input.as_bytes();
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    if !bytes.len().is_multiple_of(4) {
        return Err(RsaKeyError::InvalidBase64);
    }

    let mut out = Vec::with_capacity((bytes.len() / 4) * 3);
    let chunks = bytes.chunks_exact(4);
    let total_chunks = chunks.len();

    for (idx, chunk) in chunks.enumerate() {
        let is_last = idx + 1 == total_chunks;
        let a = b64_val(chunk[0]).ok_or(RsaKeyError::InvalidBase64)?;
        let b = b64_val(chunk[1]).ok_or(RsaKeyError::InvalidBase64)?;

        if chunk[2] == b'=' {
            if !is_last || chunk[3] != b'=' {
                return Err(RsaKeyError::InvalidBase64);
            }
            if (b & 0x0f) != 0 {
                return Err(RsaKeyError::InvalidBase64);
            }
            out.push((a << 2) | (b >> 4));
        } else if chunk[3] == b'=' {
            if !is_last {
                return Err(RsaKeyError::InvalidBase64);
            }
            let c = b64_val(chunk[2]).ok_or(RsaKeyError::InvalidBase64)?;
            if (c & 0x03) != 0 {
                return Err(RsaKeyError::InvalidBase64);
            }
            out.push((a << 2) | (b >> 4));
            out.push((b << 4) | (c >> 2));
        } else {
            let c = b64_val(chunk[2]).ok_or(RsaKeyError::InvalidBase64)?;
            let d = b64_val(chunk[3]).ok_or(RsaKeyError::InvalidBase64)?;
            out.push((a << 2) | (b >> 4));
            out.push((b << 4) | (c >> 2));
            out.push((c << 6) | d);
        }
    }

    Ok(out)
}

/// Standard RFC 4648 base64 encoder.
pub fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as usize;
        out.push(TABLE[b0 >> 2] as char);
        match chunk.len() {
            1 => {
                out.push(TABLE[(b0 & 0x03) << 4] as char);
                out.push('=');
                out.push('=');
            }
            2 => {
                let b1 = chunk[1] as usize;
                out.push(TABLE[((b0 & 0x03) << 4) | (b1 >> 4)] as char);
                out.push(TABLE[(b1 & 0x0f) << 2] as char);
                out.push('=');
            }
            _ => {
                let b1 = chunk[1] as usize;
                let b2 = chunk[2] as usize;
                out.push(TABLE[((b0 & 0x03) << 4) | (b1 >> 4)] as char);
                out.push(TABLE[((b1 & 0x0f) << 2) | (b2 >> 6)] as char);
                out.push(TABLE[b2 & 0x3f] as char);
            }
        }
    }
    out
}

#[inline]
fn b64_val(b: u8) -> Option<u8> {
    match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(b - b'a' + 26),
        b'0'..=b'9' => Some(b - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

/// Decodes a single-line base64 `.sig` payload (trims outer ASCII whitespace only).
pub fn decode_signature_b64(sig_bytes: &[u8]) -> Result<Vec<u8>, RsaKeyError> {
    let text = std::str::from_utf8(sig_bytes).map_err(|_| RsaKeyError::InvalidBase64)?;
    let trimmed = text.trim_matches(|c: char| matches!(c, ' ' | '\t' | '\r' | '\n'));
    if trimmed.is_empty() {
        return Err(RsaKeyError::InvalidBase64);
    }
    decode_base64_strict(trimmed)
}

/// Decodes base64 from an XML element body where line-wrapping whitespace is permitted.
fn decode_xml_base64(text: &str) -> Result<Vec<u8>, RsaKeyError> {
    let compact: String = text
        .chars()
        .filter(|c| !matches!(c, ' ' | '\t' | '\r' | '\n'))
        .collect();
    if compact.is_empty() {
        return Err(RsaKeyError::InvalidBase64);
    }
    decode_base64_strict(&compact)
}

/// Verifies an RSA PKCS#1 v1.5 SHA-256 signature over `data`.
///
/// Requires `sig.len() == modulus_be.len()`, `sig < modulus_be`, valid odd modulus and exponent,
/// and exact constant-time equality with:
/// `0x00 || 0x01 || 0xFF..0xFF (at least 8 bytes) || 0x00 || DigestInfo(SHA-256) || SHA-256(data)`.
pub fn verify_pkcs1v15_sha256(
    data: &[u8],
    sig: &[u8],
    modulus_be: &[u8],
    exp_be: &[u8],
) -> bool {
    if modulus_be.len() < MIN_MODULUS_BYTES || sig.len() != modulus_be.len() {
        return false;
    }
    // Reject modulus with superfluous leading zero bytes or even modulus.
    if modulus_be[0] == 0 || (modulus_be[modulus_be.len() - 1] & 1) == 0 {
        return false;
    }

    // Validate exponent: strip leading zero bytes, require odd e >= 3.
    let exp = trim_leading_zeros(exp_be);
    if exp.is_empty() || (exp[exp.len() - 1] & 1) == 0 || (exp.len() == 1 && exp[0] < 3) {
        return false;
    }

    // Require 0 <= s < n (same-length big-endian unsigned comparison).
    if sig >= modulus_be {
        return false;
    }

    let Some(em) = modpow_be(sig, exp, modulus_be) else {
        return false;
    };
    if em.len() != modulus_be.len() {
        return false;
    }

    let digest = Sha256::digest(data);
    let expected_em = build_pkcs1v15_sha256_em(modulus_be.len(), &digest);

    // Constant-time full-buffer compare (rejects bad padding, bad DigestInfo, trailing garbage).
    let mut diff = 0u8;
    for (&a, &b) in em.iter().zip(expected_em.iter()) {
        diff |= a ^ b;
    }
    diff == 0
}

fn build_pkcs1v15_sha256_em(k: usize, digest: &[u8]) -> Vec<u8> {
    let t_len = DIGEST_INFO_SHA256.len() + digest.len();
    let ps_len = k - t_len - 3;
    let mut em = Vec::with_capacity(k);
    em.push(0x00);
    em.push(0x01);
    em.resize(2 + ps_len, 0xff);
    em.push(0x00);
    em.extend_from_slice(&DIGEST_INFO_SHA256);
    em.extend_from_slice(digest);
    em
}

/// Parses one or more `<RSAKeyValue><Modulus>...</Modulus><Exponent>...</Exponent></RSAKeyValue>`
/// public keys from XML. Rejects any XML containing private-key elements (`<D>`, `<P>`, `<Q>`,
/// `<DP>`, `<DQ>`, `<InverseQ>`).
pub fn parse_public_keys_xml(xml: &str) -> Result<Vec<RsaPublicKey>, RsaKeyError> {
    if contains_private_key_tag(xml) {
        return Err(RsaKeyError::PrivateKeyRejected);
    }
    let stripped = strip_xml_comments(xml)?;
    if contains_private_key_tag(&stripped) {
        return Err(RsaKeyError::PrivateKeyRejected);
    }

    let mut keys = Vec::new();
    let mut cursor = stripped.as_str();

    while let Some(start) = cursor.find("<RSAKeyValue>") {
        let after_open = &cursor[start + "<RSAKeyValue>".len()..];
        let Some(end) = after_open.find("</RSAKeyValue>") else {
            return Err(RsaKeyError::MalformedXml(
                "unclosed <RSAKeyValue> element".to_string(),
            ));
        };
        let body = &after_open[..end];
        cursor = &after_open[end + "</RSAKeyValue>".len()..];

        let mod_text = extract_tag_text(body, "Modulus")?;
        let exp_text = extract_tag_text(body, "Exponent")?;

        let modulus = decode_xml_base64(mod_text)?;
        let exponent = decode_xml_base64(exp_text)?;

        validate_public_key(&modulus, &exponent)?;
        keys.push(RsaPublicKey { modulus, exponent });
    }

    if keys.is_empty() {
        return Err(RsaKeyError::NoKeys);
    }
    Ok(keys)
}

/// Loads and validates public keys from an XML file on disk (rejects private keys).
pub fn load_public_keys_file(path: &Path) -> Result<Vec<RsaPublicKey>, RsaKeyError> {
    let meta = std::fs::metadata(path)?;
    if meta.len() > MAX_KEY_FILE_BYTES {
        return Err(RsaKeyError::MalformedXml(
            "public-key file exceeds size limit".to_string(),
        ));
    }
    let xml = std::fs::read_to_string(path)?;
    parse_public_keys_xml(&xml)
}

/// Returns the compiled-in production update-signing public keys (primary + backup).
pub fn embedded_public_keys() -> Vec<RsaPublicKey> {
    parse_public_keys_xml(EMBEDDED_PUBLIC_KEYS_XML)
        .expect("embedded public-keys.xml must always be valid")
}

/// Verifies `data` against any key in `keys`, accepting either a single-line base64 `.sig`
/// or raw signature bytes matching a key's modulus length.
pub fn verify_with_keys(data: &[u8], sig_b64_or_raw: &[u8], keys: &[RsaPublicKey]) -> bool {
    if sig_b64_or_raw.is_empty() || keys.is_empty() {
        return false;
    }

    if let Ok(decoded) = decode_signature_b64(sig_b64_or_raw)
        && keys.iter().any(|k| k.verify_raw(data, &decoded))
    {
        return true;
    }

    keys.iter().any(|k| {
        sig_b64_or_raw.len() == k.modulus.len() && k.verify_raw(data, sig_b64_or_raw)
    })
}

/// Verifies `data` against the compiled-in production public keys (primary or backup).
/// Accepts either single-line base64 `.sig` bytes or raw signature bytes.
pub fn verify_with_embedded_keys(data: &[u8], sig_b64_or_raw: &[u8]) -> bool {
    let keys = embedded_public_keys();
    verify_with_keys(data, sig_b64_or_raw, &keys)
}

fn validate_public_key(modulus: &[u8], exponent: &[u8]) -> Result<(), RsaKeyError> {
    if modulus.len() < MIN_MODULUS_BYTES {
        return Err(RsaKeyError::InvalidKey(format!(
            "modulus too short ({} bytes)",
            modulus.len()
        )));
    }
    if modulus[0] == 0 {
        return Err(RsaKeyError::InvalidKey(
            "modulus has leading zero byte".to_string(),
        ));
    }
    if (modulus[modulus.len() - 1] & 1) == 0 {
        return Err(RsaKeyError::InvalidKey("modulus must be odd".to_string()));
    }
    let exp = trim_leading_zeros(exponent);
    if exp.is_empty() || (exp[exp.len() - 1] & 1) == 0 || (exp.len() == 1 && exp[0] < 3) {
        return Err(RsaKeyError::InvalidKey(
            "exponent must be an odd integer >= 3".to_string(),
        ));
    }
    Ok(())
}

fn contains_private_key_tag(xml: &str) -> bool {
    let lower = xml.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    for tag in ["<d", "<p", "<q", "<dp", "<dq", "<inverseq"] {
        let mut offset = 0;
        while let Some(pos) = lower[offset..].find(tag) {
            let after = offset + pos + tag.len();
            if let Some(&next) = bytes.get(after)
                && matches!(next, b'>' | b'/' | b' ' | b'\t' | b'\r' | b'\n')
            {
                return true;
            }
            offset += pos + 1;
        }
    }
    false
}

fn strip_xml_comments(xml: &str) -> Result<String, RsaKeyError> {
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 4..];
        let Some(end) = after.find("-->") else {
            return Err(RsaKeyError::MalformedXml("unclosed XML comment".to_string()));
        };
        rest = &after[end + 3..];
    }
    out.push_str(rest);
    Ok(out)
}

fn extract_tag_text<'a>(body: &'a str, tag: &str) -> Result<&'a str, RsaKeyError> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let Some(start) = body.find(&open) else {
        return Err(RsaKeyError::MalformedXml(format!("missing <{tag}>")));
    };
    let after = &body[start + open.len()..];
    let Some(end) = after.find(&close) else {
        return Err(RsaKeyError::MalformedXml(format!("missing </{tag}>")));
    };
    if after[end + close.len()..].contains(&open) {
        return Err(RsaKeyError::MalformedXml(format!("duplicate <{tag}>")));
    }
    Ok(&after[..end])
}

fn trim_leading_zeros(bytes: &[u8]) -> &[u8] {
    let first_nz = bytes.iter().position(|&b| b != 0).unwrap_or(bytes.len());
    &bytes[first_nz..]
}

// ============================================================================
// Pure-Rust BigInt Modular Exponentiation (CIOS Montgomery over u64 limbs)
// ============================================================================

/// Computes `base_be ^ exp_be mod mod_be` for an odd modulus `mod_be >= 3` and `base_be < mod_be`.
/// Returns big-endian bytes of exact length `mod_be.len()`.
pub(crate) fn modpow_be(base_be: &[u8], exp_be: &[u8], mod_be: &[u8]) -> Option<Vec<u8>> {
    let n = limbs_from_be(mod_be);
    if n.is_empty() || (n[0] & 1) == 0 || (n.len() == 1 && n[0] < 3) {
        return None;
    }
    let k = n.len();

    let mut base = limbs_from_be(base_be);
    if base.len() > k {
        return None;
    }
    base.resize(k, 0);
    if cmp_limbs(&base, &n) != Ordering::Less {
        return None;
    }

    let n0_inv = mont_n0_inv(n[0]);
    let (r_mod_n, r2_mod_n) = mont_constants(&n);

    let exp = trim_leading_zeros(exp_be);
    if exp.is_empty() {
        // x^0 mod n = 1
        let mut out = vec![0u8; mod_be.len()];
        *out.last_mut()? = 1;
        return Some(out);
    }

    let mut scratch = vec![0u64; k + 2];
    let mut base_m = vec![0u64; k];
    mont_mul_into(&base, &r2_mod_n, &n, n0_inv, &mut base_m, &mut scratch);

    let mut acc = r_mod_n;
    let mut next = vec![0u64; k];
    let mut started = false;

    for &byte in exp {
        for bit in (0..8).rev() {
            let is_one = ((byte >> bit) & 1) != 0;
            if !started {
                if is_one {
                    acc.copy_from_slice(&base_m);
                    started = true;
                }
                continue;
            }
            mont_mul_into(&acc, &acc, &n, n0_inv, &mut next, &mut scratch);
            std::mem::swap(&mut acc, &mut next);
            if is_one {
                mont_mul_into(&acc, &base_m, &n, n0_inv, &mut next, &mut scratch);
                std::mem::swap(&mut acc, &mut next);
            }
        }
    }

    let mut one = vec![0u64; k];
    one[0] = 1;
    let mut result = vec![0u64; k];
    mont_mul_into(&acc, &one, &n, n0_inv, &mut result, &mut scratch);

    Some(limbs_to_be(&result, mod_be.len()))
}

/// Converts big-endian unsigned bytes to little-endian `u64` limbs with no trailing zero limbs.
fn limbs_from_be(bytes: &[u8]) -> Vec<u64> {
    let trimmed = trim_leading_zeros(bytes);
    if trimmed.is_empty() {
        return Vec::new();
    }
    let limb_count = trimmed.len().div_ceil(8);
    let mut limbs = vec![0u64; limb_count];
    for (i, &b) in trimmed.iter().rev().enumerate() {
        limbs[i / 8] |= (b as u64) << ((i % 8) * 8);
    }
    limbs
}

/// Converts little-endian `u64` limbs to big-endian unsigned bytes of exact length `out_len`.
fn limbs_to_be(limbs: &[u64], out_len: usize) -> Vec<u8> {
    let mut out = vec![0u8; out_len];
    for (i, byte) in out.iter_mut().rev().enumerate() {
        let limb_idx = i / 8;
        if limb_idx < limbs.len() {
            *byte = ((limbs[limb_idx] >> ((i % 8) * 8)) & 0xff) as u8;
        }
    }
    out
}

/// Computes `-n0^{-1} mod 2^64` for odd `n0` using Newton-Raphson.
fn mont_n0_inv(n0: u64) -> u64 {
    debug_assert_eq!(n0 & 1, 1);
    let mut inv = 1u64;
    for _ in 0..6 {
        inv = inv.wrapping_mul(2u64.wrapping_sub(n0.wrapping_mul(inv)));
    }
    inv.wrapping_neg()
}

/// Computes `(R mod n, R^2 mod n)` where `R = 2^(64 * n.len())`.
fn mont_constants(n: &[u64]) -> (Vec<u64>, Vec<u64>) {
    let k = n.len();
    let mut x = vec![0u64; k];
    x[0] = 1;
    for _ in 0..(64 * k) {
        double_mod(&mut x, n);
    }
    let r_mod_n = x.clone();
    for _ in 0..(64 * k) {
        double_mod(&mut x, n);
    }
    (r_mod_n, x)
}

#[inline]
fn double_mod(x: &mut [u64], n: &[u64]) {
    let mut carry = 0u64;
    for limb in x.iter_mut() {
        let next_carry = *limb >> 63;
        *limb = (*limb << 1) | carry;
        carry = next_carry;
    }
    if carry != 0 || cmp_limbs(x, n) != Ordering::Less {
        sub_assign_limbs(x, n);
    }
}

#[inline]
fn cmp_limbs(a: &[u64], b: &[u64]) -> Ordering {
    debug_assert_eq!(a.len(), b.len());
    for i in (0..a.len()).rev() {
        match a[i].cmp(&b[i]) {
            Ordering::Equal => continue,
            ord => return ord,
        }
    }
    Ordering::Equal
}

#[inline]
fn sub_assign_limbs(a: &mut [u64], b: &[u64]) {
    debug_assert_eq!(a.len(), b.len());
    let mut borrow = 0u64;
    for i in 0..a.len() {
        let (d1, b1) = a[i].overflowing_sub(b[i]);
        let (d2, b2) = d1.overflowing_sub(borrow);
        a[i] = d2;
        borrow = (b1 as u64) + (b2 as u64);
    }
}

/// CIOS Montgomery multiplication: `out = a * b * R^{-1} mod n`.
/// Requires `a < n`, `b < n`, `a.len() == b.len() == n.len() == out.len() == k`,
/// and `t.len() == k + 2`.
fn mont_mul_into(
    a: &[u64],
    b: &[u64],
    n: &[u64],
    n0_inv: u64,
    out: &mut [u64],
    t: &mut [u64],
) {
    let k = n.len();
    t[..k + 2].fill(0);

    for &ai_u64 in a.iter().take(k) {
        let ai = ai_u64 as u128;
        let mut carry = 0u128;
        for j in 0..k {
            let prod = ai * (b[j] as u128) + (t[j] as u128) + carry;
            t[j] = prod as u64;
            carry = prod >> 64;
        }
        let sum = (t[k] as u128) + carry;
        t[k] = sum as u64;
        t[k + 1] = (sum >> 64) as u64;

        let m = t[0].wrapping_mul(n0_inv) as u128;
        let prod0 = (t[0] as u128) + m * (n[0] as u128);
        debug_assert_eq!(prod0 as u64, 0);
        let mut carry = prod0 >> 64;
        for j in 1..k {
            let prod = (t[j] as u128) + m * (n[j] as u128) + carry;
            t[j - 1] = prod as u64;
            carry = prod >> 64;
        }
        let sum = (t[k] as u128) + carry;
        t[k - 1] = sum as u64;
        t[k] = t[k + 1] + ((sum >> 64) as u64);
        t[k + 1] = 0;
    }

    out[..k].copy_from_slice(&t[..k]);
    if t[k] != 0 || cmp_limbs(out, n) != Ordering::Less {
        sub_assign_limbs(out, n);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Throwaway synthetic RSA-2048 test key (generated exclusively for unit tests; never used in production).
    const TEST_N_HEX: &str = concat!(
        "a6ab8c1e1b3f4bdd36792af6349218a4dc7d4b14b40d8aeea3f0667d9f12fdd1",
        "7d70e4c45b982b6c5bf551dc5d094e2856d9c26db21a71f1e04dce667187e91a",
        "0bbd50a015dd3e3759006b2ef1de5d4b7b920c28d5e48350759a068914b029c9",
        "670674351c70d72ce7f35b1b1991718bac2ab5b4a12907d9c55e2cb4dc108561",
        "7358200cfa49b8af906d852232cd57fee809165681e6bdc1fc310019f112f23d",
        "efa686ea9f985d128cf87c5b4efe3d29532e9715bc076a95b75f6b43c51bdfc5",
        "103e2feb424bf3e09c159712a7a352403360b21b498b6f171e2de1c99ace785c",
        "b3a25073dbd53a942cc4ea34554ec6f8adc64d24b83139c13dc75cc47032637b",
    );
    const TEST_D_HEX: &str = concat!(
        "79afdc408af23ec88722165ce5eb18f51d4a994bc75defe6e668f9db940e00a5",
        "3829f9cce77705953adab4e6e84287fee9d259a34f9b014070dd3dea0bd00840",
        "0cfc2ee682b022e1b4289b190e5ca4cf1cac7816447c6fe789c5682a23a1af10",
        "ae18c73593cb4b3f2d26bf88dcb5152abe0bfcd8a1a5dc6682348cfd8b82c06e",
        "44d3221b1b3919f1774a0461e1ac9cb0a178253ddd6e653790a1750db18295f2",
        "c007d7235908d3eb4cdcb8f34576c6ab5d6c326839ff7217ba346068c20a3b24",
        "ae054cae4eaca69fd18fee299bdbc8a530c98ecdae15f845f24f83fc0e6303a5",
        "9c9582fe09714e2eb78ca625514a8ead6ea57e4023aeb7aeacf577655e007491",
    );
    const OTHER_N_HEX: &str = concat!(
        "d86972e928f41b0e87cde37f6b6c5a613d689363ca2d703a653262da99b92749",
        "4764366cf9bae3e2d3573ba9400ac80550675016ddfa8ffead442352884f8aed",
        "46602206b84bdb8b486898a1af14e111388e4e9af26e02fde96459b26ce959bc",
        "aed62b74a2db075212689363ca19fa2c98b1bf991f28c25e115fb01a21ecfc8b",
    );
    const TEST_E: [u8; 3] = [0x01, 0x00, 0x01]; // 65537

    fn decode_hex(s: &str) -> Vec<u8> {
        assert_eq!(s.len() % 2, 0);
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    fn sign_pkcs1v15_sha256(data: &[u8], n: &[u8], d: &[u8]) -> Vec<u8> {
        let digest = Sha256::digest(data);
        let em = build_pkcs1v15_sha256_em(n.len(), &digest);
        modpow_be(&em, d, n).expect("signing modpow must succeed")
    }

    #[test]
    fn base64_rfc4648_vectors_and_strict_rejections() {
        assert_eq!(decode_base64_strict("").unwrap(), b"");
        assert_eq!(decode_base64_strict("Zg==").unwrap(), b"f");
        assert_eq!(decode_base64_strict("Zm8=").unwrap(), b"fo");
        assert_eq!(decode_base64_strict("Zm9v").unwrap(), b"foo");
        assert_eq!(decode_base64_strict("Zm9vYg==").unwrap(), b"foob");
        assert_eq!(decode_base64_strict("Zm9vYmE=").unwrap(), b"fooba");
        assert_eq!(decode_base64_strict("Zm9vYmFy").unwrap(), b"foobar");
        assert_eq!(decode_base64_strict("AQAB").unwrap(), &[0x01, 0x00, 0x01]);

        for sample in [&b""[..], b"f", b"fo", b"foo", b"foobar", &[0, 1, 254, 255]] {
            let enc = encode_base64(sample);
            assert_eq!(decode_base64_strict(&enc).unwrap(), sample);
        }

        // Reject bad length, whitespace, URL-safe chars, invalid padding, non-zero trailing bits.
        for bad in [
            "Z",
            "Zg",
            "Zg=",
            "Zm9v\n",
            "Zm 9v",
            "====",
            "=AAA",
            "A===",
            "AA=A",
            "Zg==Zg==",
            "Zh==", // 'h' = 33 -> lower 4 bits non-zero
            "Zm9=", // '9' = 61 -> lower 2 bits non-zero
            "Zm-v",
            "Zm_v",
        ] {
            assert!(
                decode_base64_strict(bad).is_err(),
                "expected strict base64 rejection for {bad:?}"
            );
        }
    }

    #[test]
    fn embedded_keys_parse_two_3072_bit_keys() {
        let keys = embedded_public_keys();
        assert_eq!(keys.len(), 2);
        for k in &keys {
            assert_eq!(k.modulus.len(), 384);
            assert_eq!(k.exponent, vec![0x01, 0x00, 0x01]);
        }
        assert_ne!(keys[0].modulus, keys[1].modulus);
    }

    #[test]
    fn xml_parser_rejects_private_key_tags() {
        let n_b64 = encode_base64(&decode_hex(TEST_N_HEX));
        let e_b64 = encode_base64(&TEST_E);
        let d_b64 = encode_base64(&decode_hex(TEST_D_HEX));

        let with_d = format!(
            "<RSAKeyValue><Modulus>{n_b64}</Modulus><Exponent>{e_b64}</Exponent><D>{d_b64}</D></RSAKeyValue>"
        );
        assert!(matches!(
            parse_public_keys_xml(&with_d),
            Err(RsaKeyError::PrivateKeyRejected)
        ));

        let with_p = format!(
            "<RSAKeyValue><Modulus>{n_b64}</Modulus><Exponent>{e_b64}</Exponent><P>AAAA</P></RSAKeyValue>"
        );
        assert!(matches!(
            parse_public_keys_xml(&with_p),
            Err(RsaKeyError::PrivateKeyRejected)
        ));

        let valid = format!(
            "<keys><RSAKeyValue><Modulus>{n_b64}</Modulus><Exponent>{e_b64}</Exponent></RSAKeyValue></keys>"
        );
        let parsed = parse_public_keys_xml(&valid).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].modulus, decode_hex(TEST_N_HEX));
    }

    #[test]
    fn synthetic_rsa_verification_vectors() {
        let n = decode_hex(TEST_N_HEX);
        let d = decode_hex(TEST_D_HEX);
        let other_n = decode_hex(OTHER_N_HEX);
        let data = b"{\"schema\":2,\"product\":\"openallies\"}";

        // 1. Valid signature (raw and base64).
        let sig = sign_pkcs1v15_sha256(data, &n, &d);
        assert_eq!(sig.len(), n.len());
        assert!(verify_pkcs1v15_sha256(data, &sig, &n, &TEST_E));

        let key = RsaPublicKey {
            modulus: n.clone(),
            exponent: TEST_E.to_vec(),
        };
        let sig_b64 = format!("{}\r\n", encode_base64(&sig));
        assert!(verify_with_keys(
            data,
            sig_b64.as_bytes(),
            std::slice::from_ref(&key)
        ));
        assert!(verify_with_keys(data, &sig, &[key]));

        // 2. 1-bit flipped data.
        let mut flipped_data = data.to_vec();
        flipped_data[5] ^= 0x01;
        assert!(!verify_pkcs1v15_sha256(&flipped_data, &sig, &n, &TEST_E));

        // 3. 1-bit flipped signature.
        let mut flipped_sig = sig.clone();
        flipped_sig[10] ^= 0x80;
        assert!(!verify_pkcs1v15_sha256(data, &flipped_sig, &n, &TEST_E));

        // 4. Wrong key.
        assert!(!verify_pkcs1v15_sha256(data, &sig, &other_n, &TEST_E));
        // Wrong key of same length: mutate top byte of n (keep odd) -> invalid signature.
        let mut wrong_same_len = n.clone();
        wrong_same_len[1] ^= 0x01;
        assert!(!verify_pkcs1v15_sha256(data, &sig, &wrong_same_len, &TEST_E));

        // 5. Bad padding: wrong block type (0x02 instead of 0x01).
        let digest = Sha256::digest(data);
        let mut bad_pad_type = build_pkcs1v15_sha256_em(n.len(), &digest);
        bad_pad_type[1] = 0x02;
        let bad_pad_sig = modpow_be(&bad_pad_type, &d, &n).unwrap();
        assert!(!verify_pkcs1v15_sha256(data, &bad_pad_sig, &n, &TEST_E));

        // Bad padding: corrupted 0xFF byte in PS.
        let mut bad_ps = build_pkcs1v15_sha256_em(n.len(), &digest);
        bad_ps[5] = 0xfe;
        let bad_ps_sig = modpow_be(&bad_ps, &d, &n).unwrap();
        assert!(!verify_pkcs1v15_sha256(data, &bad_ps_sig, &n, &TEST_E));

        // 6. Trailing garbage after digest (digest shifted left with extra trailing byte).
        let k = n.len();
        let t_len = DIGEST_INFO_SHA256.len() + digest.len();
        let mut trailing_em = Vec::with_capacity(k);
        trailing_em.push(0x00);
        trailing_em.push(0x01);
        trailing_em.resize(2 + (k - t_len - 4), 0xff);
        trailing_em.push(0x00);
        trailing_em.extend_from_slice(&DIGEST_INFO_SHA256);
        trailing_em.extend_from_slice(&digest);
        trailing_em.push(0x42);
        assert_eq!(trailing_em.len(), k);
        let trailing_sig = modpow_be(&trailing_em, &d, &n).unwrap();
        assert!(!verify_pkcs1v15_sha256(data, &trailing_sig, &n, &TEST_E));

        // 7. sig >= n (sig == n, sig == n + 1, all 0xFF).
        assert!(!verify_pkcs1v15_sha256(data, &n, &n, &TEST_E));
        let mut n_plus_one = n.clone();
        *n_plus_one.last_mut().unwrap() = n_plus_one.last().unwrap().wrapping_add(1);
        assert!(!verify_pkcs1v15_sha256(data, &n_plus_one, &n, &TEST_E));
        let all_ff = vec![0xffu8; n.len()];
        assert!(!verify_pkcs1v15_sha256(data, &all_ff, &n, &TEST_E));

        // 8. Wrong signature length.
        assert!(!verify_pkcs1v15_sha256(data, &sig[..sig.len() - 1], &n, &TEST_E));
        let mut too_long = sig.clone();
        too_long.push(0x00);
        assert!(!verify_pkcs1v15_sha256(data, &too_long, &n, &TEST_E));
        assert!(!verify_pkcs1v15_sha256(data, &[], &n, &TEST_E));
    }

    #[test]
    fn real_expanded_feed_verifies_with_embedded_keys_when_present() {
        let updates_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("..")
            .join("playopenallies-site")
            .join("site")
            .join("updates");
        let feed_path = updates_dir.join("expanded.json");
        let sig_path = updates_dir.join("expanded.json.sig");

        if !feed_path.is_file() || !sig_path.is_file() {
            // Gracefully skip when sibling website repo is absent.
            return;
        }

        let feed_bytes = std::fs::read(&feed_path).expect("read expanded.json");
        let sig_bytes = std::fs::read(&sig_path).expect("read expanded.json.sig");

        assert!(
            verify_with_embedded_keys(&feed_bytes, &sig_bytes),
            "real expanded.json must verify with embedded public keys"
        );

        let raw_sig = decode_signature_b64(&sig_bytes).expect("decode real .sig");
        assert!(verify_with_embedded_keys(&feed_bytes, &raw_sig));

        let mut tampered = feed_bytes.clone();
        tampered[0] ^= 0x01;
        assert!(!verify_with_embedded_keys(&tampered, &sig_bytes));
    }
}
