use dispatchflow::auth::{create_token, decode_token, hash_password, verify_password};
use dispatchflow::types::Role;
use uuid::Uuid;

#[test]
fn jwt_roundtrip_and_password_hashing() {
    let hash = hash_password("super-secret-123").expect("hash");
    assert!(verify_password("super-secret-123", &hash).expect("verify"));
    assert!(!verify_password("wrong-password", &hash).expect("verify"));

    let uid = Uuid::new_v4();
    let token = create_token(
        uid,
        Role::Rider,
        "r@test.local",
        "secret-key-32-chars-minimum-1234",
        3600,
    )
    .expect("token");
    let claims = decode_token(&token, "secret-key-32-chars-minimum-1234").expect("decode");
    assert_eq!(claims.sub, uid);
    assert_eq!(claims.role, Role::Rider);
}
