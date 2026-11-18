//! The published artifact is the source, compiled, and the state encoder writes what the
//! compiler writes.

use dotk_listing::escrow::{
    self, ECDSA_EVEN, ECDSA_ODD, FEE_CAP_DIVISOR, KAS, Listing, MAX_PRICE, MAX_WINDOW, MIN_FEE, MIN_PRICE, SCHNORR, SCRIPT_HASH,
};
use dotk_registry::hex;
use dotk_registry::verify::MAINNET;
use silverscript_lang::ast::Expr;
use silverscript_lang::compiler::{CompileOptions, compile_contract, sil_abi_artifact_from_compiled};

mod common;
use common::*;

/// The sample state that the artifact carries. Every value is distinct, so a field in the wrong
/// slot shows.
fn sample_ctor() -> Vec<Expr<'static>> {
    vec![
        Expr::byte(SCHNORR),
        Expr::bytes(vec![0x11; 32]),
        Expr::bytes(vec![0x22; 32]),
        Expr::int(1_000_000_000),
        Expr::int(7_776_000),
        Expr::byte(SCHNORR),
        Expr::bytes(vec![0x44; 32]),
        Expr::int(99_999_999),
        Expr::int(88_888_888),
        Expr::bytes(vec![0x55; 32]),
        Expr::bytes(vec![0x66; 32]),
        Expr::int(1000),
        Expr::int(2000),
        Expr::bytes(vec![0x77; 36]),
    ]
}

#[test]
fn the_artifact_is_the_source_compiled() {
    let ctor = sample_ctor();
    let contract = compile_contract(escrow::SOURCE, &ctor, CompileOptions::default()).unwrap();
    let ours = serde_json::to_value(sil_abi_artifact_from_compiled(&contract, &ctor).unwrap()).unwrap();
    let published: serde_json::Value = serde_json::from_str(escrow::ARTIFACT).unwrap();
    assert_eq!(ours, published);
}

/// The guide states the mainnet deed template's lengths.
#[test]
fn the_mainnet_deed_template_has_the_lengths_that_the_guide_states() {
    assert_eq!((REGISTRY.deed.prefix().len(), REGISTRY.deed.suffix().len()), (1, 3116));
    assert_eq!(hex::encode(&REGISTRY.deed.template_hash()), "238a8d0a5af1ea136d50dd49973487929b8e713a84f1bd1650e97776b9a3f5a0");
}

#[test]
fn the_published_template_has_the_pinned_hash() {
    let t = escrow::published().unwrap();
    assert_eq!(hex::encode(&t.template_hash()), escrow::TEMPLATE_HASH);
    assert_eq!((t.state_start, t.state_len), (1, escrow::STATE_LEN));
    assert_eq!(TEMPLATE.prefix(), t.prefix());
    assert_eq!(TEMPLATE.suffix(), t.suffix());
}

/// A listing without a listing venue.
fn no_venue(l: Listing) -> Listing {
    Listing { listing_share: 0, venue_type: SCHNORR, venue: [0; 32], ..l }
}

/// Listings at every bound of the terms and under every scheme.
fn edges() -> Vec<Listing> {
    let base = listing();
    vec![
        base.clone(),
        no_venue(Listing { price: MIN_PRICE, fee: 0, window: 0, ..base.clone() }),
        no_venue(Listing { fee: MIN_FEE, ..base.clone() }),
        Listing { fee: MIN_FEE, listing_share: MIN_FEE, ..base.clone() },
        Listing { fee: 2 * MIN_FEE, listing_share: MIN_FEE, ..base.clone() },
        Listing { price: MAX_PRICE, fee: MAX_PRICE / FEE_CAP_DIVISOR, listing_share: MIN_FEE, window: MAX_WINDOW, ..base.clone() },
        Listing { seller_type: ECDSA_ODD, venue_type: SCHNORR, ..base.clone() },
        Listing { seller_type: ECDSA_EVEN, venue_type: ECDSA_ODD, ..base.clone() },
        Listing { seller_type: SCRIPT_HASH, seller: [0x5c; 32], venue_type: SCRIPT_HASH, venue: [0x5d; 32], ..base.clone() },
        no_venue(Listing { seller_type: SCRIPT_HASH, seller: [0x5c; 32], ..base.clone() }),
        // Script hashes carry any bytes, so the extremes go there.
        Listing {
            name: "a".repeat(32),
            salt_index: 0xdead_beef,
            seller_type: SCRIPT_HASH,
            seller: [0xff; 32],
            venue_type: SCRIPT_HASH,
            venue: [0x01; 32],
            ..base
        },
    ]
}

