//! Each published artifact is its source, compiled, and the state encoder writes what the
//! compiler writes.

use dotk_listing::escrow::{
    self, ECDSA_EVEN, ECDSA_ODD, FEE_CAP_DIVISOR, KAS, Listing, MAX_PRICE, MAX_WINDOW, MIN_FEE, RegistryFields, SCHNORR, SCRIPT_HASH,
    V1_FEE_DIVISOR, V1_MIN_PRICE, V2_MIN_PRICE, V3_MIN_PRICE, VERSIONS, Version,
};
use dotk_registry::hex;
use dotk_registry::verify::{MAINNET, TESTNET_10};
use silverscript_lang::ast::Expr;
use silverscript_lang::compiler::{CompileOptions, compile_contract, sil_abi_artifact_from_compiled};

mod common;
use common::*;

/// The sample state that the artifact of `version` carries. Every value is distinct, so a field
/// in the wrong slot shows.
fn sample_ctor(version: Version) -> Vec<Expr<'static>> {
    let mut ctor = vec![
        Expr::byte(SCHNORR),
        Expr::bytes(vec![0x11; 32]),
        Expr::bytes(vec![0x22; 32]),
        Expr::int(1_000_000_000),
        Expr::int(7_776_000),
        Expr::byte(SCHNORR),
        Expr::bytes(vec![0x44; 32]),
        Expr::bytes(vec![0x55; 32]),
        Expr::bytes(vec![0x66; 32]),
        Expr::int(1000),
        Expr::int(2000),
        Expr::bytes(vec![0x77; 36]),
    ];
    if version != Version::V1 {
        ctor.insert(7, Expr::int(99_999_999));
    }
    if version == Version::V3 {
        ctor.insert(8, Expr::int(88_888_888));
    }
    ctor
}

#[test]
fn each_artifact_is_its_source_compiled() {
    for version in VERSIONS {
        let ctor = sample_ctor(version);
        let contract = compile_contract(version.source(), &ctor, CompileOptions::default()).unwrap();
        let mut ours = serde_json::to_value(sil_abi_artifact_from_compiled(&contract, &ctor).unwrap()).unwrap();
        let mut published: serde_json::Value = serde_json::from_str(version.artifact()).unwrap();
        // silverscript v1.0.0 compiled the escrow, and v1.0.2 reproduces its bytes and ABI but for this label.
        assert_eq!(published.as_object_mut().unwrap().remove("compiler_version"), Some("0.1.0".into()), "{version}");
        ours.as_object_mut().unwrap().remove("compiler_version");
        assert_eq!(ours, published, "{version}");
    }
}

/// The guide states the mainnet deed template's lengths.
#[test]
fn the_mainnet_deed_template_has_the_lengths_that_the_guide_states() {
    assert_eq!((REGISTRY.deed.prefix().len(), REGISTRY.deed.suffix().len()), (1, 3116));
    assert_eq!(hex::encode(&REGISTRY.deed.template_hash()), "238a8d0a5af1ea136d50dd49973487929b8e713a84f1bd1650e97776b9a3f5a0");
}

#[test]
fn each_published_template_has_its_pinned_hash() {
    for version in VERSIONS {
        let t = escrow::published(version).unwrap();
        assert_eq!(hex::encode(&t.template_hash()), version.template_hash(), "{version}");
        assert_eq!((t.state_start, t.state_len), (1, version.state_len()), "{version}");
        assert_eq!(TEMPLATES.of(version).prefix(), t.prefix(), "{version}");
        assert_eq!(TEMPLATES.of(version).suffix(), t.suffix(), "{version}");
    }
    let hashes: std::collections::HashSet<_> = VERSIONS.iter().map(|v| v.template_hash()).collect();
    assert_eq!(hashes.len(), 3);
}

