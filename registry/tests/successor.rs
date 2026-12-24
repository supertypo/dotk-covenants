//! The true answer of a successor registry proves, and every tampered or wrong answer fails.

use std::collections::HashSet;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::Command;
use std::sync::LazyLock;

use dotk_registry::api::{Deed, KIND_ACTIVE, KIND_OWNER_UNKNOWN, KIND_PENDING, Snapshot, SuccessorGap, SuccessorSnapshot};
use dotk_registry::successor::{self, GapState, Manifest, SUCCESSORS, Served, Templates, Unpinned};
use dotk_registry::verify::{self, MAINNET, Network, Refuted, TESTNET_10};
use dotk_registry::{hex, state};
use kaspa_addresses::{Address, Prefix};
use kaspa_rpc_core::RpcHash;

type Tamper<T> = (&'static str, fn(&mut T));

const FIXTURE: &str = include_str!("fixtures/successor.json");
const ROOT: [u8; 32] = [0x77; 32];
const LEAVES: u64 = 2;

/// The test registry that the fixture's successor replaces.
const NETWORK: Network = Network {
    name: "testnet-10",
    prefix: Prefix::Testnet,
    registry_covenant_id: "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
};

fn json() -> serde_json::Value {
    serde_json::from_str(FIXTURE).unwrap()
}

fn manifest() -> Manifest {
    serde_json::from_str(FIXTURE).unwrap()
}

static PINNED: LazyLock<String> = LazyLock::new(|| manifest().registry_covenant_id);
static TEMPLATES: LazyLock<Templates> = LazyLock::new(|| successor::compile(&manifest().params).unwrap());

fn id() -> RpcHash {
    RpcHash::from_bytes(hex::decode32(&PINNED).unwrap())
}

fn active(name: &str, owner: u8) -> Deed {
    Deed {
        key: hex::encode(&state::key_of(name)),
        kind: KIND_ACTIVE,
        name: Some(name.to_string()),
        owner_type: Some(0),
        owner: Some(hex::encode(&[owner; 32])),
        claim: None,
    }
}

fn gap(lo: &[u8; 32], hi: &[u8; 32]) -> SuccessorGap {
    SuccessorGap { lo: hex::encode(lo), hi: hex::encode(hi), root: hex::encode(&ROOT), count: LEAVES, next: LEAVES }
}

/// The gaps between the keys of `deeds`, in key order.
fn gaps(deeds: &[Deed]) -> Vec<SuccessorGap> {
    let mut keys: Vec<[u8; 32]> = deeds.iter().map(|d| hex::decode32(&d.key).unwrap()).collect();
    keys.extend([state::KEY_MIN, state::KEY_MAX]);
    keys.sort_unstable();
    keys.windows(2).map(|w| gap(&w[0], &w[1])).collect()
}

fn snapshot() -> Snapshot {
    let deeds = vec![active("alice", 1), active("bob", 2), active("eve", 3)];
    Snapshot {
        registry_covenant_id: NETWORK.registry_covenant_id.to_string(),
        deeds: vec![active("alice", 7)],
        successor: Some(SuccessorSnapshot { registry_covenant_id: PINNED.clone(), gaps: gaps(&deeds), deeds }),
    }
}

/// What the node holds for the true registry: every gap and every deed.
fn chain() -> HashSet<Address> {
    let p = successor::probe(&snapshot(), &TEMPLATES, id(), NETWORK.prefix).unwrap();
    p.gaps.into_iter().chain(p.deeds.into_iter().map(|(_, a)| a)).collect()
}

/// Steps 1 and 2.
fn proves_deployment(m: &Manifest, network: &Network, pinned: Option<&str>) -> bool {
    successor::check_compile(m, network).and_then(|(t, _)| successor::check_genesis(m, &t, network, pinned)).is_ok()
}

/// Steps 3 and 4.
fn proves_registry(s: &Snapshot, node: &HashSet<Address>) -> bool {
    let Ok(p) = successor::probe(s, &TEMPLATES, id(), NETWORK.prefix) else { return false };
    p.check_gaps(node).is_ok() && p.check_deeds(node).is_ok()
}

#[test]
fn the_true_answer_proves() {
    assert!(proves_deployment(&manifest(), &NETWORK, Some(&PINNED)));
    assert!(proves_registry(&snapshot(), &chain()));
}

#[test]
fn a_tampered_manifest_fails() {
    let tampers: [Tamper<Manifest>; 27] = [
        ("devfund", |m| m.params.devfund_spk = format!("20{}ac", "33".repeat(32))),
        ("migration authority", |m| m.params.migration_authority_spk = format!("20{}ac", "33".repeat(32))),
        ("predecessor", |m| m.params.predecessor = "dd".repeat(32)),
        ("fee_1ch", |m| m.params.fee_1ch -= 1),
        ("fee_2ch", |m| m.params.fee_2ch -= 1),
        ("fee_3ch", |m| m.params.fee_3ch -= 1),
        ("fee_4ch", |m| m.params.fee_4ch -= 1),
        ("fee_5plus", |m| m.params.fee_5plus -= 1),
        ("bond", |m| m.params.bond += 1),
        ("gap value", |m| m.params.gap_value += 1),
        ("commit stake", |m| m.params.commit_stake += 1),
        ("refund fee", |m| m.params.refund_fee += 1),
        ("commit delay", |m| m.params.t_commit += 1),
        ("cutoff", |m| m.params.cutoff_daa += 1),
        ("review", |m| m.params.review_daa += 1),
        ("opening", |m| m.params.open_daa += 1),
        ("gap bytecode", |m| m.gap_abi.contracts.values_mut().next().unwrap().compiled.bytecode[200] ^= 1),
        ("deed bytecode", |m| m.deed_abi.contracts.values_mut().next().unwrap().compiled.bytecode[200] ^= 1),
        ("commit bytecode", |m| m.commit_abi.contracts.values_mut().next().unwrap().compiled.bytecode[200] ^= 1),
        ("deed template", |m| (m.deed_abi, m.deed_template_hash) = (m.commit_abi.clone(), m.commit_template_hash.clone())),
        ("gap template hash", |m| m.gap_template_hash = "11".repeat(32)),
        ("commit template hash", |m| m.commit_template_hash = "11".repeat(32)),
        ("network", |m| m.network = "mainnet".to_string()),
        ("version", |m| m.version = 6),
        ("covenant id", |m| m.registry_covenant_id = "11".repeat(32)),
        ("genesis outpoint", |m| m.genesis_binding.authorizing_outpoint.index += 1),
        ("genesis output", |m| m.genesis_binding.output_index += 1),
    ];
    for (what, tamper) in tampers {
        let mut m = manifest();
        tamper(&mut m);
        assert!(!proves_deployment(&m, &NETWORK, Some(&PINNED)), "a changed {what} proved");
    }
}

/// A deployment that is true to itself, with one param changed and its own covenant id.
#[test]
fn a_consistent_deployment_with_a_wrong_param_fails_at_the_pin() {
    let mut m = manifest();
    m.params.fee_5plus -= 1;
    let t = successor::compile(&m.params).unwrap();
    m.gap_abi.contracts.values_mut().next().unwrap().compiled.bytecode = t.gap.bytecode.clone();
    m.gap_template_hash = hex::encode(&t.gap.template_hash());
    let (t, _) = successor::check_compile(&m, &NETWORK).unwrap();
    let refused = successor::check_genesis(&m, &t, &NETWORK, Some(&PINNED)).unwrap_err().to_string();
    let own = refused.split_whitespace().find(|w| w.len() == 65).unwrap().trim_end_matches(',').to_string();
    m.registry_covenant_id = own.clone();
    assert!(successor::check_genesis(&m, &t, &NETWORK, Some(&own)).is_ok());
    assert!(successor::check_genesis(&m, &t, &NETWORK, Some(&PINNED)).is_err());
}

#[test]
fn a_successor_of_another_registry_or_pin_fails() {
    let other = Network { registry_covenant_id: "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd", ..NETWORK };
    assert!(!proves_deployment(&manifest(), &other, Some(&PINNED)), "a successor of another registry");
    assert!(!proves_deployment(&manifest(), &NETWORK, Some(&"11".repeat(32))), "another pin");
    assert!(!proves_deployment(&manifest(), &NETWORK, None), "no pin");
}

#[test]
fn the_served_covenant_id_chooses_the_registry() {
    let pinned = Some(PINNED.as_str());
    assert!(matches!(successor::choose(json(), &NETWORK, pinned), Ok(Served::Successor(_))));
    assert!(successor::choose(json(), &NETWORK, None).err().unwrap().is::<Unpinned>());
    let other = "11".repeat(32);
    assert!(successor::choose(json(), &NETWORK, Some(&other)).err().unwrap().is::<Refuted>());

    let mut stranger = json();
    stranger["registryCovenantId"] = other.into();
    assert!(successor::choose(stranger.clone(), &NETWORK, pinned).err().unwrap().is::<Refuted>());
    // An old registry's manifest under an unknown covenant id is wrong with or without a pin.
    stranger["version"] = 6.into();
    assert!(successor::choose(stranger, &NETWORK, None).err().unwrap().is::<Refuted>());
}

fn s(snapshot: &mut Snapshot) -> &mut SuccessorSnapshot {
    snapshot.successor.as_mut().unwrap()
}

#[test]
fn a_tampered_snapshot_fails() {
    let tampers: [Tamper<Snapshot>; 27] = [
        ("dropped name", |x| drop(s(x).deeds.remove(0))),
        ("dropped name with its gaps joined", |x| {
            s(x).deeds.remove(0);
            s(x).gaps = gaps(&s(x).deeds);
        }),
        ("added name", |x| s(x).deeds.push(active("mallory", 4))),
        ("added name with its gaps split", |x| {
            s(x).deeds.push(active("mallory", 4));
            s(x).gaps = gaps(&s(x).deeds);
        }),
        ("repeated name", |x| s(x).deeds.push(active("alice", 1))),
        ("wrong name", |x| s(x).deeds[0].name = Some("alicf".to_string())),
        ("wrong owner", |x| s(x).deeds[1].owner = Some(hex::encode(&[9; 32]))),
        ("wrong owner type", |x| s(x).deeds[1].owner_type = Some(0x86)),
        ("hidden owner", |x| s(x).deeds[1].kind = KIND_OWNER_UNKNOWN),
        ("pending deed", |x| {
            s(x).deeds[1].kind = KIND_PENDING;
            s(x).deeds[1].claim = Some(hex::encode(&[9; 32]));
        }),
        ("hole in the gaps", |x| drop(s(x).gaps.remove(1))),
        ("hole at the top", |x| drop(s(x).gaps.pop())),
        ("repeated gap", |x| {
            let again = s(x).gaps[1].clone();
            s(x).gaps.push(again);
        }),
        ("overlap of two gaps", |x| s(x).gaps[1].lo = s(x).gaps[0].lo.clone()),
        ("gap over a deed", |x| s(x).gaps[1].hi = s(x).gaps[2].hi.clone()),
        ("missing gap list", |x| s(x).gaps.clear()),
        ("wrong root in one gap", |x| s(x).gaps[1].root = "11".repeat(32)),
        ("wrong count in one gap", |x| (s(x).gaps[1].count, s(x).gaps[1].next) = (LEAVES + 1, LEAVES + 1)),
        ("wrong root in every gap", |x| s(x).gaps.iter_mut().for_each(|g| g.root = "11".repeat(32))),
        ("wrong count in every gap", |x| s(x).gaps.iter_mut().for_each(|g| (g.count, g.next) = (LEAVES + 1, LEAVES + 1))),
        ("frontier gap", |x| s(x).gaps[3].next = LEAVES - 1),
        ("position past the list in one gap", |x| s(x).gaps[0].next = LEAVES + 1),
        ("zero root", |x| s(x).gaps.iter_mut().for_each(|g| g.root = "00".repeat(32))),
        ("zero count", |x| s(x).gaps.iter_mut().for_each(|g| (g.count, g.next) = (0, 0))),
        ("other covenant", |x| s(x).registry_covenant_id = "11".repeat(32)),
        ("snapshot of the old registry", |x| s(x).registry_covenant_id = NETWORK.registry_covenant_id.to_string()),
        ("snapshot without the new registry", |x| x.successor = None),
    ];
    for (what, tamper) in tampers {
        let mut x = snapshot();
        tamper(&mut x);
        assert!(!proves_registry(&x, &chain()), "a {what} proved");
    }
}

/// The node holds exactly what the snapshot says, and the registry still does not prove.
#[test]
fn a_registry_before_its_migration_ends_fails() {
    let at = |lo, hi, root, count, next| {
        let state = GapState { lo, hi, root, count, next };
        let address = verify::p2sh_address(&TEMPLATES.gap, &state.encode(), NETWORK.prefix).unwrap();
        (SuccessorGap { lo: hex::encode(&lo), hi: hex::encode(&hi), root: hex::encode(&root), count, next }, address)
    };
    let key = state::key_of("alice");
    let genesis = vec![at(state::KEY_MIN, state::KEY_MAX, state::ZERO32, 0, 0)];
    let half = vec![at(state::KEY_MIN, key, ROOT, 2, 2), at(key, state::KEY_MAX, ROOT, 2, 1)];
    for (what, gaps, deeds, why) in [
        ("genesis gap", genesis, vec![], "holds no migration root"),
        ("half migration", half, vec![active("alice", 1)], "the migration is not complete"),
    ] {
        let (gaps, _): (Vec<_>, Vec<_>) = gaps.into_iter().unzip();
        let mut x = snapshot();
        x.successor = Some(SuccessorSnapshot { registry_covenant_id: PINNED.clone(), gaps, deeds });
        let refused = successor::probe(&x, &TEMPLATES, id(), NETWORK.prefix).expect_err(what).to_string();
        assert!(refused.contains(why), "{what}: {refused}");
    }
}

#[test]
fn a_wrong_node_answer_fails() {
    for missing in chain() {
        let mut node = chain();
        node.remove(&missing);
        assert!(!proves_registry(&snapshot(), &node), "a node without {missing} proved");
    }
    let old = RpcHash::from_bytes(hex::decode32(NETWORK.registry_covenant_id).unwrap());
    for wrong in [None, Some(old)] {
        let entries = chain().into_iter().enumerate().map(|(i, a)| (Some(a), if i == 0 { wrong } else { Some(id()) }));
        assert!(!proves_registry(&snapshot(), &verify::holding(entries, id()).unwrap()), "a UTXO with covenant id {wrong:?} counted");
    }
}

#[test]
fn every_pin_is_one_covenant_id_of_a_known_network() {
    let mut seen = HashSet::new();
    for (name, id) in SUCCESSORS {
        let network = [MAINNET, TESTNET_10].into_iter().find(|n| n.name == *name).expect("a known network");
        assert!(seen.insert(name), "{name} has two pins");
        assert_eq!(hex::encode(&hex::decode32(id).unwrap()), *id);
        assert_ne!(*id, network.registry_covenant_id, "{name} pins its old registry as its new one");
    }
}

/// Runs the verifier against an API that answers every request with `manifest`.
fn exit_code(manifest: &serde_json::Value, args: &[&str]) -> (Option<i32>, String) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let api = format!("http://{}", listener.local_addr().unwrap());
    let body = manifest.to_string();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let _ = stream.read(&mut [0; 4096]);
            let head = format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len());
            let _ = stream.write_all(format!("{head}{body}").as_bytes());
        }
    });
    let out = Command::new(env!("CARGO_BIN_EXE_dotk-verify")).args(["-q", "--api", &api]).args(args).output().unwrap();
    (out.status.code(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

#[test]
fn an_unpinned_registry_has_an_exit_code_of_its_own() {
    let (code, text) = exit_code(&json(), &["--network", "testnet-10"]);
    if successor::pinned(&TESTNET_10).is_none() {
        assert_eq!(code, Some(3), "{text}");
        assert!(text.contains("pins no new registry on testnet-10"), "{text}");
    } else {
        assert_eq!(code, Some(1), "{text}");
    }
    let (code, text) = exit_code(&json(), &["--network", "testnet-10", "--covenant-id", &"11".repeat(32)]);
    assert_eq!(code, Some(1), "{text}");
    let (code, text) = exit_code(&json(), &["--covenant-id", &PINNED]);
    assert_eq!(code, Some(2), "a covenant id from the command line on mainnet: {text}");
}
