//! The registry that replaces a network's old registry. Its manifest names the registry that it
//! replaces, and its templates compile from `sil/v2` with the silverscript fork at the revision
//! that `Cargo.toml` pins.

use anyhow::{Context, Result, anyhow, ensure};
use kaspa_addresses::Prefix;
use kaspa_rpc_core::RpcHash;
use serde::Deserialize;
use silverscript_abi::SilAbiArtifact;
use silverscript_fork::ast::Expr;
use silverscript_fork::compiler::{CompileOptions, compile_contract};

use crate::api::{self, GenesisBinding, KIND_PENDING, Snapshot};
use crate::compile::Template;
use crate::hex;
use crate::state::{DEED_STATE_LEN, KEY_MAX, KEY_MIN, STATUS_ACTIVE, ZERO32};
use crate::verify::{self, Network, Probe, Refuted};

pub const DEED_SOURCE: &str = include_str!("../sil/v2/dotk_deed.sil");
pub const COMMIT_SOURCE: &str = include_str!("../sil/v2/dotk_commit.sil");
pub const GAP_SOURCE: &str = include_str!("../sil/v2/dotk_gap.sil");

/// The manifest version of a successor registry.
pub const MANIFEST_VERSION: u32 = 7;
const GAP_STATE_LEN: usize = 117;
const COMMIT_STATE_LEN: usize = 99;
const OWNER_PUBKEY: u8 = 0x00;

/// Each network's name and the covenant id of its successor registry, pinned once it exists, so an
/// API cannot point a proof at another covenant. The listing verifier reads this table too.
pub const SUCCESSORS: &[(&str, &str)] = &[];

pub fn pinned(network: &Network) -> Option<&'static str> {
    SUCCESSORS.iter().find(|(name, _)| *name == network.name).map(|(_, id)| *id)
}

#[derive(Debug, Clone, Deserialize)]
pub struct Params {
    pub devfund_spk: String,
    pub migration_authority_spk: String,
    pub predecessor: String,
    pub fee_1ch: u64,
    pub fee_2ch: u64,
    pub fee_3ch: u64,
    pub fee_4ch: u64,
    pub fee_5plus: u64,
    pub bond: u64,
    pub gap_value: u64,
    pub commit_stake: u64,
    pub refund_fee: u64,
    pub t_commit: u64,
    pub cutoff_daa: u64,
    pub review_daa: u64,
    pub open_daa: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub version: u32,
    pub network: String,
    pub registry_covenant_id: String,
    pub gap_abi: SilAbiArtifact,
    pub deed_abi: SilAbiArtifact,
    pub commit_abi: SilAbiArtifact,
    pub gap_template_hash: String,
    pub deed_template_hash: String,
    pub commit_template_hash: String,
    pub params: Params,
    pub genesis_binding: GenesisBinding,
}

pub struct Templates {
    pub gap: Template,
    pub deed: Template,
    pub commit: Template,
}

fn bytes32(v: &[u8; 32]) -> Expr<'static> {
    Expr::bytes(v.to_vec())
}

fn int(label: &str, v: u64) -> Result<Expr<'static>> {
    let v = i64::try_from(v).map_err(|_| anyhow!("{label} is {v}, which does not fit a script integer"))?;
    Ok(Expr::int(v))
}

fn versioned(label: &str, spk: &str) -> Result<Expr<'static>> {
    let mut v = vec![0u8, 0u8];
    v.extend(hex::decode(spk).map_err(|e| anyhow!("{label}: {e}"))?);
    Ok(Expr::dynamic_bytes(v))
}

fn compile_one(source: &'static str, ctor: &[Expr<'static>], what: &str, state_len: usize) -> Result<Template> {
    let c = compile_contract(source, ctor, CompileOptions::default()).map_err(|e| anyhow!("compiling {what}: {e}"))?;
    let t = Template { bytecode: c.bytecode.clone(), state_start: c.state_layout.start, state_len: c.state_layout.len };
    ensure!(t.state_len == state_len, "{what} state is {} bytes, expected {state_len}", t.state_len);
    Ok(t)
}

/// The commit embeds the deed's template hash, and the gap embeds both, so the deed compiles
/// first and the gap last.
pub fn compile(p: &Params) -> Result<Templates> {
    let deed_ctor = vec![
        int("bond", p.bond)?,
        Expr::byte(STATUS_ACTIVE),
        bytes32(&ZERO32),
        Expr::byte(OWNER_PUBKEY),
        bytes32(&ZERO32),
        bytes32(&ZERO32),
    ];
    let deed = compile_one(DEED_SOURCE, &deed_ctor, "DotkDeed", DEED_STATE_LEN)?;
    let commit_ctor =
        vec![int("refund_fee", p.refund_fee)?, bytes32(&deed.template_hash()), bytes32(&ZERO32), bytes32(&ZERO32), bytes32(&ZERO32)];
    let commit = compile_one(COMMIT_SOURCE, &commit_ctor, "DotkCommit", COMMIT_STATE_LEN)?;
    let gap = compile_one(GAP_SOURCE, &gap_ctor(p, &deed, &commit, &GapState::GENESIS)?, "DotkGap", GAP_STATE_LEN)?;
    Ok(Templates { gap, deed, commit })
}

