use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use getrandom::getrandom;
use sha2::{Digest, Sha256};

pub const INVITE_CODE_LEN: usize = 6;
pub const INVITE_ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

pub fn normalize_invite_code(input: &str) -> Option<String> {
    let normalized: String = input
        .trim()
        .chars()
        .map(|character| match character.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            other => other,
        })
        .collect();
    let bytes = normalized.as_bytes();
    if bytes.len() != INVITE_CODE_LEN {
        return None;
    }
    if bytes.iter().all(|byte| INVITE_ALPHABET.contains(byte)) {
        Some(normalized)
    } else {
        None
    }
}

pub fn generate_invite_code() -> Result<String, getrandom::Error> {
    let mut random = [0_u8; INVITE_CODE_LEN];
    getrandom(&mut random)?;
    Ok(random
        .iter()
        .map(|byte| INVITE_ALPHABET[(byte % 32) as usize] as char)
        .collect())
}

pub fn generate_host_token() -> Result<String, getrandom::Error> {
    let mut random = [0_u8; 32];
    getrandom(&mut random)?;
    Ok(URL_SAFE_NO_PAD.encode(random))
}

pub fn generate_room_id() -> Result<String, getrandom::Error> {
    Ok(format!("r_{}", random_id()?))
}

pub fn generate_entry_id() -> Result<String, getrandom::Error> {
    Ok(format!("e_{}", random_id()?))
}

pub fn generate_upload_id() -> Result<String, getrandom::Error> {
    Ok(format!("u_{}", random_id()?))
}

fn random_id() -> Result<String, getrandom::Error> {
    let mut random = [0_u8; 16];
    getrandom(&mut random)?;
    Ok(URL_SAFE_NO_PAD.encode(random))
}

pub fn digest(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

pub fn invite_digest(normalized_code: &str) -> [u8; 32] {
    digest(normalized_code.as_bytes())
}

pub fn host_digest(raw_token: &str) -> [u8; 32] {
    digest(raw_token.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_codes_are_normalized() {
        for _ in 0..1_000 {
            let code = generate_invite_code().expect("random");
            assert_eq!(code.len(), INVITE_CODE_LEN);
            assert_eq!(normalize_invite_code(&code).as_deref(), Some(code.as_str()));
        }
    }

    #[test]
    fn normalization_is_case_insensitive_and_unambiguous() {
        assert_eq!(
            normalize_invite_code("  k7q2m9 ").as_deref(),
            Some("K7Q2M9")
        );
        assert_eq!(normalize_invite_code("o1l2i3").as_deref(), Some("011213"));
        assert_eq!(
            normalize_invite_code("u7q2m9"),
            None,
            "U is not in Crockford Base32"
        );
        assert_eq!(normalize_invite_code("K7Q2M"), None);
        assert_eq!(normalize_invite_code("K7Q2M9X"), None);
    }

    #[test]
    fn host_tokens_are_256_bit_base64url() {
        let token = generate_host_token().expect("random");
        assert_eq!(token.len(), 43);
        let decoded = URL_SAFE_NO_PAD.decode(token).expect("base64url");
        assert_eq!(decoded.len(), 32);
    }

    #[test]
    fn ids_have_prefixes() {
        assert!(generate_room_id().expect("random").starts_with("r_"));
        assert!(generate_entry_id().expect("random").starts_with("e_"));
        assert!(generate_upload_id().expect("random").starts_with("u_"));
    }
}
