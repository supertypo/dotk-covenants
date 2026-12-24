//! The listing escrow: its template, its state, and the addresses that a listing's terms give.

use anyhow::{Result, anyhow, bail, ensure};
use dotk_registry::compile::Template;
use dotk_registry::state::{self, STATUS_ACTIVE};
use dotk_registry::verify::p2sh_address;
use kaspa_addresses::{Address, Prefix, Version as AddressVersion};
use silverscript_lang::ast::Expr;
use silverscript_lang::compiler::{CompileOptions, compile_contract};

/// An escrow version. A listing runs on the template of the version that opened it, so every
/// version stays here while one of its listings is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Version {
    V1 = 1,
    /// The fee is a state field, and a zero window never expires.
    V2 = 2,
    /// P2SH parties, a fee split between the listing venue and the venue of the sale, and a
    /// reserve that comes home on a cancel and half home on an expire.
    V3 = 3,
}

pub const VERSIONS: [Version; 3] = [Version::V1, Version::V2, Version::V3];

impl Version {
    pub fn from_byte(b: u8) -> Result<Self> {
        match b {
            1 => Ok(Self::V1),
            2 => Ok(Self::V2),
            3 => Ok(Self::V3),
            other => bail!("no escrow has version {other}"),
        }
    }

    pub fn source(self) -> &'static str {
        match self {
            Self::V1 => include_str!("../sil/dotk_listing.v1.sil"),
            Self::V2 => include_str!("../sil/dotk_listing.v2.sil"),
            Self::V3 => include_str!("../sil/dotk_listing.v3.sil"),
        }
    }

    pub fn artifact(self) -> &'static str {
        match self {
            Self::V1 => include_str!("../sil/dotk_listing.v1.json"),
            Self::V2 => include_str!("../sil/dotk_listing.v2.json"),
            Self::V3 => include_str!("../sil/dotk_listing.v3.json"),
        }
    }

    /// Pinned, so the proof compares the compiler with a hash that no API serves.
    pub fn template_hash(self) -> &'static str {
        match self {
            Self::V1 => "2ea06ef7c56f9e82562a54cdadde34a4ed3c90b04cb83a4f765abba7cce82f85",
            Self::V2 => "cfc5bc3f94cb3c8d80b30091adaa126ce159e076e72aa13952ac3bde7de179e4",
            Self::V3 => "9ffee3e1383d51b5756abc515001b457e880a06b52c46f14c4a4a7fdeb8631b6",
        }
    }

    /// One data push per state field. V2 adds the fee, and v3 the listing share, each an
    /// eight-byte integer.
    pub fn state_len(self) -> usize {
        match self {
            Self::V1 => 242,
            Self::V2 => 251,
            Self::V3 => 260,
        }
    }

    /// What the listing transaction pays to the escrow at output 1, in sompi.
    pub fn reserve(self) -> u64 {
        match self {
            Self::V1 | Self::V2 => KAS / 2,
            Self::V3 => KAS,
        }
    }

    /// A v3 listing counts only with its reserve. The market serves a v1 or v2 listing without
    /// one, and such a listing never expires.
    pub fn needs_reserve(self) -> bool {
        self == Self::V3
    }

    /// Only a v3 party can be a P2SH script hash.
    pub fn admits_script_hash(self) -> bool {
        self == Self::V3
    }

    pub fn min_price(self) -> u64 {
        match self {
            Self::V1 => V1_MIN_PRICE,
            Self::V2 => V2_MIN_PRICE,
            Self::V3 => V3_MIN_PRICE,
        }
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "v{}", *self as u8)
    }
}

pub const KAS: u64 = 100_000_000;
/// The smallest v2 fee, and the smallest v3 share above zero, for the listing share and the
/// trade share alike.
pub const MIN_FEE: u64 = 20_000_000;
/// A v1 fee is the price divided by this.
pub const V1_FEE_DIVISOR: u64 = 50;
/// A v2 or v3 fee is at most the price divided by this.
pub const FEE_CAP_DIVISOR: u64 = 10;
/// The v1 fee output, a fiftieth of the price, stays at the registry's output floor.
pub const V1_MIN_PRICE: u64 = 10 * KAS;
/// The price at which a tenth reaches the smallest fee.
pub const V2_MIN_PRICE: u64 = MIN_FEE * FEE_CAP_DIVISOR;
pub const V3_MIN_PRICE: u64 = KAS;
pub const MAX_PRICE: u64 = 80_000_000 * KAS;
/// The payload states the window in four bytes.
pub const MAX_WINDOW: u64 = u32::MAX as u64;
/// The listing transaction's output that holds the reserve.
pub const RESERVE_INDEX: u32 = 1;

