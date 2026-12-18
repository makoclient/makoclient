use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use mako_protocol::v774::ChatKeys;
use serde::Deserialize;

use crate::{Auth, AuthError, Secret, SecretBytes};

const MINECRAFT: &str = "Minecraft services";
const MAX_PRIVATE_KEY_DER: usize = 8192;
const MAX_PUBLIC_KEY_DER: usize = 4096;
const MAX_SIGNATURE_BYTES: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerCertificates {
    pub private_key_der: SecretBytes,
    pub public_key_der: Vec<u8>,
    pub signature_v1: Vec<u8>,
    pub signature_v2: Vec<u8>,
    pub expires_at_ms: i64,
    pub refresh_after_ms: i64,
}

impl PlayerCertificates {
    pub fn is_expired_at(&self, now_ms: i64) -> bool {
        now_ms >= self.expires_at_ms
    }

    pub fn needs_refresh_at(&self, now_ms: i64) -> bool {
        now_ms >= self.refresh_after_ms
    }

    // Chat Session Update carries the v2 signature; signature_v1 has no
    // counterpart on the wire and refresh_after_ms stays here so the owner
    // of this bundle can call Auth::fetch_certificates again in time.
    pub fn to_chat_keys(&self) -> ChatKeys {
        ChatKeys {
            private_key_der: self.private_key_der.expose().to_vec(),
            public_key_der: self.public_key_der.clone(),
            key_signature: self.signature_v2.clone(),
            expires_at_ms: self.expires_at_ms,
        }
    }
}

#[derive(Deserialize)]
struct CertificatesReply {
    #[serde(rename = "keyPair")]
    key_pair: KeyPairReply,
    #[serde(rename = "publicKeySignature")]
    public_key_signature: String,
    #[serde(rename = "publicKeySignatureV2")]
    public_key_signature_v2: String,
    #[serde(rename = "expiresAt")]
    expires_at: String,
    #[serde(rename = "refreshedAfter")]
    refreshed_after: String,
}

#[derive(Deserialize)]
struct KeyPairReply {
    #[serde(rename = "privateKey")]
    private_key: Secret,
    #[serde(rename = "publicKey")]
    public_key: String,
}

fn status_error(status: u16) -> AuthError {
    match status {
        401 => AuthError::SignInExpired,
        429 => AuthError::RateLimited,
        _ => AuthError::Status {
            service: MINECRAFT,
            status,
        },
    }
}

// Mojang wraps PKCS#8 and SPKI DER payloads inside "-----BEGIN RSA ...-----" headers,
// so stripping the envelope directly avoids strict PEM-label rejections.
fn decode_pem_der(pem: &str, max_bytes: usize) -> Option<Vec<u8>> {
    let max_encoded = max_bytes.div_ceil(3).saturating_mul(4);
    let mut lines = pem.lines().map(str::trim);
    lines.find(|line| line.starts_with("-----BEGIN ") && line.ends_with("-----"))?;
    let mut body = String::new();
    let mut saw_end = false;
    for line in lines {
        if line.starts_with("-----END ") && line.ends_with("-----") {
            saw_end = true;
            break;
        }
        for ch in line.chars() {
            if !ch.is_ascii_whitespace() {
                if body.len() >= max_encoded {
                    return None;
                }
                body.push(ch);
            }
        }
    }
    if !saw_end || body.is_empty() {
        return None;
    }
    let decoded = STANDARD.decode(body).ok()?;
    (1..=max_bytes).contains(&decoded.len()).then_some(decoded)
}

fn decode_base64_bounded(value: &str, max_bytes: usize) -> Option<Vec<u8>> {
    let max_encoded = max_bytes.div_ceil(3).saturating_mul(4);
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.len() > max_encoded {
        return None;
    }
    let decoded = STANDARD.decode(trimmed).ok()?;
    (1..=max_bytes).contains(&decoded.len()).then_some(decoded)
}

fn parse_two_digits(bytes: &[u8]) -> Option<u32> {
    if bytes.len() != 2 || !bytes[0].is_ascii_digit() || !bytes[1].is_ascii_digit() {
        return None;
    }
    Some(u32::from(bytes[0] - b'0') * 10 + u32::from(bytes[1] - b'0'))
}

fn parse_four_digits(bytes: &[u8]) -> Option<i64> {
    if bytes.len() != 4 || !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let mut value = 0i64;
    for &b in bytes {
        value = value * 10 + i64::from(b - b'0');
    }
    Some(value)
}

