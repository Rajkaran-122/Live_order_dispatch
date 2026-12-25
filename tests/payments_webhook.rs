use hmac::{Hmac, Mac};
use sha2::Sha256;

#[test]
fn hmac_t_dot_raw_body_signature_format() {
    let secret = b"whsec_aiopen_r2_test";
    let ts = 1700000000i64;
    let raw_body = br#"{"id":"evt_1","type":"payment.succeeded","data":{"order_id":"00000000-0000-0000-0000-000000000001","amount":25000}}"#;

    let mut mac = Hmac::<Sha256>::new_from_slice(secret).unwrap();
    mac.update(format!("{ts}.").as_bytes());
    mac.update(raw_body);
    let sig = hex::encode(mac.finalize().into_bytes());
    assert_eq!(sig.len(), 64);
}