pub const SCHNORR: u8 = 0x00;
/// A P2SH script hash, as the deed's owner type writes it.
pub const SCRIPT_HASH: u8 = 0x03;
pub const ECDSA_ODD: u8 = 0x85;
pub const ECDSA_EVEN: u8 = 0x86;

/// The dotk venue's address on mainnet. A v1 listing pays its fee to the venue in its state, and
/// the market serves a v1 listing only when that venue is the dotk venue of the registry.
pub const MAINNET_VENUE: &str = "kaspa:qzecl0sx3cdc22xsqkdlmh3qmyp59x8kqswgwrq77znjukzdg59rc7jhsnrsl";

/// The dotk venue of a registry, which every v1 listing that the market serves pays: the mainnet
/// venue on mainnet, and the registry's own devfund on any other network.
pub fn dotk_venue(network: &str, devfund_spk: &str, prefix: Prefix) -> Result<String> {
    if network == "mainnet" {
        return Ok(MAINNET_VENUE.to_string());
    }
    let spk = dotk_registry::hex::decode(devfund_spk)?;
    let key = |at: std::ops::Range<usize>| -> Result<[u8; 32]> { Ok(spk[at].try_into()?) };
    let (scheme, key) = match (spk.len(), spk.first(), spk.last()) {
        (34, Some(0x20), Some(0xac)) => (SCHNORR, key(1..33)?),
        (35, Some(0x21), Some(0xab)) if spk[1] == 0x02 => (ECDSA_EVEN, key(2..34)?),
        (35, Some(0x21), Some(0xab)) if spk[1] == 0x03 => (ECDSA_ODD, key(2..34)?),
        (35, Some(0xaa), Some(0x87)) if spk[1] == 0x20 => (SCRIPT_HASH, key(2..34)?),
        _ => bail!("the devfund script {devfund_spk} pays no address"),
    };
    Ok(owner_address(scheme, &key, prefix)?.to_string())
}

/// What a listing's state takes from the registry: the covenant id, and the deed template. The
/// verifier also holds the registry's dotk venue, which its v1 listings pay.
pub struct Registry {
    pub covenant_id: [u8; 32],
    pub deed: Template,
    pub dotk_venue: String,
}

/// A listing's terms, everything that its escrow state holds besides the registry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listing {
    pub version: Version,
    pub name: String,
    pub seller_type: u8,
    pub seller: [u8; 32],
    pub price: u64,
    /// The whole fee, out of the price. A v1 state holds no fee, which is the price divided by
    /// [`V1_FEE_DIVISOR`].
    pub fee: u64,
    /// The listing venue's part of a v3 fee. The venue of the sale takes the rest. Zero under v1
    /// and v2, whose venue takes the whole fee.
    pub listing_share: u64,
    pub window: u64,
    /// The listing venue. Under v3 both venue fields are zero exactly when the listing share is
    /// zero. Under v1 and v2 the venue is always a key.
    pub venue_type: u8,
    pub venue: [u8; 32],
    pub salt_txid: [u8; 32],
    pub salt_index: u32,
}

/// A party is a key on the curve, or under v3 a P2SH script hash, and never zero. An off-curve key
/// is paid at a script that nobody can spend.
fn party(version: Version, what: &str, scheme: u8, key: &[u8; 32]) -> Result<()> {
    ensure!(*key != [0; 32], "the {what} is zero");
    let on_curve = match scheme {
        SCRIPT_HASH if version.admits_script_hash() => true,
        SCRIPT_HASH => bail!("a {version} {what} is a key, not a script hash"),
        SCHNORR => secp256k1::XOnlyPublicKey::from_slice(key).is_ok(),
        ECDSA_ODD | ECDSA_EVEN => {
            let mut point = [if scheme == ECDSA_EVEN { 0x02 } else { 0x03 }; 33];
            point[1..].copy_from_slice(key);
            secp256k1::PublicKey::from_slice(&point).is_ok()
        }
        other => bail!("the {what} scheme is {other:#04x}, not a key or a script hash"),
    };
    ensure!(on_curve, "the {what} key is not a point on the curve");
    Ok(())
}