/// Each source states the reserve and the reserve output that this crate uses.
#[test]
fn each_source_states_the_reserve_of_its_version() {
    for version in VERSIONS {
        let source = version.source();
        assert!(source.contains(&format!("int constant RESERVE = {};", version.reserve())), "{version}");
        assert!(source.contains(&format!("int constant RESERVE_INDEX = {};", escrow::RESERVE_INDEX)), "{version}");
    }
    assert!(Version::V1.source().contains(&format!("int constant FEE_DIVISOR = {V1_FEE_DIVISOR};")));
    assert!(Version::V2.source().contains(&format!("int constant MIN_FEE = {MIN_FEE};")));
    assert_eq!((Version::V1.reserve(), Version::V2.reserve(), Version::V3.reserve()), (KAS / 2, KAS / 2, KAS));
    assert_eq!(VERSIONS.map(|v| v.needs_reserve()), [false, false, true]);
}

/// A listing without a listing venue.
fn no_venue(l: Listing) -> Listing {
    Listing { listing_share: 0, venue_type: SCHNORR, venue: [0; 32], ..l }
}

fn v1(price: u64, l: Listing) -> Listing {
    Listing { price, fee: price / V1_FEE_DIVISOR, ..l }
}

/// Listings at every bound of the terms and under every scheme.
fn edges() -> Vec<Listing> {
    let base = listing();
    let one = listing_v1();
    let two = listing_v2();
    vec![
        base.clone(),
        no_venue(Listing { price: V3_MIN_PRICE, fee: 0, window: 0, ..base.clone() }),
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
        one.clone(),
        v1(V1_MIN_PRICE, Listing { window: 1, ..one.clone() }),
        v1(MAX_PRICE, Listing { window: MAX_WINDOW, seller_type: SCHNORR, ..one.clone() }),
        Listing { seller_type: ECDSA_EVEN, name: "b".repeat(32), salt_index: u32::MAX, ..one },
        two.clone(),
        Listing { price: V2_MIN_PRICE, fee: MIN_FEE, ..two.clone() },
        Listing { price: MAX_PRICE, fee: MAX_PRICE / FEE_CAP_DIVISOR, window: MAX_WINDOW, ..two.clone() },
        Listing { seller_type: ECDSA_ODD, venue_type: SCHNORR, ..two },
    ]
}

#[test]
fn the_state_encoder_writes_the_compilers_state() {
    let r = REGISTRY.fields();
    for l in edges() {
        let compiled = escrow::compile(l.version, &l.ctor(&r)).unwrap();
        let state = l.state(&r);
        assert_eq!(state.len(), l.version.state_len(), "the state of {l:?}");
        assert_eq!(TEMPLATES.of(l.version).materialize(&state).unwrap(), compiled.bytecode, "the state of {l:?}");
    }
}

