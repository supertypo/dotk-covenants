use std::collections::HashMap;

use anyhow::{Result, anyhow, ensure};
use dotk_registry::api::Manifest;
use dotk_registry::compile::Template;
use dotk_registry::hex;
use dotk_registry::verify::{self as registry, Network};
use kaspa_addresses::Address;

use crate::api;
use crate::escrow::{self, Listing, RESERVE_INDEX, Registry, Templates, VERSIONS, Version};

/// Step 1: the registry runs on its contracts, which gives the deed template.
pub fn check_registry(manifest: &Manifest, network: &Network) -> Result<(Registry, String)> {
    let (t, _) = registry::check_compile_on(manifest, network)?;
    let (id, _) = registry::check_genesis_on(manifest, &t, network)?;
    let deed_hash = hex::encode(&t.deed.template_hash());
    let detail =
        format!("the {} registry runs on its contracts\n  covenant id {id}\n  DotkDeed template hash {deed_hash}", network.name);
    let dotk_venue = escrow::dotk_venue(network.name, &manifest.params.devfund_spk, network.prefix)?;
    Ok((Registry { covenant_id: id.as_bytes(), deed: t.deed, dotk_venue }, detail))
}

/// Step 2: each escrow source compiles to its published template, with the hash that this
/// repository pins.
pub fn check_escrow(r: &Registry) -> Result<(Templates, String)> {
    let mut lines = vec!["every escrow source compiles to its published template".to_string()];
    let mut ours = Vec::new();
    for version in VERSIONS {
        let fresh = escrow::template(version, r)?;
        let theirs = escrow::published(version)?;
        ensure!(
            fresh.prefix() == theirs.prefix() && fresh.suffix() == theirs.suffix() && fresh.state_len == theirs.state_len,
            "the {version} escrow source compiles to template hash {}, but the artifact holds template hash {}",
            hex::encode(&fresh.template_hash()),
            hex::encode(&theirs.template_hash())
        );
        let hash = hex::encode(&fresh.template_hash());
        let pinned = version.template_hash();
        ensure!(hash == pinned, "the {version} escrow's template hash is {hash}, but this repository pins {pinned}");
        lines.push(format!("  {version} DotkListing template hash {hash} ({} bytes)", fresh.bytecode.len()));
        ours.push(fresh);
    }
    let [v1, v2, v3]: [Template; 3] = ours.try_into().map_err(|_| anyhow!("three escrow versions"))?;
    Ok((Templates::new(v1, v2, v3), lines.join("\n")))
}

fn equal(what: &str, served: &str, ours: &str) -> Result<()> {
    ensure!(served == ours, "the API serves {what} {served}, but the terms give {ours}");
    Ok(())
}

/// A served listing's terms, read from the hex the API serves. A v1 listing need not serve its
/// fee, which follows from the price, and only a v3 listing serves a listing share.
pub fn terms(l: &api::Listing) -> Result<Listing> {
    let version = Version::from_byte(l.version)?;
    let fee = match (version, l.fee) {
        (Version::V1, fee) => fee.unwrap_or(l.price / escrow::V1_FEE_DIVISOR),
        (_, Some(fee)) => fee,
        (_, None) => anyhow::bail!("the API serves no fee"),
    };
    let listing_share = match (version, l.listing_share) {
        (Version::V3, Some(share)) => share,
        (Version::V3, None) => anyhow::bail!("the API serves no listing share"),
        (_, Some(_)) => anyhow::bail!("the API serves a listing share for a {version} listing, which has none"),
        (_, None) => 0,
    };
    Ok(Listing {
        version,
        name: l.name.clone(),
        seller_type: l.seller_type,
        seller: hex::decode32(&l.seller)?,
        price: l.price,
        fee,
        listing_share,
        window: l.window,
        venue_type: l.venue_type,
        venue: hex::decode32(&l.venue)?,
        salt_txid: hex::decode32(&l.salt_txid)?,
        salt_index: l.salt_index,
    })
}