fn push_byte(out: &mut Vec<u8>, b: u8) {
    out.extend_from_slice(&[0x01, b]);
}

fn push32(out: &mut Vec<u8>, v: &[u8; 32]) {
    out.push(0x20);
    out.extend_from_slice(v);
}

fn push_int(out: &mut Vec<u8>, v: u64) {
    out.push(0x08);
    out.extend_from_slice(&v.to_le_bytes());
}

fn int(v: u64) -> Expr<'static> {
    Expr::int(i64::try_from(v).expect("every term and length fits a script integer"))
}

/// The registry facts that an escrow state holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryFields {
    pub covenant_id: [u8; 32],
    pub deed_hash: [u8; 32],
    pub deed_prefix_len: u64,
    pub deed_suffix_len: u64,
}

impl Registry {
    pub fn fields(&self) -> RegistryFields {
        RegistryFields {
            covenant_id: self.covenant_id,
            deed_hash: self.deed.template_hash(),
            deed_prefix_len: self.deed.prefix().len() as u64,
            deed_suffix_len: self.deed.suffix().len() as u64,
        }
    }
}

impl Listing {
    /// The terms under which a buy can pass and the market serves the listing.
    pub fn check_terms(&self) -> Result<()> {
        let v = self.version;
        ensure!(state::padded_name(&self.name).is_some(), "the name {:?} is not 1 to 32 bytes", self.name);
        party(v, "seller", self.seller_type, &self.seller)?;
        if v == Version::V3 && self.listing_share == 0 {
            ensure!(self.venue_type == SCHNORR && self.venue == [0; 32], "a listing without a listing share names a venue");
        } else {
            party(v, "venue", self.venue_type, &self.venue)?;
        }
        let min = v.min_price();
        ensure!((min..=MAX_PRICE).contains(&self.price), "the {v} price {} is outside {min} to {MAX_PRICE}", self.price);
        ensure!(self.window <= MAX_WINDOW, "the window {} is above {MAX_WINDOW}", self.window);
        match v {
            Version::V1 => {
                let fee = self.price / V1_FEE_DIVISOR;
                ensure!(self.fee == fee, "a v1 fee is the price divided by {V1_FEE_DIVISOR}, {fee}, not {}", self.fee);
                ensure!(self.listing_share == 0, "a v1 listing has no listing share");
                ensure!(self.window >= 1, "a v1 window is at least 1");
            }
            Version::V2 => {
                ensure!(self.listing_share == 0, "a v2 listing has no listing share");
                ensure!(self.fee >= MIN_FEE, "the fee {} is below {MIN_FEE}", self.fee);
                ensure!(self.fee <= self.price / FEE_CAP_DIVISOR, "the fee {} is above a tenth of the price {}", self.fee, self.price);
            }
            Version::V3 => {
                ensure!(self.fee <= self.price / FEE_CAP_DIVISOR, "the fee {} is above a tenth of the price {}", self.fee, self.price);
                ensure!(self.listing_share <= self.fee, "the listing share {} is above the fee {}", self.listing_share, self.fee);
                for (what, share) in [("listing share", self.listing_share), ("trade share", self.trade_share())] {
                    ensure!(share == 0 || share >= MIN_FEE, "the {what} {share} is neither 0 nor at least {MIN_FEE}");
                }
            }
        }
        Ok(())
    }

    /// What the venue of the sale takes at a v3 buy. Zero under v1 and v2.
    pub fn trade_share(&self) -> u64 {
        match self.version {
            Version::V3 => self.fee.saturating_sub(self.listing_share),
            Version::V1 | Version::V2 => 0,
        }
    }

    /// Whether the listing pays a listing venue, which then has an address.
    pub fn has_venue(&self) -> bool {
        self.version != Version::V3 || self.listing_share > 0
    }

    pub fn key(&self) -> [u8; 32] {
        state::key_of(&self.name)
    }

    pub fn salt(&self) -> [u8; 36] {
        let mut salt = [0u8; 36];
        salt[..32].copy_from_slice(&self.salt_txid);
        salt[32..].copy_from_slice(&self.salt_index.to_le_bytes());
        salt
    }