fn gap_ctor(p: &Params, deed: &Template, commit: &Template, s: &GapState) -> Result<Vec<Expr<'static>>> {
    Ok(vec![
        versioned("devfund_spk", &p.devfund_spk)?,
        versioned("migration_authority_spk", &p.migration_authority_spk)?,
        bytes32(&hex::decode32(&p.predecessor)?),
        int("fee_1ch", p.fee_1ch)?,
        int("fee_2ch", p.fee_2ch)?,
        int("fee_3ch", p.fee_3ch)?,
        int("fee_4ch", p.fee_4ch)?,
        int("fee_5plus", p.fee_5plus)?,
        int("bond", p.bond)?,
        int("gap_value", p.gap_value)?,
        int("commit_stake", p.commit_stake)?,
        int("t_commit", p.t_commit)?,
        int("cutoff_daa", p.cutoff_daa)?,
        int("review_daa", p.review_daa)?,
        int("open_daa", p.open_daa)?,
        bytes32(&deed.template_hash()),
        int("deed prefix", deed.prefix().len() as u64)?,
        int("deed suffix", deed.suffix().len() as u64)?,
        bytes32(&commit.template_hash()),
        int("commit prefix", commit.prefix().len() as u64)?,
        int("commit suffix", commit.suffix().len() as u64)?,
        bytes32(&s.lo),
        bytes32(&s.hi),
        bytes32(&s.root),
        int("count", s.count)?,
        int("next", s.next)?,
    ])
}

/// The state of a gap. `root` and `count` describe the migration list, and `next` is the next leaf
/// to migrate.
#[derive(Debug, Clone, Copy)]
pub struct GapState {
    pub lo: [u8; 32],
    pub hi: [u8; 32],
    pub root: [u8; 32],
    pub count: u64,
    pub next: u64,
}

impl GapState {
    /// The whole keyspace, before any root.
    pub const GENESIS: Self = Self { lo: KEY_MIN, hi: KEY_MAX, root: ZERO32, count: 0, next: 0 };

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(GAP_STATE_LEN);
        for v in [self.lo, self.hi, self.root] {
            out.push(0x20);
            out.extend_from_slice(&v);
        }
        for v in [self.count, self.next] {
            out.push(0x08);
            out.extend_from_slice(&v.to_le_bytes());
        }
        out
    }
}

/// Whether a manifest from `/genesis` is a successor's.
pub fn is_successor(manifest: &serde_json::Value) -> bool {
    manifest.get("version").and_then(serde_json::Value::as_u64) == Some(u64::from(MANIFEST_VERSION))
}

/// The registry that an API serves.
pub enum Served {
    Old(Box<api::Manifest>),
    Successor(Box<Manifest>),
}

/// The API serves a successor registry on a network that pins none.
#[derive(Debug)]
pub struct Unpinned {
    pub network: &'static str,
    pub served: String,
}

impl std::fmt::Display for Unpinned {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "this repository pins no new registry on {} yet, so it cannot prove the registry {} that the API serves",
            self.network, self.served
        )
    }
}

impl std::error::Error for Unpinned {}

/// Chooses the registry to prove by the covenant id that the manifest names, which must be a
/// pinned one.
pub fn choose(manifest: serde_json::Value, network: &Network, pinned: Option<&str>) -> Result<Served> {
    let served = manifest.get("registryCovenantId").and_then(serde_json::Value::as_str);
    let served = served.ok_or_else(|| anyhow!("the API's manifest names no covenant id"))?.to_string();
    if served == network.registry_covenant_id {
        return Ok(Served::Old(serde_json::from_value(manifest).context("reading the manifest of the old registry")?));
    }
    if pinned == Some(served.as_str()) {
        return Ok(Served::Successor(serde_json::from_value(manifest).context("reading the manifest of the new registry")?));
    }
    if pinned.is_none() && is_successor(&manifest) {
        return Err(Unpinned { network: network.name, served }.into());
    }
    let new = pinned.map_or_else(|| "no new one".to_string(), |id| format!("the new registry {id}"));
    let old = network.registry_covenant_id;
    Err(Refuted(anyhow!("the API serves the registry {served}, but {} has the old registry {old} and {new}", network.name)).into())
}

/// Step 1: the contracts compile to the published bytecode.
pub fn check_compile(m: &Manifest, network: &Network) -> Result<(Templates, String)> {
    ensure!(m.version == MANIFEST_VERSION, "the successor manifest is version {}, not {MANIFEST_VERSION}", m.version);
    ensure!(m.network == network.name, "the successor manifest is on {}, not {}", m.network, network.name);
    let t = compile(&m.params)?;
    let mut lines = vec!["the three contracts compile to the deployed bytecode".to_string()];
    for (what, ours, abi, named) in [
        ("DotkGap", &t.gap, &m.gap_abi, &m.gap_template_hash),
        ("DotkDeed", &t.deed, &m.deed_abi, &m.deed_template_hash),
        ("DotkCommit", &t.commit, &m.commit_abi, &m.commit_template_hash),
    ] {
        let hash = verify::check_template(what, ours, abi, named)?;
        lines.push(format!("  {what:<10} template hash {hash} ({} bytes)", ours.bytecode.len()));
    }
    Ok((t, lines.join("\n")))
}