fn is_leap_year(year: i64) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

fn days_in_month(year: i64, month: u32) -> Option<u32> {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => Some(31),
        4 | 6 | 9 | 11 => Some(30),
        2 => Some(if is_leap_year(year) { 29 } else { 28 }),
        _ => None,
    }
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = year - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn parse_rfc3339_millis(input: &str) -> Option<i64> {
    let bytes = input.as_bytes();
    if bytes.len() < 20 {
        return None;
    }
    if bytes[4] != b'-'
        || bytes[7] != b'-'
        || !matches!(bytes[10], b'T' | b't')
        || bytes[13] != b':'
        || bytes[16] != b':'
    {
        return None;
    }
    let year = parse_four_digits(&bytes[0..4])?;
    let month = parse_two_digits(&bytes[5..7])?;
    let day = parse_two_digits(&bytes[8..10])?;
    let max_day = days_in_month(year, month)?;
    if !(1..=max_day).contains(&day) {
        return None;
    }
    let hour = i64::from(parse_two_digits(&bytes[11..13])?);
    let minute = i64::from(parse_two_digits(&bytes[14..16])?);
    let second = i64::from(parse_two_digits(&bytes[17..19])?);
    if hour > 23 || minute > 59 || second > 59 {
        return None;
    }

    let mut idx = 19;
    let mut millis = 0i64;
    if bytes.get(idx) == Some(&b'.') {
        idx += 1;
        let frac_start = idx;
        while idx < bytes.len() && bytes[idx].is_ascii_digit() {
            let pos = idx - frac_start;
            if pos >= 9 {
                return None;
            }
            let digit = i64::from(bytes[idx] - b'0');
            millis += match pos {
                0 => digit * 100,
                1 => digit * 10,
                2 => digit,
                _ => 0,
            };
            idx += 1;
        }
        if idx == frac_start {
            return None;
        }
    }

    let offset_secs = match &bytes[idx..] {
        [b'Z' | b'z'] => 0i64,
        [sign @ (b'+' | b'-'), h1, h2, b':', m1, m2] => {
            let off_h = i64::from(parse_two_digits(&[*h1, *h2])?);
            let off_m = i64::from(parse_two_digits(&[*m1, *m2])?);
            if off_h > 23 || off_m > 59 {
                return None;
            }
            let abs = off_h * 3600 + off_m * 60;
            if *sign == b'-' { -abs } else { abs }
        }
        _ => return None,
    };

    let days = days_from_civil(year, i64::from(month), i64::from(day));
    let secs = days
        .checked_mul(86_400)?
        .checked_add(hour * 3600 + minute * 60 + second)?
        .checked_sub(offset_secs)?;
    secs.checked_mul(1000)?.checked_add(millis)
}

impl Auth {
    pub fn fetch_certificates(
        &self,
        minecraft_token: &Secret,
    ) -> Result<PlayerCertificates, AuthError> {
        let base = &self.endpoints().minecraft;
        let bearer = format!("Bearer {}", minecraft_token.expose());
        let reply = self.send(
            self.http()
                .post(format!("{base}/player/certificates"))
                .header(mako_http::header::AUTHORIZATION, &bearer),
        )?;
        match reply.status.as_u16() {
            200 => {}
            status => return Err(status_error(status)),
        }
        let body: CertificatesReply = reply.json(MINECRAFT)?;
        let private_key_der =
            decode_pem_der(body.key_pair.private_key.expose(), MAX_PRIVATE_KEY_DER)
                .map(SecretBytes::new)
                .ok_or(AuthError::Unexpected(MINECRAFT))?;
        let public_key_der = decode_pem_der(&body.key_pair.public_key, MAX_PUBLIC_KEY_DER)
            .ok_or(AuthError::Unexpected(MINECRAFT))?;
        let signature_v1 = decode_base64_bounded(&body.public_key_signature, MAX_SIGNATURE_BYTES)
            .ok_or(AuthError::Unexpected(MINECRAFT))?;
        let signature_v2 =
            decode_base64_bounded(&body.public_key_signature_v2, MAX_SIGNATURE_BYTES)
                .ok_or(AuthError::Unexpected(MINECRAFT))?;
        let expires_at_ms =
            parse_rfc3339_millis(&body.expires_at).ok_or(AuthError::Unexpected(MINECRAFT))?;
        let refresh_after_ms =
            parse_rfc3339_millis(&body.refreshed_after).ok_or(AuthError::Unexpected(MINECRAFT))?;
        Ok(PlayerCertificates {
            private_key_der,
            public_key_der,
            signature_v1,
            signature_v2,
            expires_at_ms,
            refresh_after_ms,
        })
    }
}

