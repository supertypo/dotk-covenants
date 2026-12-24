//! The registry that replaces a network's old registry, as a listing names it.

use anyhow::Result;
pub use dotk_registry::successor::{Manifest, is_successor, pinned};
use dotk_registry::successor::{check_compile, check_genesis};
use dotk_registry::verify::Network;

use crate::escrow::{self, Registry};

/// Step 1 for a successor: the registry verifier proves its contracts and its covenant id.
pub fn check(m: &Manifest, network: &Network, pinned: Option<&str>) -> Result<(Registry, String)> {
    let (t, _) = check_compile(m, network)?;
    let (id, _) = check_genesis(m, &t, network, pinned)?;
    let dotk_venue = escrow::dotk_venue(network.name, &m.params.devfund_spk, network.prefix)?;
    let detail = format!(
        "the {} registry runs on its contracts and replaces {}\n  covenant id {id}\n  DotkDeed template hash {}",
        network.name, network.registry_covenant_id, m.deed_template_hash
    );
    Ok((Registry { covenant_id: id.as_bytes(), deed: t.deed, dotk_venue }, detail))
}