/// What the node must hold for one listing.
#[derive(Debug, Clone)]
pub struct Expected {
    pub name: String,
    pub version: Version,
    pub deed: Address,
    pub escrow: Address,
    /// The listing transaction, whose output 0 is the deed and output 1 the reserve.
    pub listed_txid: [u8; 32],
    /// The reserve's DAA score, when the API serves a reserve.
    pub reserve_daa: Option<u64>,
}

/// Every claim of one listing that its terms settle, without the node.
pub fn rebuild(l: &api::Listing, t: &Templates, r: &Registry, network: &Network) -> Result<Expected> {
    let terms = terms(l)?;
    terms.check_terms()?;
    equal("the key", &l.key, &hex::encode(&terms.key()))?;
    let registry_covenant_id = hex::encode(&r.covenant_id);
    equal("the registry covenant id", &l.registry_covenant_id, &registry_covenant_id)?;
    // Step 1 proved the network's registry or its successor, whose deeds list under v3 alone.
    ensure!(
        registry_covenant_id == network.registry_covenant_id || terms.version == Version::V3,
        "a deed of the successor registry lists under v3 alone, not {}",
        terms.version
    );
    let e = escrow::escrow(t, &terms, r)?;
    equal("the owner hash", &l.owner_hash, &hex::encode(&e.owner_hash))?;
    let escrow_address = escrow::escrow_address(&e, network.prefix);
    equal("the escrow address", &l.escrow_address, &escrow_address.to_string())?;
    let deed = escrow::deed_address(r, &terms, &e, network.prefix)?;
    equal("the deed address", &l.deed_address, &deed.to_string())?;
    let seller = escrow::owner_address(terms.seller_type, &terms.seller, network.prefix)?;
    equal("the seller address", &l.seller_address, &seller.to_string())?;
    let venue = match terms.has_venue() {
        false => None,
        true => Some(escrow::owner_address(terms.venue_type, &terms.venue, network.prefix)?.to_string()),
    };
    ensure!(l.venue_address == venue, "the API serves the venue address {:?}, but the terms give {venue:?}", l.venue_address);
    if terms.version == Version::V1 {
        let dotk = &r.dotk_venue;
        ensure!(venue.as_deref() == Some(dotk.as_str()), "the v1 listing pays the venue {venue:?}, not the dotk venue {dotk}");
    }
    equal("the reserve transaction", &l.reserve.txid, &l.listed_txid)?;
    ensure!(l.reserve.index == RESERVE_INDEX, "the API serves the reserve at output {}, not {RESERVE_INDEX}", l.reserve.index);
    let expires = l.reserve.daa_score.filter(|_| terms.window > 0).and_then(|daa| daa.checked_add(terms.window));
    ensure!(
        l.expires_daa_score == expires,
        "the API serves expiry {:?}, but the reserve and the window give {expires:?}",
        l.expires_daa_score
    );
    let listed_txid = hex::decode32(&l.listed_txid)?;
    Ok(Expected {
        name: l.name.clone(),
        version: terms.version,
        deed,
        escrow: escrow_address,
        listed_txid,
        reserve_daa: l.reserve.daa_score,
    })
}

/// The answer to a lookup of `name` is the listing of that name.
pub fn check_named(l: &api::Listing, name: &str) -> Result<()> {
    ensure!(l.name == name, "asked for {name}, the market serves the listing of {}", l.name);
    Ok(())
}

/// The served listings, rebuilt.
#[derive(Debug, Clone)]
pub struct Probe {
    pub listings: Vec<Expected>,
}

pub fn probe(served: &[api::Listing], t: &Templates, r: &Registry, network: &Network) -> Result<Probe> {
    let mut listings = Vec::new();
    let mut names = std::collections::HashSet::new();
    for l in served {
        ensure!(names.insert(l.name.as_str()), "the API serves two listings of {}", l.name);
        let version =
            Version::from_byte(l.version).map_err(|e| anyhow!("the API serves {} under version {}: {e}", l.name, l.version))?;
        let expected = rebuild(l, t, r, network).map_err(|e| e.context(format!("the {version} listing of {}", l.name)))?;
        listings.push(expected);
    }
    Ok(Probe { listings })
}

