use defiboard_passkey_gateway::{Session, SessionStore};
use defiboard_passkey_gateway::provider::ProviderId;
use serde_json::json;

fn main() {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let s = Session {
        provider: ProviderId::Turnkey,
        label: "e2e".to_string(),
        solana_pubkey: "8uAPC2UxiBjKmUksVVwUA6q4RctiXkgSAsovBR39cd1i".to_string(),
        creds: json!({
            "api_public_key": "03aabb",
            "api_private_key": "deadbeefdeadbeef",
            "organization_id": "fake-sub-org",
            "private_key_id": "fake-pk-id",
            "public_key": "8uAPC2UxiBjKmUksVVwUA6q4RctiXkgSAsovBR39cd1i",
        }),
        expires_at: now + 600,
        issued_at: now,
    };
    SessionStore::save(&s).expect("save session");
    println!("planted: turnkey:e2e expires_at={}", s.expires_at);
}
