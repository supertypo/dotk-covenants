//! The registry that replaces a network's registry. Its manifest names the registry that it
//! replaces, and its templates compile from `../registry/sil/v2` with the silverscript fork at the
//! revision that `Cargo.toml` pins.

use anyhow::{Result, anyhow, ensure};
use dotk_registry::api::GenesisBinding;
use dotk_registry::compile::Template;
use dotk_registry::hex;
use dotk_registry::state::{DEED_STATE_LEN, KEY_MAX, KEY_MIN, STATUS_ACTIVE, ZERO32};
use dotk_registry::verify::Network;
use kaspa_consensus_core::hashing::covenant_id::covenant_id;
use kaspa_consensus_core::tx::{ScriptPublicKey, TransactionOutpoint, TransactionOutput};
use kaspa_rpc_core::RpcHash;
use serde::Deserialize;
use silverscript_fork::ast::Expr;
use silverscript_fork::compiler::{CompileOptions, compile_contract};

use crate::escrow::{self, Registry};

pub const DEED_SOURCE: &str = include_str!("../../registry/sil/v2/dotk_deed.sil");
pub const COMMIT_SOURCE: &str = include_str!("../../registry/sil/v2/dotk_commit.sil");
pub const GAP_SOURCE: &str = include_str!("../../registry/sil/v2/dotk_gap.sil");

/// The manifest version of a successor registry.
pub const MANIFEST_VERSION: u32 = 7;
const GAP_STATE_LEN: usize = 117;
const COMMIT_STATE_LEN: usize = 99;
const OWNER_PUBKEY: u8 = 0x00;

/// The successor registry's covenant id of each network, pinned once it exists, so an API cannot
/// point the proof at another covenant.
const SUCCESSORS: [(&str, &str); 0] = [];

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
    let gap_ctor = vec![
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
        bytes32(&KEY_MIN),
        bytes32(&KEY_MAX),
        bytes32(&ZERO32),
        Expr::int(0),
        Expr::int(0),
    ];
    let gap = compile_one(GAP_SOURCE, &gap_ctor, "DotkGap", GAP_STATE_LEN)?;
    Ok(Templates { gap, deed, commit })
}

/// The genesis gap: the whole keyspace, before any root.
pub fn genesis_gap_state() -> Vec<u8> {
    let mut out = Vec::with_capacity(GAP_STATE_LEN);
    for v in [KEY_MIN, KEY_MAX, ZERO32] {
        out.push(0x20);
        out.extend_from_slice(&v);
    }
    for _ in 0..2 {
        out.push(0x08);
        out.extend_from_slice(&0u64.to_le_bytes());
    }
    out
}

/// Whether a manifest from `/genesis` is a successor's.
pub fn is_successor(manifest: &serde_json::Value) -> bool {
    manifest.get("version").and_then(serde_json::Value::as_u64) == Some(u64::from(MANIFEST_VERSION))
}

/// Step 1 for a successor: it replaces the network's pinned registry, its templates compile to the
/// hashes that its manifest names, its genesis gap gives its covenant id, and that id is the one
/// that `pinned` names.
pub fn check(m: &Manifest, network: &Network, pinned: Option<&str>) -> Result<(Registry, String)> {
    ensure!(m.version == MANIFEST_VERSION, "the successor manifest is version {}, not {MANIFEST_VERSION}", m.version);
    ensure!(m.network == network.name, "the successor manifest is on {}, not {}", m.network, network.name);
    ensure!(
        m.params.predecessor == network.registry_covenant_id,
        "the successor replaces registry {}, not the {} registry {}",
        m.params.predecessor,
        network.name,
        network.registry_covenant_id
    );
    let t = compile(&m.params)?;
    for (what, ours, theirs) in [
        ("DotkDeed", &t.deed, &m.deed_template_hash),
        ("DotkCommit", &t.commit, &m.commit_template_hash),
        ("DotkGap", &t.gap, &m.gap_template_hash),
    ] {
        let hash = hex::encode(&ours.template_hash());
        ensure!(hash == *theirs, "{what} compiles to template hash {hash}, but the manifest names {theirs}");
    }
    let binding = &m.genesis_binding;
    let outpoint = TransactionOutpoint::new(
        RpcHash::from_bytes(hex::decode32(&binding.authorizing_outpoint.transaction_id)?),
        binding.authorizing_outpoint.index,
    );
    let spk = t.gap.p2sh_spk(&genesis_gap_state())?;
    let output = TransactionOutput::new(m.params.gap_value, ScriptPublicKey::from_vec(0, spk));
    let id = covenant_id(outpoint, [(binding.output_index, &output)].into_iter());
    ensure!(
        id.to_string() == m.registry_covenant_id,
        "the genesis gap gives covenant id {id}, but the manifest names {}",
        m.registry_covenant_id
    );
    let pinned = pinned.ok_or_else(|| anyhow!("this repository pins no successor of the {} registry yet", network.name))?;
    ensure!(id.to_string() == pinned, "the successor's covenant id is {id}, but this repository pins {pinned}");
    let dotk_venue = escrow::dotk_venue(network.name, &m.params.devfund_spk, network.prefix)?;
    let detail = format!(
        "the {} successor registry runs on its contracts and replaces {}\n  covenant id {id}\n  DotkDeed template hash {}",
        network.name, network.registry_covenant_id, m.deed_template_hash
    );
    Ok((Registry { covenant_id: id.as_bytes(), deed: t.deed, dotk_venue }, detail))
}
