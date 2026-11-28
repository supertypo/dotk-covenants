//! A true market answer proves, and every tampered or wrong answer fails.

use dotk_listing::api;
use dotk_listing::escrow::{self, ECDSA_EVEN, ECDSA_ODD, FEE_CAP_DIVISOR, KAS, Listing, MIN_FEE, SCHNORR, SCRIPT_HASH, Version};
use dotk_listing::verify;
use dotk_registry::hex;
use dotk_registry::verify::MAINNET;

mod common;
use common::*;

/// A one-line change to an answer, and its name for the failure message.
type Tamper<T> = (&'static str, fn(&mut T));

/// A second listing, of a name that never expires.
fn other() -> Listing {
    Listing { name: "bob".to_string(), window: 0, salt_txid: [0x78; 32], ..listing() }
}

fn served() -> Vec<api::Listing> {
    vec![serve(&listing()), serve(&other())]
}

fn utxos() -> Vec<verify::Utxo> {
    let mut all = chain(&listing());
    all.extend(chain(&other()));
    all
}

#[test]
fn the_true_answer_proves() {
    assert!(proves(&served(), utxos()));
    let probe = verify::probe(&served(), &TEMPLATES, &REGISTRY, &MAINNET).unwrap();
    assert_eq!(probe.listings.len(), 2);
}

#[test]
fn a_tampered_listing_fails() {
    let tampers: [Tamper<api::Listing>; 28] = [
        ("price", |l| l.price += 1),
        ("fee", |l| l.fee = l.fee.map(|f| f + 1)),
        ("missing fee", |l| l.fee = None),
        ("listing share", |l| l.listing_share = l.listing_share.map(|s| s + 1)),
        ("missing listing share", |l| l.listing_share = None),
        ("listing share moved into the trade share", |l| l.listing_share = Some(0)),
        ("window", |l| l.window += 1),
        ("seller", |l| l.seller = hex::encode(&[0x12; 32])),
        ("seller type", |l| l.seller_type = 0x85),
        ("venue", |l| l.venue = hex::encode(&[0x45; 32])),
        ("venue type", |l| l.venue_type = 0x85),
        ("salt", |l| l.salt_txid = hex::encode(&[0x79; 32])),
        ("salt index", |l| l.salt_index = 1),
        ("name", |l| l.name = "alicf".to_string()),
        ("key", |l| l.key = hex::encode(&[0x13; 32])),
        ("owner hash", |l| l.owner_hash = hex::encode(&[0x14; 32])),
        ("escrow address", |l| l.escrow_address = l.seller_address.clone()),
        ("deed address", |l| l.deed_address = l.escrow_address.clone()),
        ("seller address", |l| l.seller_address = l.venue_address.clone().unwrap()),
        ("venue address", |l| l.venue_address = Some(l.seller_address.clone())),
        ("missing venue address", |l| l.venue_address = None),
        ("venue address on another network", |l| {
            l.venue_address = l.venue_address.as_ref().map(|a| a.replacen("kaspa:", "kaspatest:", 1))
        }),
        ("registry", |l| l.registry_covenant_id = "11".repeat(32)),
        ("reserve transaction", |l| l.reserve.txid = hex::encode(&[0x15; 32])),
        ("reserve output", |l| l.reserve.index = 0),
        ("expiry", |l| l.expires_daa_score = l.expires_daa_score.map(|e| e + 1)),
        ("missing expiry", |l| l.expires_daa_score = None),
        ("reserve age", |l| l.reserve.daa_score = l.reserve.daa_score.map(|d| d - 1)),
    ];
    for (what, tamper) in tampers {
        let mut s = served();
        tamper(&mut s[0]);
        assert!(!proves(&s, utxos()), "a changed {what} proved");
    }
}

#[test]
fn an_expiry_on_a_listing_that_never_expires_fails() {
    let mut s = served();
    s[1].expires_daa_score = Some(RESERVE_DAA);
    assert!(!proves(&s, utxos()));
}

/// Terms that a buy refuses fail, even when every served address and hash is the one they give.
#[test]
fn a_listing_that_nobody_can_buy_fails() {
    let base = listing();
    let refused = [
        ("a listing share below the floor", Listing { listing_share: MIN_FEE - 1, ..base.clone() }),
        ("a trade share below the floor", Listing { listing_share: base.fee - MIN_FEE + 1, ..base.clone() }),
        ("a fee above a tenth", Listing { fee: base.price / FEE_CAP_DIVISOR + 1, ..base.clone() }),
        ("a price below 1 KAS", no_venue(Listing { price: KAS - 1, fee: 0, ..base.clone() })),
        ("a venue without a share", Listing { listing_share: 0, ..base.clone() }),
        ("a price above the ceiling", Listing { price: escrow::MAX_PRICE + 1, ..base.clone() }),
        ("a window above 32 bits", Listing { window: u64::from(u32::MAX) + 1, ..base.clone() }),
        ("a venue key off the curve", Listing { venue_type: SCHNORR, venue: off_curve(), ..base.clone() }),
        ("a seller key off the curve", Listing { seller_type: SCHNORR, seller: off_curve(), ..base.clone() }),
        ("an ECDSA venue key off the curve", Listing { venue_type: ECDSA_EVEN, venue: off_curve_ecdsa(), ..base.clone() }),
    ];
    for (what, l) in refused {
        assert!(!proves(&[serve(&l)], chain(&l)), "{what} proved");
    }
    // Schemes that have no address: the served listing keeps an honest address beside them.
    type Edit = fn(&mut api::Listing);
    let schemes: [(&str, Edit); 4] = [
        ("an unknown seller scheme", |s| s.seller_type = 0x01),
        ("a covenant seller", |s| s.seller_type = 0x04),
        ("a zero seller", |s| s.seller = hex::encode(&[0; 32])),
        ("a venue scheme beside a zero venue", |s| s.venue_type = ECDSA_ODD),
    ];
    for (what, edit) in schemes {
        let l = if what.contains("zero venue") { no_venue(base.clone()) } else { base.clone() };
        let mut s = serve(&l);
        edit(&mut s);
        assert!(!proves(&[s], chain(&l)), "{what} proved");
    }
}

/// The smallest x-only key that is no point on the curve.
fn off_curve() -> [u8; 32] {
    (1u8..)
        .map(|b| {
            let mut k = [0u8; 32];
            k[31] = b;
            k
        })
        .find(|k| secp256k1::XOnlyPublicKey::from_slice(k).is_err())
        .unwrap()
}

/// The smallest x with no even-y point on the curve.
fn off_curve_ecdsa() -> [u8; 32] {
    (1u8..)
        .map(|b| {
            let mut k = [0u8; 32];
            k[31] = b;
            k
        })
        .find(|k| {
            let mut p = [0x02; 33];
            p[1..].copy_from_slice(k);
            secp256k1::PublicKey::from_slice(&p).is_err()
        })
        .unwrap()
}

/// A listing without a listing venue.
fn no_venue(l: Listing) -> Listing {
    Listing { listing_share: 0, venue_type: SCHNORR, venue: [0; 32], ..l }
}

/// P2SH parties, a listing without a venue, and a listing without a fee prove like any other.
#[test]
fn every_kind_of_party_and_share_proves() {
    let base = listing();
    let kinds = [
        ("a P2SH seller", Listing { seller_type: SCRIPT_HASH, seller: [0x5c; 32], ..base.clone() }),
        ("a P2SH venue", Listing { venue_type: SCRIPT_HASH, venue: [0x5d; 32], ..base.clone() }),
        ("only a listing share", Listing { listing_share: base.fee, ..base.clone() }),
        ("only a trade share", no_venue(base.clone())),
        ("no fee at 1 KAS", no_venue(Listing { price: KAS, fee: 0, ..base.clone() })),
    ];
    for (what, l) in kinds {
        let s = serve(&l);
        assert_eq!(s.venue_address.is_some(), l.listing_share > 0, "{what}");
        assert!(proves(&[s], chain(&l)), "{what} failed");
    }
    let p2sh = Listing { seller_type: SCRIPT_HASH, seller: [0x5c; 32], ..base };
    let address = escrow::owner_address(p2sh.seller_type, &p2sh.seller, MAINNET.prefix).unwrap();
    assert_eq!(address.version, kaspa_addresses::Version::ScriptHash);
    assert_eq!(serve(&p2sh).seller_address, address.to_string());
}

/// A listing without a venue serves no venue address, and one that names an address fails.
#[test]
fn a_venue_address_on_a_listing_without_a_venue_fails() {
    let l = no_venue(listing());
    let mut s = serve(&l);
    s.venue_address = Some(escrow::owner_address(SCHNORR, &[0; 32], MAINNET.prefix).unwrap().to_string());
    assert!(!proves(&[s], chain(&l)));
}

#[test]
fn a_repeated_listing_fails() {
    let mut s = served();
    s.push(serve(&listing()));
    assert!(!proves(&s, utxos()));
}

#[test]
fn a_wrong_node_answer_fails() {
    let tampers: [Tamper<Vec<verify::Utxo>>; 8] = [
        ("no deed", |u| drop(u.remove(0))),
        ("a deed of another covenant", |u| u[0].covenant_id = Some([0x11; 32])),
        ("a deed without a covenant", |u| u[0].covenant_id = None),
        ("no reserve", |u| drop(u.remove(1))),
        ("a reserve of another value", |u| u[1].amount += 1),
        ("half a reserve", |u| u[1].amount /= 2),
        ("a reserve of another age", |u| u[1].daa_score += 1),
        ("a reserve at another output", |u| u[1].index = 2),
    ];
    for (what, tamper) in tampers {
        let mut u = utxos();
        tamper(&mut u);
        assert!(!proves(&served(), u), "a node with {what} proved");
    }
}

/// Each lie states other terms whole, with every address and hash recomputed from them, so only
/// the node can refute it.
#[test]
fn a_consistent_lie_about_a_term_fails_on_chain() {
    let base = listing();
    let lies = [
        ("price", Listing { price: base.price + 1, ..base.clone() }),
        ("fee", Listing { fee: base.fee + 1, ..base.clone() }),
        ("listing share", Listing { listing_share: base.listing_share + 1, ..base.clone() }),
        ("no listing venue", no_venue(base.clone())),
        ("a P2SH seller", Listing { seller_type: SCRIPT_HASH, ..base.clone() }),
        ("a P2SH venue", Listing { venue_type: SCRIPT_HASH, ..base.clone() }),
        ("window", Listing { window: base.window + 1, ..base.clone() }),
        ("no expiry", Listing { window: 0, ..base.clone() }),
        ("venue", Listing { venue: other().seller, venue_type: other().seller_type, ..base.clone() }),
        ("seller", Listing { seller: base.venue, seller_type: base.venue_type, ..base.clone() }),
        ("salt", Listing { salt_txid: [0x79; 32], ..base.clone() }),
    ];
    for (what, lie) in lies {
        lie.check_terms().unwrap();
        assert!(!proves(&[serve(&lie)], chain(&base)), "a consistent lie about the {what} proved");
    }
}

/// Anyone can pay to an escrow's address, so a reserve proves only beside the deed, at output 1
/// of the transaction whose output 0 is the deed.
#[test]
fn a_reserve_of_another_transaction_fails() {
    let mut s = served();
    s[0].listed_txid = hex::encode(&[0x5a; 32]);
    s[0].reserve.txid = s[0].listed_txid.clone();
    let mut u = utxos();
    u.push(verify::Utxo { txid: [0x5a; 32], ..u[1].clone() });
    assert!(!proves(&s, u.clone()), "a reserve paid in another transaction proved");
    u.push(verify::Utxo { txid: [0x5a; 32], index: 0, ..u[0].clone() });
    u.remove(0);
    assert!(proves(&s, u), "the same claim with the deed at that transaction failed");
}

#[test]
fn a_deed_at_another_output_fails() {
    let mut u = utxos();
    u[0].index = 2;
    assert!(!proves(&served(), u));
}

/// A listing with a window and its reserve on chain expires, so the market cannot hide the
/// reserve and claim that it never does.
#[test]
fn a_hidden_reserve_fails() {
    let mut s = served();
    s[0].reserve.daa_score = None;
    s[0].expires_daa_score = None;
    assert!(!proves(&s, utxos()));
}

#[test]
fn a_reserve_older_than_its_deed_fails() {
    let mut s = served();
    let mut u = utxos();
    s[0].reserve.daa_score = Some(RESERVE_DAA - 1);
    s[0].expires_daa_score = Some(RESERVE_DAA - 1 + s[0].window);
    u[1].daa_score = RESERVE_DAA - 1;
    assert!(!proves(&s, u));
}

/// A listing needs its reserve, whether the market serves one or not.
#[test]
fn a_listing_without_its_reserve_fails() {
    let mut s = served();
    s[0].reserve.daa_score = None;
    s[0].expires_daa_score = None;
    let mut u = utxos();
    u.remove(1);
    assert!(!proves(&s, u.clone()), "a listing whose reserve is gone");
    u.remove(0);
    assert!(!proves(&s, u));
}

#[test]
fn a_listing_under_a_version_that_no_escrow_has_fails() {
    for version in [0, 4, 0xff] {
        let mut s = served();
        s[0].version = version;
        assert!(!proves(&s, utxos()), "version {version} proved");
    }
}

#[test]
fn a_lookup_proves_only_the_name_it_asked_for() {
    let alice = serve(&listing());
    verify::check_named(&alice, "alice").unwrap();
    assert!(verify::check_named(&alice, "bob").is_err(), "the listing of alice answered for bob");
    let carol = serve(&listing_v1());
    verify::check_named(&carol, "carol").unwrap();
    assert!(proves(&[carol], chain(&listing_v1())), "a lookup of a v1 listing failed");
}

/// The listings of every version, in one answer.
fn mixed() -> (Vec<api::Listing>, Vec<verify::Utxo>) {
    let all = [listing(), other(), listing_v1(), listing_v2()];
    (all.iter().map(serve).collect(), all.iter().flat_map(chain).collect())
}

#[test]
fn listings_of_every_version_prove_together() {
    let (s, u) = mixed();
    assert!(proves(&s, u.clone()));
    let probe = verify::probe(&s, &TEMPLATES, &REGISTRY, &MAINNET).unwrap();
    assert_eq!(probe.versions(), "1 v1, 1 v2, 2 v3");
    assert!(probe.check_chain(&verify::by_address(u), &REGISTRY).unwrap().contains("all 4 listings"));
}

/// A v1 listing as an older market serves it: without the fee, which the price gives.
#[test]
fn a_v1_listing_without_its_fee_proves() {
    let mut s = serve(&listing_v1());
    s.fee = None;
    assert!(proves(&[s], chain(&listing_v1())));
}

#[test]
fn a_tampered_v1_or_v2_listing_fails() {
    let tampers: [Tamper<api::Listing>; 20] = [
        ("price", |l| l.price += 1),
        ("fee", |l| l.fee = l.fee.map(|f| f + 1)),
        ("listing share", |l| l.listing_share = Some(0)),
        ("window", |l| l.window += 1),
        ("seller", |l| l.seller = hex::encode(&[0x12; 32])),
        ("seller type", |l| l.seller_type = if l.seller_type == ECDSA_ODD { ECDSA_EVEN } else { ECDSA_ODD }),
        ("venue", |l| l.venue = hex::encode(&[0x45; 32])),
        ("venue type", |l| l.venue_type = if l.venue_type == ECDSA_ODD { ECDSA_EVEN } else { ECDSA_ODD }),
        ("salt", |l| l.salt_txid = hex::encode(&[0x79; 32])),
        ("salt index", |l| l.salt_index += 1),
        ("name", |l| l.name = "carom".to_string()),
        ("owner hash", |l| l.owner_hash = hex::encode(&[0x14; 32])),
        ("escrow address", |l| l.escrow_address = l.seller_address.clone()),
        ("deed address", |l| l.deed_address = l.escrow_address.clone()),
        ("seller address", |l| l.seller_address = l.venue_address.clone().unwrap()),
        ("venue address", |l| l.venue_address = Some(l.seller_address.clone())),
        ("missing venue address", |l| l.venue_address = None),
        ("version 3", |l| l.version = 3),
        ("another old version", |l| l.version = if l.version == 1 { 2 } else { 1 }),
        ("expiry", |l| l.expires_daa_score = Some(l.expires_daa_score.unwrap_or(RESERVE_DAA) + 1)),
    ];
    for l in [listing_v1(), listing_v2()] {
        for (what, tamper) in tampers {
            let mut s = serve(&l);
            tamper(&mut s);
            assert!(!proves(&[s], chain(&l)), "a {} listing with a changed {what} proved", l.version);
        }
    }
    let mut s = serve(&listing_v2());
    s.fee = None;
    assert!(!proves(&[s], chain(&listing_v2())), "a v2 listing without its fee proved");
}

/// A v1 listing counts only at the dotk venue of the network, whatever its own escrow holds.
#[test]
fn a_v1_listing_at_another_venue_fails() {
    let elsewhere = Listing { venue_type: ECDSA_EVEN, venue: listing().venue, ..listing_v1() };
    elsewhere.check_terms().unwrap();
    assert!(!proves(&[serve(&elsewhere)], chain(&elsewhere)), "a v1 listing at another venue proved");
    let v2 = Listing { version: Version::V2, ..elsewhere };
    assert!(proves(&[serve(&v2)], chain(&v2)), "a v2 listing pays any venue");
}

/// Terms that a buy under the listing's own version refuses fail, even when every served address
/// and hash is the one they give.
#[test]
fn a_v1_or_v2_listing_that_nobody_can_buy_fails() {
    let one = listing_v1();
    let two = listing_v2();
    let refused = [
        ("a v1 price below 10 KAS", Listing { price: 10 * KAS - 50, fee: (10 * KAS - 50) / 50, ..one.clone() }),
        ("a v1 fee off a fiftieth", Listing { fee: one.fee - 1, ..one.clone() }),
        ("a v1 window of zero", Listing { window: 0, ..one.clone() }),
        ("a v1 P2SH seller", Listing { seller_type: SCRIPT_HASH, seller: [0x5c; 32], ..one.clone() }),
        ("a v1 seller key off the curve", Listing { seller_type: SCHNORR, seller: off_curve(), ..one }),
        ("a v2 fee below the floor", Listing { fee: MIN_FEE - 1, ..two.clone() }),
        ("a v2 fee above a tenth", Listing { fee: two.price / FEE_CAP_DIVISOR + 1, ..two.clone() }),
        ("a v2 price below 2 KAS", Listing { price: 2 * KAS - 1, fee: MIN_FEE, ..two.clone() }),
        ("a v2 P2SH venue", Listing { venue_type: SCRIPT_HASH, venue: [0x5d; 32], ..two.clone() }),
        ("a v2 zero venue", Listing { venue_type: SCHNORR, venue: [0; 32], ..two.clone() }),
        ("a v2 venue key off the curve", Listing { venue_type: SCHNORR, venue: off_curve(), ..two }),
    ];
    for (what, l) in refused {
        assert!(!proves(&[serve(&l)], chain(&l)), "{what} proved");
    }
}

/// A v1 or v2 listing can have no reserve, and then the market serves none. Its `expire` reads
/// only the outpoint, so any amount at output 1 is its reserve, and the market must serve it.
#[test]
fn a_v1_or_v2_reserve_is_optional_and_any_amount_at_output_1() {
    for l in [listing_v1(), listing_v2()] {
        let v = l.version;
        let mut bare = serve(&l);
        bare.reserve.daa_score = None;
        bare.expires_daa_score = None;
        let mut deed_only = chain(&l);
        deed_only.remove(1);
        assert!(proves(&[bare.clone()], deed_only.clone()), "a {v} listing without a reserve failed");
        assert!(!proves(&[bare.clone()], chain(&l)), "a {v} reserve that the market hides proved");
        assert!(!proves(&[serve(&l)], deed_only), "a served {v} reserve that the node does not show proved");

        // Any amount at output 1 expires the listing, so the market cannot hide it as no reserve.
        for amount in [1, Version::V3.reserve(), v.reserve() - 1] {
            let mut odd = chain(&l);
            odd[1].amount = amount;
            assert!(proves(&[serve(&l)], odd.clone()), "a {v} reserve of {amount} served failed");
            assert!(!proves(&[bare.clone()], odd), "a {v} reserve of {amount} that the market hides proved");
        }
        let tampers: [Tamper<Vec<verify::Utxo>>; 2] =
            [("a reserve at another output", |u| u[1].index = 2), ("a reserve of another age", |u| u[1].daa_score += 1)];
        for (what, tamper) in tampers {
            let mut u = chain(&l);
            tamper(&mut u);
            assert!(!proves(&[serve(&l)], u), "a {v} listing with {what} proved");
        }
    }
    let mut u = chain(&listing());
    u[1].amount = Version::V1.reserve();
    assert!(!proves(&[serve(&listing())], u), "a v3 listing with the v1 reserve proved");
}

/// Each lie states other terms whole, with every address and hash recomputed from them, so only
/// the node can refute it. That includes the same terms under another version.
#[test]
fn a_consistent_lie_about_a_v1_or_v2_term_fails_on_chain() {
    let one = listing_v1();
    let two = listing_v2();
    let lies = [
        (one.clone(), Listing { price: one.price + 50, fee: (one.price + 50) / 50, ..one.clone() }),
        (one.clone(), Listing { window: one.window + 1, ..one.clone() }),
        (one.clone(), Listing { seller_type: ECDSA_EVEN, ..one.clone() }),
        (one.clone(), Listing { salt_index: 3, ..one.clone() }),
        (one.clone(), Listing { version: Version::V2, ..one.clone() }),
        (two.clone(), Listing { fee: two.fee + 1, ..two.clone() }),
        (two.clone(), Listing { window: 1, ..two.clone() }),
        (two.clone(), Listing { venue_type: ECDSA_ODD, ..two.clone() }),
        (two.clone(), Listing { version: Version::V3, listing_share: two.fee, ..two.clone() }),
        // A v2 listing served as v1, which would dodge the v2 fee bounds.
        (two.clone(), Listing { version: Version::V1, fee: two.price / 50, window: two.window.max(1), ..two.clone() }),
    ];
    for (truth, lie) in lies {
        lie.check_terms().unwrap();
        assert!(!proves(&[serve(&lie)], chain(&truth)), "a consistent lie {lie:?} proved");
    }
}