/// Step 2: the registry replaces the network's old one, and its genesis gap gives the covenant id
/// that `pinned` names.
pub fn check_genesis(m: &Manifest, t: &Templates, network: &Network, pinned: Option<&str>) -> Result<(RpcHash, String)> {
    let old = network.registry_covenant_id;
    ensure!(
        m.params.predecessor == old,
        "the successor replaces registry {}, not the {} registry {old}",
        m.params.predecessor,
        network.name
    );
    let binding = &m.genesis_binding;
    let id = verify::genesis_id(&t.gap, &GapState::GENESIS.encode(), m.params.gap_value, binding)?;
    ensure!(
        id.to_string() == m.registry_covenant_id,
        "the genesis gap gives covenant id {id}, but the manifest names {}",
        m.registry_covenant_id
    );
    let pinned = pinned.ok_or_else(|| Unpinned { network: network.name, served: id.to_string() })?;
    ensure!(id.to_string() == pinned, "the successor's covenant id is {id}, but this repository pins {pinned}");
    let detail = format!(
        "the genesis gap gives the registry's covenant id\n  covenant id {id}\n  genesis outpoint {}:{}\n  replaces    {old}",
        binding.authorizing_outpoint.transaction_id, binding.authorizing_outpoint.index
    );
    Ok((id, detail))
}

/// The addresses that a snapshot implies, once its gaps cover the keyspace and hold one complete
/// migration. The addresses commit to the migration's root and count, so the node refutes a wrong
/// one.
pub fn probe(snapshot: &Snapshot, t: &Templates, id: RpcHash, prefix: Prefix) -> Result<Probe> {
    let s = snapshot.successor.as_ref().ok_or_else(|| anyhow!("the snapshot holds no registry {id}"))?;
    ensure!(s.registry_covenant_id == id.to_string(), "the snapshot is of covenant id {}, not {id}", s.registry_covenant_id);
    if let Some(d) = s.deeds.iter().find(|d| d.kind == KIND_PENDING) {
        return Err(anyhow!("the snapshot lists the deed {} as pending, which this registry never holds", d.key));
    }
    let mut served = Vec::with_capacity(s.gaps.len());
    for g in &s.gaps {
        let (lo, hi, root) = (hex::decode32(&g.lo)?, hex::decode32(&g.hi)?, hex::decode32(&g.root)?);
        served.push(GapState { lo, hi, root, count: g.count, next: g.next });
    }
    let first = *served.first().ok_or_else(|| anyhow!("the snapshot lists no gap"))?;
    for g in &served {
        let lo = hex::encode(&g.lo);
        ensure!(g.root != ZERO32 && g.count > 0, "the gap from {lo} holds no migration root");
        ensure!(g.next == g.count, "the migration is not complete: the gap from {lo} is at leaf {} of {}", g.next, g.count);
        ensure!(
            g.root == first.root && g.count == first.count,
            "the gaps disagree: the gap from {lo} holds root {} with {} leaves, another one root {} with {}",
            hex::encode(&g.root),
            g.count,
            hex::encode(&first.root),
            first.count
        );
    }
    served.sort_unstable_by_key(|g| (g.lo, g.hi));
    let bounds: Vec<_> = served.iter().map(|g| (g.lo, g.hi)).collect();
    ensure!(bounds == verify::partition(&s.deeds)?, "the snapshot's gaps leave a hole or overlap between its keys");
    let gaps = served.iter().map(|g| verify::p2sh_address(&t.gap, &g.encode(), prefix)).collect::<Result<_>>()?;
    let probe = verify::probe_deeds(&s.deeds, gaps, &t.deed, prefix)?;
    Ok(Probe { migration: Some((first.root, first.count)), ..probe })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gap_state_is_what_the_compiler_writes() {
        let m: Manifest = serde_json::from_str(include_str!("../tests/fixtures/successor.json")).unwrap();
        let t = compile(&m.params).unwrap();
        for (count, next) in [(1, 0), (127, 126), (300, 128), (65_536, 65_536)] {
            let state = GapState { lo: [0x11; 32], hi: [0x80; 32], root: [0x33; 32], count, next };
            let ctor = gap_ctor(&m.params, &t.deed, &t.commit, &state).unwrap();
            let gap = compile_one(GAP_SOURCE, &ctor, "DotkGap", GAP_STATE_LEN).unwrap();
            assert_eq!(gap.template_hash(), t.gap.template_hash());
            assert_eq!(gap.bytecode, t.gap.materialize(&state.encode()).unwrap(), "leaf {next} of {count}");
        }
    }
}
