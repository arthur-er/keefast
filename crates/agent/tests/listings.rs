//! No listing ever shows any part of a password (ADR 0016): an Agent's `list_secrets`, through
//! `AgentSession`, and a Gateway's item list, through `GatewaySession`, name the Entries a
//! pairing reaches without a single piece of a password or a protected field's value, however
//! long it is. Each reply is checked whole, as it is serialized, so a hint that came back under
//! another name would still be caught.

mod support;

use std::sync::Arc;

use keefast_agent::gateway::GatewaySession;
use keefast_agent::{AgentRequest, AgentSession, AgentSettingsExt};
use keefast_core::{CustomField, EntryFields};
use secrecy::SecretString;
use support::{FakeApprover, FakeClock, KEEPASSXC_KDBX4, MemoryAudit, SharedVault, VaultFile};

/// Long values, each character of them followed by a symbol that nothing else in a listing
/// holds, so any two characters in a row of a value are found only if part of it leaked.
const PASSWORD: &str = "q!W%e^R~t*Y?u!I%o^P~a*S?d!F%";
const API_KEY: &str = "z*X?c!V%b^N~m*Q?w!E%r^T~y*U?";
const KEY_PASSWORD: &str = "g^H~j*K?l!Z%x^C~v*B?n!M%q^W~";
const RECOVERY_CODE: &str = "s?D!f%G^h~J*k?L!p%O^i~U*y?T!";

/// A Vault with an Agent group, `Agents`, and a subgroup, `shared`, that an Agent pairing,
/// `claude`, and a Gateway pairing, `agentes`, both read. `shared` holds a login and a key, each
/// with a long password and a protected custom field.
struct Fixture {
    shared: Arc<SharedVault>,
    agent: AgentSession,
    gateway: GatewaySession,
    _file: VaultFile,
}

impl Fixture {
    fn new() -> Self {
        let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
        let (mut workspace, vault) = file.open(&FakeClock::at_unix_seconds(1_900_000_000));
        let root = workspace.readable_vault(vault).unwrap().vault().root().id();
        let agents = workspace.create_group(vault, root, "Agents").unwrap();
        let shared = workspace.create_group(vault, agents, "shared").unwrap();
        workspace.set_agent_group(vault, agents).unwrap();
        let agent = workspace
            .create_agent_pairing(vault, "claude", vec![shared], false)
            .unwrap();
        let gateway = workspace
            .create_gateway_pairing(vault, "agentes", vec![shared], false)
            .unwrap();
        for fields in [
            EntryFields {
                title: "GitHub".to_owned(),
                username: "octocat".to_owned(),
                password: SecretString::from(PASSWORD),
                url: "https://github.com".to_owned(),
                tags: vec!["work".to_owned()],
                custom_fields: vec![protected("API key", API_KEY)],
                ..EntryFields::default()
            },
            EntryFields {
                title: "OPENAI_API_KEY".to_owned(),
                password: SecretString::from(KEY_PASSWORD),
                tags: vec!["key".to_owned()],
                custom_fields: vec![protected("Recovery code", RECOVERY_CODE)],
                ..EntryFields::default()
            },
        ] {
            workspace.create_entry(vault, shared, &fields).unwrap();
        }
        let audit = Arc::new(MemoryAudit::default());
        Self {
            agent: AgentSession::new(agent.pairing.id().clone(), audit.clone())
                .with_approver(FakeApprover::answering([])),
            gateway: GatewaySession::new(gateway.pairing.id().clone(), audit),
            shared: SharedVault::new(workspace, vault),
            _file: file,
        }
    }
}

fn protected(name: &str, value: &str) -> CustomField {
    CustomField {
        name: name.to_owned(),
        value: SecretString::from(value),
        protected: true,
    }
}

/// Fails if `reply` holds any two characters in a row of a password or a protected value.
fn assert_holds_no_part_of_a_value(reply: &str) {
    for value in [PASSWORD, API_KEY, KEY_PASSWORD, RECOVERY_CODE] {
        let chars: Vec<char> = value.chars().collect();
        for part in chars.windows(2) {
            let part: String = part.iter().collect();
            assert!(
                !reply.contains(&part),
                "{part:?} of {value:?} is in {reply}"
            );
        }
    }
}

#[test]
fn an_agents_list_of_secrets_holds_no_part_of_a_long_password_or_protected_field() {
    let fixture = Fixture::new();

    let reply = fixture
        .agent
        .handle(&*fixture.shared, AgentRequest::ListSecrets)
        .unwrap();

    let json = serde_json::to_string(&reply).unwrap();
    assert!(
        json.contains("GitHub") && json.contains("OPENAI_API_KEY"),
        "{json}"
    );
    assert!(
        json.contains("API key") && json.contains("Recovery code"),
        "{json}"
    );
    assert_holds_no_part_of_a_value(&json);
}

#[test]
fn a_gateways_item_list_holds_no_part_of_a_long_password_or_protected_field() {
    let fixture = Fixture::new();

    let listing = fixture.gateway.list(&*fixture.shared).unwrap();

    let json = serde_json::to_string(&listing).unwrap();
    assert!(
        json.contains("GitHub") && json.contains("OPENAI_API_KEY"),
        "{json}"
    );
    assert_holds_no_part_of_a_value(&format!("{json}\n{}", listing.etag));
}
