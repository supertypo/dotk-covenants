//! A successor registry proves from `sil/v2`, its deeds list under v3 alone, and its listings
//! prove like any other.

use dotk_listing::api;
use dotk_listing::escrow::{self, Listing, RESERVE_INDEX, Registry, Templates, VERSIONS, Version};
use dotk_listing::successor::{self, Manifest};
use dotk_listing::verify::{self, Utxo};
use dotk_registry::hex;
use dotk_registry::verify::Network;
use kaspa_addresses::Prefix;

mod common;
use common::{LISTED_TXID, RESERVE_DAA, listing, listing_v1, listing_v2};

/// The test registry that the fixture's successor replaces.
const NETWORK: Network = Network {
    name: "testnet-10",
    prefix: Prefix::Testnet,
    registry_covenant_id: "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
};

fn manifest() -> Manifest {
    serde_json::from_str(include_str!("../../registry/tests/fixtures/successor.json")).unwrap()
}

fn proven() -> Registry {
    let m = manifest();
    successor::check(&m, &NETWORK, Some(&m.registry_covenant_id)).unwrap().0
}

fn templates(r: &Registry) -> Templates {
    let [v1, v2, v3] = VERSIONS.map(|v| escrow::template(v, r).unwrap());
    Templates::new(v1, v2, v3)
}

/// What a true market serves for `l`, a deed of the registry `r`, which a migrate seated at
/// output 1.
fn serve(l: &Listing, t: &Templates, r: &Registry) -> api::Listing {
    let p = NETWORK.prefix;
    let e = escrow::escrow(t, l, r).unwrap();
    api::Listing {
        name: l.name.clone(),
        key: hex::encode(&l.key()),
        owner_hash: hex::encode(&e.owner_hash),
        version: l.version as u8,
        price: l.price,
        fee: Some(l.fee),
        listing_share: (l.version == Version::V3).then_some(l.listing_share),
        window: l.window,
        seller_type: l.seller_type,
        seller: hex::encode(&l.seller),
        seller_address: escrow::owner_address(l.seller_type, &l.seller, p).unwrap().to_string(),
        venue_type: l.venue_type,
        venue: hex::encode(&l.venue),
        venue_address: l.has_venue().then(|| escrow::owner_address(l.venue_type, &l.venue, p).unwrap().to_string()),
        salt_txid: hex::encode(&l.salt_txid),
        salt_index: l.salt_index,
        registry_covenant_id: hex::encode(&r.covenant_id),
        deed_address: escrow::deed_address(r, l, &e, p).unwrap().to_string(),
        escrow_address: escrow::escrow_address(&e, p).to_string(),
        listed_txid: hex::encode(&LISTED_TXID),
        reserve: api::Reserve { txid: hex::encode(&LISTED_TXID), index: RESERVE_INDEX, daa_score: Some(RESERVE_DAA) },
        expires_daa_score: (l.window > 0).then_some(RESERVE_DAA + l.window),
    }
}

fn chain(l: &Listing, t: &Templates, r: &Registry) -> Vec<Utxo> {
    let p = NETWORK.prefix;
    let e = escrow::escrow(t, l, r).unwrap();
    let at =
        |address, index, amount, covenant_id| Utxo { address, txid: LISTED_TXID, index, amount, daa_score: RESERVE_DAA, covenant_id };
    vec![
        at(escrow::deed_address(r, l, &e, p).unwrap(), 0, 100_000_000, Some(r.covenant_id)),
        at(escrow::escrow_address(&e, p), RESERVE_INDEX, l.version.reserve(), None),
    ]
}

fn migrated(l: Listing) -> Listing {
    Listing { salt_index: 1, ..l }
}

#[test]
fn the_successor_proves_from_its_sources() {
    let m = manifest();
    let (r, _) = successor::check(&m, &NETWORK, Some(&m.registry_covenant_id)).unwrap();
    assert_eq!(hex::encode(&r.covenant_id), m.registry_covenant_id);
    assert_eq!(hex::encode(&r.deed.template_hash()), m.deed_template_hash);
}

#[test]
fn a_successor_that_this_repository_does_not_pin_fails() {
    let m = manifest();
    let id = m.registry_covenant_id.clone();
    assert!(successor::check(&m, &NETWORK, None).is_err(), "no pin");
    assert!(successor::check(&m, &NETWORK, Some(&"11".repeat(32))).is_err(), "another pin");
    let other = Network { registry_covenant_id: "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd", ..NETWORK };
    assert!(successor::check(&m, &other, Some(&id)).is_err(), "a successor of another registry");
    let mainnet = Network { name: "mainnet", prefix: Prefix::Mainnet, ..NETWORK };
    assert!(successor::check(&m, &mainnet, Some(&id)).is_err(), "a manifest of another network");
    type Tamper = (&'static str, fn(&mut Manifest));
    let tampers: [Tamper; 6] = [
        ("bond", |m| m.params.bond += 1),
        ("open DAA score", |m| m.params.open_daa += 1),
        ("migration authority", |m| m.params.migration_authority_spk = format!("20{}ac", "33".repeat(32))),
        ("genesis outpoint", |m| m.genesis_binding.authorizing_outpoint.index = 1),
        ("covenant id", |m| m.registry_covenant_id = "11".repeat(32)),
        ("version", |m| m.version = 6),
    ];
    for (what, tamper) in tampers {
        let mut t = manifest();
        tamper(&mut t);
        assert!(successor::check(&t, &NETWORK, Some(&id)).is_err(), "a changed {what} proved");
    }
}

#[test]
fn a_v3_listing_of_a_migrated_deed_proves() {
    let r = proven();
    let t = templates(&r);
    let l = migrated(listing());
    let found = verify::by_address(chain(&l, &t, &r));
    let probe = verify::probe(&[serve(&l, &t, &r)], &t, &r, &NETWORK).unwrap();
    probe.check_chain(&found, &r).unwrap();
}

#[test]
fn a_deed_of_the_successor_never_lists_under_v1_or_v2() {
    let r = proven();
    let t = templates(&r);
    for l in [listing_v1(), listing_v2()] {
        let served = serve(&migrated(l), &t, &r);
        let refused = verify::probe(&[served], &t, &r, &NETWORK).unwrap_err();
        assert!(format!("{refused:#}").contains("v3 alone"), "{refused:#}");
    }
}

#[test]
fn a_listing_that_names_the_other_registry_fails() {
    let r = proven();
    let t = templates(&r);
    let mut served = serve(&migrated(listing()), &t, &r);
    served.registry_covenant_id = NETWORK.registry_covenant_id.to_string();
    assert!(verify::probe(&[served], &t, &r, &NETWORK).is_err());
}