/// One UTXO in a node's answer.
#[derive(Debug, Clone)]
pub struct Utxo {
    pub address: Address,
    pub txid: [u8; 32],
    pub index: u32,
    pub amount: u64,
    pub daa_score: u64,
    pub covenant_id: Option<[u8; 32]>,
}

/// The node's UTXOs, by address.
pub type Found = HashMap<Address, Vec<Utxo>>;

pub fn by_address(utxos: impl IntoIterator<Item = Utxo>) -> Found {
    let mut found = Found::new();
    for u in utxos {
        found.entry(u.address.clone()).or_default().push(u);
    }
    found
}

impl Probe {
    /// The count of listings under each version, for example `3 v1, 1 v3`.
    pub fn versions(&self) -> String {
        let counts: Vec<String> = VERSIONS
            .iter()
            .map(|v| (v, self.listings.iter().filter(|l| l.version == *v).count()))
            .filter(|(_, n)| *n > 0)
            .map(|(v, n)| format!("{n} {v}"))
            .collect();
        counts.join(", ")
    }

    pub fn addresses(&self) -> Vec<Address> {
        self.listings.iter().flat_map(|l| [l.deed.clone(), l.escrow.clone()]).collect()
    }

    /// The listings whose deed or reserve the node does not show as served.
    ///
    /// The deed must sit at output 0 of the served listing transaction, and the reserve beside it at
    /// output 1, with the reserve of the listing's version. `expire` and the cancel that returns it
    /// take only that reserve, and while the escrow holds the deed, no entrypoint has spent it. The
    /// market serves no v3 listing without it. A v1 or v2 listing can have no reserve, and then the
    /// market serves none.
    pub fn missing(&self, found: &Found, r: &Registry) -> Vec<String> {
        let mut missing = Vec::new();
        for l in &self.listings {
            let deed = found
                .get(&l.deed)
                .and_then(|us| us.iter().find(|u| u.covenant_id == Some(r.covenant_id) && u.txid == l.listed_txid && u.index == 0));
            let reserve = found.get(&l.escrow).and_then(|us| {
                us.iter().find(|u| u.txid == l.listed_txid && u.index == RESERVE_INDEX && holds_reserve(l.version, u.amount))
            });
            let problem = match (deed, reserve, l.reserve_daa) {
                (None, ..) => "no deed in its escrow at the listing transaction",
                (Some(_), Some(_), None) => "a reserve that the market does not serve",
                (Some(_), None, None) if l.version.needs_reserve() => "no reserve, which a v3 listing needs",
                (Some(_), None, None) => continue,
                (Some(_), None, Some(_)) => "no reserve as served",
                (Some(d), Some(u), Some(daa)) if u.daa_score != daa || d.daa_score != daa => "a reserve of another age",
                _ => continue,
            };
            missing.push(format!("{} ({problem})", l.name));
        }
        missing
    }

    /// Step 4: every listing's deed sits in its escrow, and every served reserve exists.
    pub fn check_chain(&self, found: &Found, r: &Registry) -> Result<String> {
        let reserves = self.listings.iter().filter(|l| l.reserve_daa.is_some()).count();
        let missing = self.missing(found, r);
        if !missing.is_empty() {
            let shown: Vec<&str> = missing.iter().take(10).map(String::as_str).collect();
            anyhow::bail!("{} of {} listings fail on chain, for example: {}", missing.len(), self.listings.len(), shown.join(", "));
        }
        Ok(match self.listings.len() {
            0 => "no listing to look up".to_string(),
            n => format!(
                "all {n} listings hold their deed in their escrow on chain ({}), and {reserves} of them their reserve",
                self.versions()
            ),
        })
    }
}

/// Whether a UTXO of `amount` at output 1 of a listing transaction is that listing's reserve. A v1
/// or v2 `expire` reads only the outpoint, so any amount there starts the expiry clock. A v3
/// listing needs exactly its reserve.
fn holds_reserve(version: Version, amount: u64) -> bool {
    !version.needs_reserve() || amount == version.reserve()
}
