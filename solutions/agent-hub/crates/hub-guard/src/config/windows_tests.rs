use super::*;

const VALID: &str = "
node_name: lab
relay_address: 192.0.2.10:7443
relay_key: abababababababababababababababababababababababababababababababab
client_relay_address: relay.example.com:7444
apps:
  code:
    connect: tcp:127.0.0.1:8080
    adapter: {modes: [signals]}
    max_duration_s: {owner: 28800}
";

#[test]
fn an_adapter_is_the_owner_and_names_no_account() {
    let config = NodeConfig::parse(VALID.as_bytes()).expect("valid");
    assert!(config.apps.values().all(|app| app.adapter.is_some()));
    let named = VALID.replace("{modes", "{uid: 991, gid: 981, modes");
    assert!(NodeConfig::parse(named.as_bytes()).is_err());
}