    /// The escrow's state span, field by field as the source of the listing's version declares it.
    pub fn state(&self, r: &RegistryFields) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.version.state_len());
        push_byte(&mut out, self.seller_type);
        push32(&mut out, &self.seller);
        push32(&mut out, &self.key());
        push_int(&mut out, self.price);
        push_int(&mut out, self.window);
        push_byte(&mut out, self.venue_type);
        push32(&mut out, &self.venue);
        if self.version != Version::V1 {
            push_int(&mut out, self.fee);
        }
        if self.version == Version::V3 {
            push_int(&mut out, self.listing_share);
        }
        push32(&mut out, &r.covenant_id);
        push32(&mut out, &r.deed_hash);
        push_int(&mut out, r.deed_prefix_len);
        push_int(&mut out, r.deed_suffix_len);
        out.push(0x24);
        out.extend_from_slice(&self.salt());
        out
    }

    /// The same fields as constructor arguments, which the compiler writes into the state span.
    pub fn ctor(&self, r: &RegistryFields) -> Vec<Expr<'static>> {
        let mut ctor = vec![
            Expr::byte(self.seller_type),
            Expr::bytes(self.seller.to_vec()),
            Expr::bytes(self.key().to_vec()),
            int(self.price),
            int(self.window),
            Expr::byte(self.venue_type),
            Expr::bytes(self.venue.to_vec()),
        ];
        if self.version != Version::V1 {
            ctor.push(int(self.fee));
        }
        if self.version == Version::V3 {
            ctor.push(int(self.listing_share));
        }
        ctor.extend([
            Expr::bytes(r.covenant_id.to_vec()),
            Expr::bytes(r.deed_hash.to_vec()),
            int(r.deed_prefix_len),
            int(r.deed_suffix_len),
            Expr::bytes(self.salt().to_vec()),
        ]);
        ctor
    }

    /// The listing payload that the listing transaction carries: the magic `dotm`, the version,
    /// the price, the fee from v2, the listing share under v3, the window in four bytes, and the
    /// venue. Integers are little-endian.
    pub fn payload(&self) -> Result<Vec<u8>> {
        let window = u32::try_from(self.window).map_err(|_| anyhow!("the window {} is above {MAX_WINDOW}", self.window))?;
        let mut out = b"dotm".to_vec();
        out.push(self.version as u8);
        out.extend_from_slice(&self.price.to_le_bytes());
        if self.version != Version::V1 {
            out.extend_from_slice(&self.fee.to_le_bytes());
        }
        if self.version == Version::V3 {
            out.extend_from_slice(&self.listing_share.to_le_bytes());
        }
        out.extend_from_slice(&window.to_le_bytes());
        out.push(self.venue_type);
        out.extend_from_slice(&self.venue);
        Ok(out)
    }
}

/// The length of a listing payload under `version`.
pub fn payload_len(version: Version) -> usize {
    match version {
        Version::V1 => 50,
        Version::V2 => 58,
        Version::V3 => 66,
    }
}

/// The terms that a listing payload states, checked against the bounds of its version. The
/// seller, the name and the salt come from the deed that the listing transaction spends, so
/// `base` gives them.
pub fn decode_payload(payload: &[u8], base: &Listing) -> Result<Listing> {
    ensure!(payload.len() > 4 && payload[..4] == *b"dotm", "not a listing payload");
    let version = Version::from_byte(payload[4])?;
    let len = payload_len(version);
    ensure!(payload.len() == len, "a {version} listing payload is {len} bytes, this one is {}", payload.len());
    let u64_at = |at: usize| u64::from_le_bytes(payload[at..at + 8].try_into().expect("8 bytes"));
    let price = u64_at(5);
    let (fee, listing_share, window_at) = match version {
        Version::V1 => (price / V1_FEE_DIVISOR, 0, 13),
        Version::V2 => (u64_at(13), 0, 21),
        Version::V3 => (u64_at(13), u64_at(21), 29),
    };
    let window = u64::from(u32::from_le_bytes(payload[window_at..window_at + 4].try_into().expect("4 bytes")));
    let at = window_at + 4;
    let l = Listing {
        version,
        price,
        fee,
        listing_share,
        window,
        venue_type: payload[at],
        venue: payload[at + 1..at + 33].try_into().expect("32 bytes"),
        ..base.clone()
    };
    l.check_terms()?;
    Ok(l)
}

