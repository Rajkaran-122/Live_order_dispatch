#[test]
fn redis_connection_urls_support_plain_and_tls_connections() {
    assert!(redis::Client::open("redis://localhost:6379").is_ok());
    assert!(redis::Client::open("rediss://default:example@redis.example.com:6379").is_ok());
    assert!(redis::Client::open("https://redis.example.com").is_err());
}