#[test]
fn the_terms_keep_the_bounds_that_a_buy_checks() {
    for l in edges() {
        l.check_terms().unwrap_or_else(|e| panic!("{l:?}: {e}"));
    }
    let base = listing();
    let refused = [
        ("a fee above a tenth", Listing { fee: base.price / FEE_CAP_DIVISOR + 1, ..base.clone() }),
        ("a listing share above the fee", Listing { listing_share: base.fee + 1, ..base.clone() }),
        ("a listing share below the floor", Listing { listing_share: MIN_FEE - 1, ..base.clone() }),
        ("a trade share below the floor", Listing { listing_share: base.fee - MIN_FEE + 1, ..base.clone() }),
        ("a whole fee below the floor", no_venue(Listing { fee: MIN_FEE - 1, ..base.clone() })),
        ("a price below the floor", no_venue(Listing { price: V3_MIN_PRICE - 1, fee: 0, ..base.clone() })),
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
    assert_eq!(V3_MIN_PRICE, KAS);
}

#[test]
fn v1_terms_keep_their_bounds() {
    let base = listing_v1();
    let refused = [
        ("a price below 10 KAS", v1(V1_MIN_PRICE - 1, base.clone())),
        ("a price above the ceiling", v1(MAX_PRICE + 1, base.clone())),
        ("a fee above a fiftieth", Listing { fee: base.fee + 1, ..base.clone() }),
        ("a fee below a fiftieth", Listing { fee: base.fee - 1, ..base.clone() }),
        ("a listing share", Listing { listing_share: MIN_FEE, ..base.clone() }),
        ("a zero window", Listing { window: 0, ..base.clone() }),
        ("a window above four bytes", Listing { window: MAX_WINDOW + 1, ..base.clone() }),
        ("a P2SH seller", Listing { seller_type: SCRIPT_HASH, seller: [0x5c; 32], ..base.clone() }),
        ("a P2SH venue", Listing { venue_type: SCRIPT_HASH, venue: [0x5d; 32], ..base.clone() }),
        ("a zero venue", Listing { venue: [0; 32], ..base.clone() }),
        ("a zero seller", Listing { seller: [0; 32], ..base.clone() }),
        ("an unknown venue scheme", Listing { venue_type: 0x04, ..base }),
    ];
    for (what, l) in refused {
        assert!(l.check_terms().is_err(), "a v1 listing with {what} passed");
    }
}

#[test]
fn v2_terms_keep_their_bounds() {
    let base = listing_v2();
    let refused = [
        ("a price below 2 KAS", Listing { price: V2_MIN_PRICE - 1, fee: MIN_FEE, ..base.clone() }),
        ("a price above the ceiling", Listing { price: MAX_PRICE + 1, ..base.clone() }),
        ("a fee below the floor", Listing { fee: MIN_FEE - 1, ..base.clone() }),
        ("a zero fee", Listing { fee: 0, ..base.clone() }),
        ("a fee above a tenth", Listing { fee: base.price / FEE_CAP_DIVISOR + 1, ..base.clone() }),
        ("a listing share", Listing { listing_share: MIN_FEE, ..base.clone() }),
        ("a window above four bytes", Listing { window: MAX_WINDOW + 1, ..base.clone() }),
        ("a P2SH seller", Listing { seller_type: SCRIPT_HASH, seller: [0x5c; 32], ..base.clone() }),
        ("a P2SH venue", Listing { venue_type: SCRIPT_HASH, venue: [0x5d; 32], ..base.clone() }),
        ("no venue", Listing { venue_type: SCHNORR, venue: [0; 32], ..base }),
    ];
    for (what, l) in refused {
        assert!(l.check_terms().is_err(), "a v2 listing with {what} passed");
    }
}

/// A fixed listing on the mainnet registry, for a builder to test its encoder against.
#[test]
fn a_fixed_listing_keeps_its_escrow() {
    let l = listing();
    let e = escrow::escrow(&TEMPLATES, &l, &REGISTRY).unwrap();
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

fn ramp(first: u8) -> [u8; 32] {
    std::array::from_fn(|i| first.wrapping_add(i as u8))
}

/// A listing whose every field holds its own bytes, none of them symmetric. The market's own
/// builders pin the escrow of this listing, so this encoder must give the same bytes.
fn golden(version: Version) -> (Listing, RegistryFields) {
    let price = 1_234_567_890_123;
    let l = Listing {
        version,
        name: "golden".to_string(),
        seller_type: ECDSA_ODD,
        seller: ramp(0x10),
        price,
        fee: if version == Version::V1 { price / V1_FEE_DIVISOR } else { 0x01_0203_0405 },
        listing_share: 0,
        window: 0x0102_0304,
        venue_type: ECDSA_EVEN,
        venue: ramp(0x30),
        salt_txid: ramp(0x90),
        salt_index: 0x0a0b_0c0d,
    };
    let r = RegistryFields { covenant_id: ramp(0xb0), deed_hash: ramp(0xd0), deed_prefix_len: 0x0607, deed_suffix_len: 0x0809 };
    (l, r)
}

/// The owner hash of `l` with the deed key `key` in its state. The golden listing names a key of
/// its own, which no name gives.
fn owner_with_key(l: &Listing, r: &RegistryFields, key: [u8; 32]) -> [u8; 32] {
    let mut state = l.state(r);
    assert_eq!(state[35], 0x20);
    state[36..68].copy_from_slice(&key);
    let spk = TEMPLATES.of(l.version).p2sh_spk(&state).unwrap();
    spk[2..34].try_into().unwrap()
}

#[test]
fn a_fixed_v1_listing_keeps_its_escrow_and_payload() {
    let (l, r) = golden(Version::V1);
    let owner = owner_with_key(&l, &r, ramp(0x50));
    assert_eq!(hex::encode(&owner), "82dbacca33a46091477bf1657baecd8325140ef1a7bbb8807dea5e880885ac8b");
    let e = escrow::Escrow { script: Vec::new(), owner_hash: owner };
    assert_eq!(
        escrow::escrow_address(&e, MAINNET.prefix).to_string(),
        "kaspa:pzpdhtx2xwjxpy2800ck27awekpj29qw7xnmhwyq0h49azqgskkgkdp3hwvtp"
    );
    assert_eq!(
        escrow::escrow_address(&e, TESTNET_10.prefix).to_string(),
        "kaspatest:pzpdhtx2xwjxpy2800ck27awekpj29qw7xnmhwyq0h49azqgskkgkv8hvpj69"
    );
    assert_eq!(
        hex::encode(&l.payload().unwrap()),
        "646f746d01cb04fb711f0100000403020186303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f"
    );
}

#[test]
fn a_fixed_v2_listing_keeps_its_escrow_and_payload() {
    let (l, r) = golden(Version::V2);
    let owner = owner_with_key(&l, &r, ramp(0x50));
    assert_eq!(hex::encode(&owner), "8f3846541ab1898d1ffd54a49abb9302cbb3da7e467638ee62b718d141b2427e");
    let e = escrow::Escrow { script: Vec::new(), owner_hash: owner };
    assert_eq!(
        escrow::escrow_address(&e, MAINNET.prefix).to_string(),
        "kaspa:pz8ns3j5r2ccnrgll422fx4mjvpvhv760er8vw8wv2m3352pkfp8uwvr7m5jq"
    );
    assert_eq!(
        hex::encode(&l.payload().unwrap()),
        "646f746d02cb04fb711f01000005040302010000000403020186303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f"
    );
}

#[test]
fn a_fixed_v3_listing_keeps_its_escrow_and_payload() {
    let (l, r) = golden(Version::V3);
    let l = Listing { listing_share: 0x0201_0000, seller_type: SCRIPT_HASH, venue_type: SCRIPT_HASH, ..l };
    let owner = owner_with_key(&l, &r, ramp(0x50));
    assert_eq!(hex::encode(&owner), "0f9f343e9cf002c117c290ca29d0d4c9e346cd8f249f559b4de2e28d0b5fca14");
    assert_eq!(
        hex::encode(&l.payload().unwrap()),
        "646f746d03cb04fb711f010000050403020100000000000102000000000403020103303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f"
    );
}

/// A v1 listing that the market served on mainnet, rebuilt from its terms on the mainnet registry.
#[test]
fn a_mainnet_v1_listing_rebuilds_to_its_escrow() {
    let price = 50_000_000_000_000;
    let l = Listing {
        version: Version::V1,
        name: "solomon".to_string(),
        seller_type: SCHNORR,
        seller: hex::decode32("31550ae1c038124aae9c83f9ecf12c93ea803396b1d8a3656291874b374b283f").unwrap(),
        price,
        fee: price / V1_FEE_DIVISOR,
        listing_share: 0,
        window: 315_360_000,
        venue_type: SCHNORR,
        venue: hex::decode32(MAINNET_VENUE_KEY).unwrap(),
        salt_txid: hex::decode32("8772c6bfb7af8d419360d78fb4fd8310addfe967a463f4c17d3c6c6a08335dd9").unwrap(),
        salt_index: 0,
    };
    l.check_terms().unwrap();
    let e = escrow::escrow(&TEMPLATES, &l, &REGISTRY).unwrap();
    assert_eq!(hex::encode(&e.owner_hash), "f754e7f29de0f5610f442c2912715ec33cbaa804469a2c96c2af89a675405ebb");
    assert_eq!(
        escrow::escrow_address(&e, MAINNET.prefix).to_string(),
        "kaspa:prm4feljnhs02cg0gskzjyn3tmpnew4gq3rf5tykc2hcnfn4gp0tkp92lp5e4"
    );
    assert_eq!(
        escrow::deed_address(&REGISTRY, &l, &e, MAINNET.prefix).unwrap().to_string(),
        "kaspa:ppfxc44wu4jzgxl635vw95anypp3apzmesglq8ksn2k9tu8j70l3qp4rzwa6z"
    );
}

/// The mainnet venue is the one that the market's v1 listings pay, whatever the devfund. On any
/// other network the venue is the registry's own devfund: on testnet-10 a push of a key and
/// OP_CHECKSIG, and an ECDSA devfund is paid as its key too.
#[test]
fn the_dotk_venue_is_the_mainnet_venue_or_the_registrys_devfund() {
    let mainnet = escrow::owner_address(SCHNORR, &hex::decode32(MAINNET_VENUE_KEY).unwrap(), MAINNET.prefix).unwrap();
    assert_eq!(mainnet.to_string(), escrow::MAINNET_VENUE);
    assert_eq!(escrow::dotk_venue(MAINNET.name, &params().devfund_spk, MAINNET.prefix).unwrap(), escrow::MAINNET_VENUE);
    let devfund_spk = "20a44e35e10b33de670d30b8d27c5a111bab8462e52a701c1871f3cceabd131bd5ac";
    assert_eq!(
        escrow::dotk_venue(TESTNET_10.name, devfund_spk, TESTNET_10.prefix).unwrap(),
        "kaspatest:qzjyud0ppveauecdxzudylz6zyd6hprzu548q8qcw8eue64azvda2dhpelynx",
        "the testnet-10 devfund"
    );
    let x = &devfund_spk[2..66];
    let even = escrow::dotk_venue("testnet-11", &format!("2102{x}ab"), TESTNET_10.prefix).unwrap();
    let key = hex::decode32(x).unwrap();
    assert_eq!(even, escrow::owner_address(escrow::ECDSA_EVEN, &key, TESTNET_10.prefix).unwrap().to_string());
    let script = escrow::dotk_venue("testnet-11", &format!("aa20{x}87"), TESTNET_10.prefix).unwrap();
    assert_eq!(script, escrow::owner_address(escrow::SCRIPT_HASH, &key, TESTNET_10.prefix).unwrap().to_string());
    for bad in ["", "51", &format!("aa21{x}87"), &format!("2104{x}ab")] {
        assert!(escrow::dotk_venue("testnet-11", bad, TESTNET_10.prefix).is_err(), "{bad}");
    }
}

#[test]
fn a_payload_round_trips_under_each_version() {
    let samples = [listing(), no_venue(listing()), listing_v1(), listing_v2()];
    for l in samples {
        let payload = l.payload().unwrap();
        assert_eq!(payload.len(), escrow::payload_len(l.version));
        let base = Listing { price: 0, fee: 0, listing_share: 0, window: 0, venue: [0; 32], ..l.clone() };
        assert_eq!(escrow::decode_payload(&payload, &base).unwrap(), l);

        let mut short = payload.clone();
        short.pop();
        assert!(escrow::decode_payload(&short, &base).is_err(), "a short {} payload", l.version);
        let mut magic = payload.clone();
        magic[0] = b'c';
        assert!(escrow::decode_payload(&magic, &base).is_err(), "a {} payload without the magic", l.version);
        for version in [0, 4, 0xff] {
            let mut other = payload.clone();
            other[4] = version;
            assert!(escrow::decode_payload(&other, &base).is_err(), "a payload of version {version}");
        }
        for version in VERSIONS.into_iter().filter(|v| *v != l.version) {
            let mut other = payload.clone();
            other[4] = version as u8;
            assert!(escrow::decode_payload(&other, &base).is_err(), "a {} payload read as {version}", l.version);
        }
        let mut cheap = payload.clone();
        cheap[5..13].copy_from_slice(&(l.version.min_price() - 1).to_le_bytes());
        assert!(escrow::decode_payload(&cheap, &base).is_err(), "a {} payload under its price floor", l.version);
    }
    let mut no_window = listing_v1().payload().unwrap();
    no_window[13..17].copy_from_slice(&0u32.to_le_bytes());
    assert!(escrow::decode_payload(&no_window, &listing_v1()).is_err(), "a zero v1 window");
    assert!(Listing { window: MAX_WINDOW + 1, ..listing() }.payload().is_err());
}