/// The source of `version` compiled over `ctor`.
pub fn compile(version: Version, ctor: &[Expr<'static>]) -> Result<Template> {
    let c = compile_contract(version.source(), ctor, CompileOptions::default())
        .map_err(|e| anyhow!("compiling the {version} DotkListing: {e}"))?;
    let t = Template { bytecode: c.bytecode.clone(), state_start: c.state_layout.start, state_len: c.state_layout.len };
    let len = version.state_len();
    ensure!(t.state_len == len, "the {version} DotkListing state is {} bytes, expected {len}", t.state_len);
    Ok(t)
}

/// The template of the source of `version`. Every state field has a fixed size, so the bytes
/// around the state do not depend on the listing.
pub fn template(version: Version, r: &Registry) -> Result<Template> {
    let placeholder = Listing {
        version,
        name: "a".to_string(),
        seller_type: SCHNORR,
        seller: [0; 32],
        price: version.min_price(),
        fee: 0,
        listing_share: 0,
        window: 0,
        venue_type: SCHNORR,
        venue: [0; 32],
        salt_txid: [0; 32],
        salt_index: 0,
    };
    compile(version, &placeholder.ctor(&r.fields()))
}

/// The template of the published artifact of `version`.
pub fn published(version: Version) -> Result<Template> {
    let abi: silverscript_abi::SilAbiArtifact = serde_json::from_str(version.artifact())?;
    let mut contracts = abi.contracts.values();
    let (Some(contract), None) = (contracts.next(), contracts.next()) else {
        bail!("the {version} escrow artifact must hold exactly one contract");
    };
    let c = &contract.compiled;
    ensure!(
        c.state_span.offset.checked_add(c.state_span.len).is_some_and(|end| end <= c.bytecode.len()),
        "the {version} escrow artifact's state region lies outside its bytecode"
    );
    Ok(Template { bytecode: c.bytecode.clone(), state_start: c.state_span.offset, state_len: c.state_span.len })
}

/// The template of every version, each compiled from its source.
pub struct Templates([Template; 3]);

impl Templates {
    pub fn new(v1: Template, v2: Template, v3: Template) -> Self {
        Self([v1, v2, v3])
    }

    pub fn of(&self, version: Version) -> &Template {
        &self.0[version as usize - 1]
    }
}

/// One listing's escrow script and its hash, the deed's owner.
pub struct Escrow {
    pub script: Vec<u8>,
    pub owner_hash: [u8; 32],
}

pub fn escrow(t: &Templates, l: &Listing, r: &Registry) -> Result<Escrow> {
    escrow_on(t.of(l.version), l, &r.fields())
}

/// The escrow of `l` on template `t`, which must be of the listing's version.
pub fn escrow_on(t: &Template, l: &Listing, r: &RegistryFields) -> Result<Escrow> {
    let state = l.state(r);
    ensure!(state.len() == t.state_len, "a {} state is {} bytes, the template holds {}", l.version, state.len(), t.state_len);
    let script = t.materialize(&state)?;
    let spk = t.p2sh_spk(&state)?;
    let owner_hash = spk[2..34].try_into().expect("a P2SH script holds a 32-byte hash");
    Ok(Escrow { script, owner_hash })
}

pub fn escrow_address(e: &Escrow, prefix: Prefix) -> Address {
    Address::new(prefix, AddressVersion::ScriptHash, &e.owner_hash)
}

/// The address of the name's deed while the escrow owns it.
pub fn deed_address(r: &Registry, l: &Listing, e: &Escrow, prefix: Prefix) -> Result<Address> {
    let name = state::padded_name(&l.name).ok_or_else(|| anyhow!("the name {:?} is not 1 to 32 bytes", l.name))?;
    p2sh_address(&r.deed, &state::deed_state(STATUS_ACTIVE, &l.key(), SCRIPT_HASH, &e.owner_hash, &name), prefix)
}

/// The address that pays a party: the seller's payout, or the listing venue's share.
pub fn owner_address(scheme: u8, key: &[u8; 32], prefix: Prefix) -> Result<Address> {
    let parity = match scheme {
        SCHNORR => return Ok(Address::new(prefix, AddressVersion::PubKey, key)),
        SCRIPT_HASH => return Ok(Address::new(prefix, AddressVersion::ScriptHash, key)),
        ECDSA_EVEN => 0x02,
        ECDSA_ODD => 0x03,
        other => bail!("scheme {other:#04x} is not a key or a script hash"),
    };
    let mut point = vec![parity];
    point.extend_from_slice(key);
    Ok(Address::new(prefix, AddressVersion::PubKeyECDSA, &point))
}