#[test]
fn the_state_encoder_writes_the_compilers_state() {
    for l in edges() {
        let compiled = escrow::compile(&l.ctor(&REGISTRY)).unwrap();
        assert_eq!(TEMPLATE.materialize(&l.state(&REGISTRY)).unwrap(), compiled.bytecode, "the state of {l:?}");
    }
}

#[test]
fn the_terms_keep_the_bounds_that_a_buy_checks() {
    for l in edges() {
        l.check_terms().unwrap();
    }
    let base = listing();
    let refused = [
        ("a fee above a tenth", Listing { fee: base.price / FEE_CAP_DIVISOR + 1, ..base.clone() }),
        ("a listing share above the fee", Listing { listing_share: base.fee + 1, ..base.clone() }),
        ("a listing share below the floor", Listing { listing_share: MIN_FEE - 1, ..base.clone() }),
        ("a trade share below the floor", Listing { listing_share: base.fee - MIN_FEE + 1, ..base.clone() }),
        ("a whole fee below the floor", no_venue(Listing { fee: MIN_FEE - 1, ..base.clone() })),
        ("a price below the floor", no_venue(Listing { price: MIN_PRICE - 1, fee: 0, ..base.clone() })),
        ("a price above the ceiling", Listing { price: MAX_PRICE + 1, ..base.clone() }),
        ("a price that reads as negative", Listing { price: 1 << 63, ..base.clone() }),
        ("a fee that reads as negative", Listing { fee: 1 << 63, ..base.clone() }),
        ("a listing share that reads as negative", Listing { listing_share: 1 << 63, ..base.clone() }),
        ("a window above four bytes", Listing { window: MAX_WINDOW + 1, ..base.clone() }),
        ("an unknown seller scheme", Listing { seller_type: 0x04, ..base.clone() }),
        ("an unknown venue scheme", Listing { venue_type: 0x04, ..base.clone() }),
        ("a zero seller", Listing { seller: [0; 32], ..base.clone() }),
        ("a zero seller script hash", Listing { seller_type: SCRIPT_HASH, seller: [0; 32], ..base.clone() }),
        ("a share without a venue", Listing { venue_type: SCHNORR, venue: [0; 32], ..base.clone() }),
        ("a share at a zero script hash", Listing { venue_type: SCRIPT_HASH, venue: [0; 32], ..base.clone() }),
        ("a venue without a share", Listing { listing_share: 0, ..base.clone() }),
        ("a venue key without a share", Listing { listing_share: 0, venue_type: SCHNORR, ..base.clone() }),
        ("a venue scheme without a share", Listing { venue_type: SCRIPT_HASH, ..no_venue(base.clone()) }),
        ("an empty name", Listing { name: String::new(), ..base.clone() }),
        ("a name above 32 bytes", Listing { name: "a".repeat(33), ..base }),
    ];
    for (what, l) in refused {
        assert!(l.check_terms().is_err(), "{what} passed");
    }
    assert_eq!(MIN_PRICE, KAS);
    assert_eq!(escrow::RESERVE, KAS);
}

/// A fixed listing on the mainnet registry, for a builder to test its encoder against.
#[test]
fn a_fixed_listing_keeps_its_escrow() {
    let l = listing();
    let e = escrow::escrow(&TEMPLATE, &l, &REGISTRY).unwrap();
    assert_eq!(hex::encode(&e.owner_hash), "5974e9fb3c0d5dffde1360b4e7af1a7b243a1823c148caaedd50524c3322ba50");
    assert_eq!(
        escrow::escrow_address(&e, MAINNET.prefix).to_string(),
        "kaspa:ppvhf60m8sx4ml77zdstfea0rfajgwscy0q53j4wm4g9ynpny2a9q8kgw2t8p"
    );
    assert_eq!(
        escrow::deed_address(&REGISTRY, &l, &e, MAINNET.prefix).unwrap().to_string(),
        "kaspa:pr5anpmj52vfefsayzeztz7r6l8t02h3qcj44s23js7yrt6nq39qxp3hqzhaq"
    );
}