#[cfg(test)]
mod tests {
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use serde_json::json;

    use super::*;
    use crate::microsoft::tests::auth;
    use crate::mock::{MockServer, Request, json};

    fn sample_pem(label: &str, bytes: &[u8]) -> String {
        let encoded = STANDARD.encode(bytes);
        format!("-----BEGIN {label}-----\n{encoded}\n-----END {label}-----\n")
    }

    #[test]
    fn to_chat_keys_maps_the_v774_key_fields() {
        let certs = PlayerCertificates {
            private_key_der: SecretBytes::new(vec![0x30, 0x82, 0x01, 0x02, 0x03]),
            public_key_der: vec![0x30, 0x59, 0x30, 0x13, 0x06],
            signature_v1: vec![0xaa; 16],
            signature_v2: vec![0xbb; 17],
            expires_at_ms: 1_700_000_000_000,
            refresh_after_ms: 1_699_999_000_000,
        };
        let keys = certs.to_chat_keys();
        assert_eq!(keys.private_key_der, certs.private_key_der.expose());
        assert_eq!(keys.public_key_der, certs.public_key_der);
        assert_eq!(keys.key_signature, certs.signature_v2);
        assert_eq!(keys.expires_at_ms, certs.expires_at_ms);
        assert!(!keys.is_expired_at(1_699_999_999_999));
        assert!(keys.is_expired_at(1_700_000_000_000));
        let debug = format!("{keys:?} {keys:#?}");
        assert!(debug.contains("private_key_len"), "{debug}");
        assert!(
            !debug.contains("0x82") && !debug.contains("48, 130"),
            "{debug}"
        );
    }

    #[test]
    fn fetch_certificates_decodes_keys_signatures_and_timestamps() {
        let priv_bytes = vec![0x30, 0x82, 0x01, 0x02, 0x03, 0x04];
        let pub_bytes = vec![0x30, 0x59, 0x30, 0x13, 0x06, 0x07];
        let sig_v1 = vec![0xaa, 0xbb, 0xcc, 0xdd];
        let sig_v2 = vec![0x11, 0x22, 0x33, 0x44, 0x55];

        let priv_pem = sample_pem("RSA PRIVATE KEY", &priv_bytes);
        let pub_pem = sample_pem("RSA PUBLIC KEY", &pub_bytes);
        let sig_v1_b64 = STANDARD.encode(&sig_v1);
        let sig_v2_b64 = STANDARD.encode(&sig_v2);

        let server = MockServer::start(move |request: &Request| {
            assert_eq!(request.method, "POST");
            assert_eq!(request.path, "/player/certificates");
            assert_eq!(request.header("authorization"), Some("Bearer MC-TOKEN"));
            json(
                200,
                json!({
                    "keyPair": {
                        "privateKey": priv_pem,
                        "publicKey": pub_pem,
                    },
                    "publicKeySignature": sig_v1_b64,
                    "publicKeySignatureV2": sig_v2_b64,
                    "expiresAt": "2022-04-30T00:11:32.174783069Z",
                    "refreshedAfter": "2022-04-29T16:11:32.174783069Z"
                }),
            )
        });

        let certs = auth(&server)
            .fetch_certificates(&Secret::new("MC-TOKEN".into()))
            .unwrap();
        assert_eq!(certs.private_key_der.expose(), priv_bytes.as_slice());
        assert_eq!(certs.public_key_der, pub_bytes);
        assert_eq!(certs.signature_v1, sig_v1);
        assert_eq!(certs.signature_v2, sig_v2);
        assert_eq!(certs.expires_at_ms, 1_651_277_492_174);
        assert_eq!(certs.refresh_after_ms, 1_651_248_692_174);
        assert!(!certs.is_expired_at(certs.expires_at_ms - 1));
        assert!(certs.is_expired_at(certs.expires_at_ms));
        assert!(!certs.needs_refresh_at(certs.refresh_after_ms - 1));
        assert!(certs.needs_refresh_at(certs.refresh_after_ms));

        let debug = format!("{certs:?} {certs:#?}");
        assert!(debug.contains("SecretBytes(<redacted>)"), "{debug}");
        assert!(!debug.contains("130") && !debug.contains("0x82"));
    }

    #[test]
    fn fetch_certificates_maps_http_status_errors() {
        for (status, expected) in [
            (401, AuthError::SignInExpired),
            (429, AuthError::RateLimited),
            (
                500,
                AuthError::Status {
                    service: MINECRAFT,
                    status: 500,
                },
            ),
        ] {
            let server = MockServer::start(move |_| json(status, json!({"error": "fail"})));
            let err = auth(&server)
                .fetch_certificates(&Secret::new("MC".into()))
                .unwrap_err();
            assert_eq!(err, expected);
        }
    }

    #[test]
    fn fetch_certificates_rejects_malformed_payloads() {
        let valid_pub = sample_pem("RSA PUBLIC KEY", &[1, 2, 3, 4]);
        let valid_priv = sample_pem("RSA PRIVATE KEY", &[5, 6, 7, 8]);
        let valid_sig = STANDARD.encode([9, 10, 11]);
        let oversized = sample_pem("RSA PRIVATE KEY", &vec![0u8; MAX_PRIVATE_KEY_DER + 1]);

        let cases = [
            json!({
                "keyPair": { "privateKey": "-----BEGIN RSA PRIVATE KEY-----\nAAAA", "publicKey": valid_pub },
                "publicKeySignature": valid_sig,
                "publicKeySignatureV2": valid_sig,
                "expiresAt": "2022-04-30T00:11:32Z",
                "refreshedAfter": "2022-04-29T16:11:32Z"
            }),
            json!({
                "keyPair": { "privateKey": oversized, "publicKey": valid_pub },
                "publicKeySignature": valid_sig,
                "publicKeySignatureV2": valid_sig,
                "expiresAt": "2022-04-30T00:11:32Z",
                "refreshedAfter": "2022-04-29T16:11:32Z"
            }),
            json!({
                "keyPair": { "privateKey": valid_priv, "publicKey": valid_pub },
                "publicKeySignature": "not!base64!",
                "publicKeySignatureV2": valid_sig,
                "expiresAt": "2022-04-30T00:11:32Z",
                "refreshedAfter": "2022-04-29T16:11:32Z"
            }),
            json!({
                "keyPair": { "privateKey": valid_priv, "publicKey": valid_pub },
                "publicKeySignature": valid_sig,
                "publicKeySignatureV2": valid_sig,
                "expiresAt": "2023-02-29T00:00:00Z",
                "refreshedAfter": "2022-04-29T16:11:32Z"
            }),
        ];

        for payload in cases {
            let server = MockServer::start(move |_| json(200, payload.clone()));
            assert_eq!(
                auth(&server).fetch_certificates(&Secret::new("MC".into())),
                Err(AuthError::Unexpected(MINECRAFT))
            );
        }
    }

    #[test]
    fn rfc3339_parser_handles_leap_years_fractions_and_offsets() {
        assert_eq!(parse_rfc3339_millis("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_rfc3339_millis("1970-01-01T00:00:00.5Z"), Some(500));
        assert_eq!(parse_rfc3339_millis("1970-01-01T00:00:00.05Z"), Some(50));
        assert_eq!(parse_rfc3339_millis("1970-01-01T00:00:00.005Z"), Some(5));
        assert_eq!(
            parse_rfc3339_millis("2022-04-30T00:11:32.174783069Z"),
            Some(1_651_277_492_174)
        );
        assert_eq!(parse_rfc3339_millis("1970-01-01T02:00:00+02:00"), Some(0));
        assert_eq!(
            parse_rfc3339_millis("1970-01-01T00:00:00-05:30"),
            Some(19_800_000)
        );
        assert_eq!(
            parse_rfc3339_millis("2024-02-29T12:00:00Z"),
            Some(1_709_208_000_000)
        );

        assert_eq!(parse_rfc3339_millis("2023-02-29T00:00:00Z"), None);
        assert_eq!(parse_rfc3339_millis("2024-02-29T24:00:00Z"), None);
        assert_eq!(parse_rfc3339_millis("2024-02-29T00:00:00."), None);
        assert_eq!(
            parse_rfc3339_millis("2024-02-29T00:00:00.1234567890Z"),
            None
        );
        assert_eq!(parse_rfc3339_millis("2024-02-29T00:00:00+24:00"), None);
    }
}
