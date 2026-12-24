use std::collections::HashSet;
use std::io::{IsTerminal, Write};
use std::process::ExitCode;
use std::time::Duration;

use anyhow::{Result, anyhow, bail, ensure};
use crossterm::style::{Color, Stylize};
use dotk_registry::node::Node;
use dotk_registry::successor::{self, Served, Unpinned};
use dotk_registry::verify::{self, MAINNET, Network, Probe, Refuted, TESTNET_10};
use dotk_registry::{api, compile, hex};
use kaspa_addresses::Address;
use kaspa_rpc_core::RpcHash;

/// The registry can change between the snapshot and the lookups, which a fresh snapshot settles.
const ATTEMPTS: usize = 3;
const RETRY_DELAY: Duration = Duration::from_secs(15);

const USAGE: &str = "\
Usage: dotk-verify [-q] [-s <node>] [--network <name>] [--api <url>]
                   [--covenant-id <id> [--predecessor <id>]]

Proves that the dotk.name registry on Kaspa is produced by the contracts in sil/v2 and the
registry's parameters. If the API serves the old registry, it proves that one from sil/ and
says so.

  -s <node>           Use this one Kaspa node, for example ws://127.0.0.1:17110 (wRPC Borsh).
                      Without it, the public resolver picks a node.
  --network <name>    mainnet (the default) or testnet-10.
  --api <url>         The dotk API to read the claims from (default https://api.dotk.name/v1,
                      or https://api-tn10.dotk.name/v1 on testnet-10).
  --covenant-id <id>  Prove the test registry with this covenant id, not the pinned one. Only
                      with --network testnet-10.
  --predecessor <id>  The covenant id of the registry that the test registry replaces, if it is
                      not the pinned one.
  -q                  Print only the proven registry and each check's name and result, without
                      explanations or pauses.
  -h                  Show this help.

Exit codes: 0 proven, 1 not proven, 2 could not run (for example, no node answered), 3 this
repository does not pin the covenant id of the network's new registry yet.";

/// Neither proven nor refuted, because no covenant id is pinned.
const EXIT_UNPINNED: u8 = 3;

struct Args {
    network: Network,
    /// The covenant id of the network's new registry.
    pinned: Option<&'static str>,
    /// The covenant ids come from the command line.
    test_registry: bool,
    api: String,
    node: Option<String>,
    quiet: bool,
}

fn covenant_id_arg(flag: &str, value: Option<String>) -> Result<&'static str> {
    let id = value.ok_or_else(|| anyhow!("{flag} needs a covenant id"))?.to_lowercase();
    hex::decode32(&id).map_err(|e| anyhow!("{flag}: {e}"))?;
    Ok(id.leak())
}

fn parse_args(mut it: impl Iterator<Item = String>) -> Result<Option<Args>> {
    let mut network = MAINNET;
    let (mut api, mut node, mut quiet) = (None, None, false);
    let (mut covenant_id, mut predecessor) = (None, None);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "-s" => node = Some(it.next().ok_or_else(|| anyhow!("-s needs a node URL"))?),
            "--network" => {
                network = match it.next().as_deref() {
                    Some("mainnet") => MAINNET,
                    Some("testnet-10") => TESTNET_10,
                    other => bail!("--network takes mainnet or testnet-10, not {other:?}"),
                }
            }
            "--api" => api = Some(it.next().ok_or_else(|| anyhow!("--api needs a URL"))?.trim_end_matches('/').to_string()),
            "--covenant-id" => covenant_id = Some(covenant_id_arg("--covenant-id", it.next())?),
            "--predecessor" => predecessor = Some(covenant_id_arg("--predecessor", it.next())?),
            "-q" => quiet = true,
            "-h" | "--help" => return Ok(None),
            other => bail!("unknown argument {other}\n\n{USAGE}"),
        }
    }
    let test_registry = covenant_id.is_some();
    ensure!(!test_registry || network.name == TESTNET_10.name, "--covenant-id needs --network testnet-10");
    ensure!(predecessor.is_none() || test_registry, "--predecessor needs --covenant-id");
    let api = api.unwrap_or_else(|| {
        if network.name == TESTNET_10.name { "https://api-tn10.dotk.name/v1" } else { "https://api.dotk.name/v1" }.to_string()
    });
    let pinned = covenant_id.or_else(|| successor::pinned(&network));
    if let Some(old) = predecessor {
        network.registry_covenant_id = old;
    }
    Ok(Some(Args { network, pinned, test_registry, api, node, quiet }))
}

struct Step {
    number: usize,
    name: &'static str,
    /// For the new registry and for the old one.
    explanations: [&'static str; 2],
}

const STEPS: [Step; 4] = [
    Step {
        number: 1,
        name: "The contracts compile to the deployed bytecode",
        explanations: [
            "\
The verifier compiles sil/v2/dotk_gap.sil, sil/v2/dotk_deed.sil and sil/v2/dotk_commit.sil
with the silverscript fork that Cargo.toml pins by revision. The registry's parameters are
built into the bytecode, exactly as the deployment did it: the fees, the bond, the gap value,
the commit stake, the delays, the migration schedule and authority, the covenant id of the
old registry and the devfund script.

It then compares the result byte for byte with the bytecode and template hashes
that the API publishes for the deployment. The parameters come from the API, but
they are not trusted: wrong parameters give different bytecode. If the API also
published bytecode to match them, the covenant id of step 2 would not match.",
            "\
The verifier compiles sil/dotk_gap.sil and sil/dotk_deed.sil with silverscript v1.0.2,
with the registry's parameters (fees, bond, deposit, gap value, eviction time and
the devfund script) built into the bytecode, exactly as the deployment did.

It then compares the result byte for byte with the bytecode and template hashes
that the API publishes for the deployment. The parameters come from the API, but
they are not trusted: wrong parameters give different bytecode. If the API also
published bytecode to match them, the covenant id of step 2 would not match.",
        ],
    },
    Step {
        number: 2,
        name: "The covenant id commits to this bytecode",
        explanations: [
            "\
Every registry UTXO carries one covenant id (KIP-20). Kaspa consensus computes it
once, at genesis, as a hash of the funding outpoint and of the genesis output: its
value and its script. The genesis output was one gap that covers the whole keyspace and
holds no migration root yet.

The verifier rebuilds that gap's script from the bytecode of step 1 and computes the
covenant id offline. It then makes sure that the id equals the registry's id, which this
repository pins, so no API can point the proof at another covenant. A UTXO with this
id can only exist if it descends from that exact genesis gap, through spends that the
contracts allowed. The bytecode names the registry that this one replaces, so the id commits
to it too. The verifier makes sure that it is the old registry that this repository pins.",
            "\
Every registry UTXO carries one covenant id (KIP-20). Kaspa consensus computes it
once, at genesis, as a hash of the funding outpoint and of the genesis output: its
value and its script. The genesis output was one gap that covers the whole keyspace.

The verifier rebuilds that gap's script from the bytecode of step 1 and computes the
covenant id offline. It then makes sure that the id equals the old registry's id,
which this repository pins, so no API can point the proof at another covenant. A
UTXO with this id can only exist if it descends from that exact genesis gap, through
spends that the contracts allowed.",
        ],
    },
    Step {
        number: 3,
        name: "The gaps on chain partition the whole keyspace",
        explanations: [
            "\
Each name occupies one key, blake3(name). The registry is a set of gaps (open
intervals of free keys) and deeds (one per registered key). The contracts keep this
invariant: every key is inside exactly one gap or is exactly one deed's key.

Every gap also holds the root of the migration list, the number of its names and the
position of the next name to migrate. The verifier reads the gaps and the registered keys
from the API snapshot. It makes sure that the gaps run from each key to the next, from the
lowest to the highest possible key, that they all hold one root and one number, and that no
name is left to migrate. It computes each gap's address from the bytecode and that state,
and asks the Kaspa node whether that address holds a UTXO with the registry's covenant id.
If every gap exists, the registered keys are exactly the snapshot's keys. A key that the API
left out, or added, or a wrong root or number, gives a gap that does not exist on chain.",
            "\
Each name occupies one key, blake3(name). The registry is a set of gaps (open
intervals of free keys) and deeds (one per registered key). The contracts keep this
invariant: every key is inside exactly one gap or is exactly one deed's key.

The verifier reads the list of registered keys from the API snapshot and derives the
gap between each pair of neighbors, from the lowest to the highest possible key. It
computes each gap's address from the bytecode and asks the Kaspa node whether that
address holds a UTXO with the registry's covenant id. If every gap exists, the gaps
cover the keyspace end to end, so the registered keys are exactly the snapshot's keys.
A key that the API left out, or added, leaves a gap that does not exist on chain.",
        ],
    },
    Step {
        number: 4,
        name: "Every deed on chain matches its owner",
        explanations: [
            "\
For each registered name, the snapshot claims a state: the name and its owner. The
verifier makes sure that blake3(name) gives the deed's key, builds the deed's state,
computes its address from the bytecode, and asks the node whether that address holds a
UTXO with the registry's covenant id.

A wrong owner or a wrong name gives an address with no UTXO, so this proves who owns
each name. A deed that the API lists without an owner has no state to rebuild, so it
fails this step.",
            "\
For each registered name, the snapshot claims a state: the name and its owner, or
the claim of a pending registration. The verifier makes sure that blake3(name) gives
the deed's key, builds the deed's state, computes its address from the bytecode, and
asks the node whether that address holds a UTXO with the registry's covenant id.

A wrong owner or a wrong name gives an address with no UTXO, so this proves who owns
each name. A pending deed has not revealed its name yet, so for it this proves the key
and the claim. A deed that the API lists without an owner has no state to rebuild, so it
fails this step.",
        ],
    },
];

/// Waits for one key press. Without a terminal nobody can press one, so it returns at once.
fn wait_for_key() {
    use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
    use crossterm::terminal;

    if !std::io::stdin().is_terminal() {
        return;
    }
    print!("Press any key to continue ");
    let _ = std::io::stdout().flush();
    let key = terminal::enable_raw_mode().and_then(|()| {
        loop {
            if let Event::Key(key) = event::read()?
                && key.kind == KeyEventKind::Press
            {
                break Ok(key);
            }
        }
    });
    let _ = terminal::disable_raw_mode();
    println!();
    // Raw mode delivers Ctrl+C as a key, so it stops the run here.
    if let Ok(key) = key
        && key.code == KeyCode::Char('c')
        && key.modifiers.contains(KeyModifiers::CONTROL)
    {
        std::process::exit(130);
    }
}

/// Colors only on a terminal, and never when NO_COLOR is set, so a log or a pipe stays plain text.
fn colors_on(terminal: bool) -> bool {
    terminal && std::env::var_os("NO_COLOR").is_none_or(|v| v.is_empty())
}

fn paint(on: bool, color: Color, text: &str) -> String {
    if on { text.with(color).to_string() } else { text.to_string() }
}

struct Ui {
    quiet: bool,
    color: bool,
    /// Which of a step's explanations to print.
    old: bool,
}

impl Ui {
    fn announce(&self, step: &Step) {
        if self.quiet {
            print!("[{}/4] {} ... ", step.number, step.name);
            let _ = std::io::stdout().flush();
            return;
        }
        println!("\n=== Step {} of 4: {} ===\n", step.number, step.name);
        println!("{}\n", step.explanations[usize::from(self.old)]);
        wait_for_key();
        println!("Running...");
    }

    fn pass(&self, detail: &str) {
        if self.quiet {
            println!("{}", paint(self.color, Color::Green, "ok"));
        } else {
            println!("{} {detail}", paint(self.color, Color::Green, "PASS:"));
        }
    }

    /// A failed proof: the answer is wrong, not the run.
    fn fail(&self, e: &anyhow::Error) {
        if self.quiet {
            println!("{}", paint(self.color, Color::Red, &format!("FAIL\n  {e:#}")));
        } else {
            println!("{}", paint(self.color, Color::Red, &format!("FAIL: {e:#}")));
        }
    }

    /// A transient problem that the verifier works around, such as a retry or a new node.
    fn warn(&self, text: &str) {
        if !self.quiet {
            println!("{}", paint(self.color, Color::Yellow, text));
        }
    }

    fn skip(&self, step: &Step) {
        if self.quiet {
            println!("[{}/4] {} ... skipped", step.number, step.name);
        } else {
            println!("\n=== Step {} of 4: {} ===\n\nSkipped, because step {} failed.", step.number, step.name, step.number - 1);
        }
    }

    fn info(&self, text: &str) {
        if !self.quiet {
            println!("{text}");
        }
    }
}

struct OnChain {
    probe: Probe,
    gaps_found: HashSet<Address>,
    deeds_found: Option<HashSet<Address>>,
}

impl OnChain {
    fn missing(&self) -> usize {
        self.probe.missing_gaps(&self.gaps_found) + self.deeds_found.as_ref().map_or(0, |f| self.probe.missing_deeds(f).len())
    }

    fn check_gaps(&self) -> Result<String> {
        self.probe.check_gaps(&self.gaps_found)
    }

    fn check_deeds(&self) -> Result<String> {
        self.check_gaps().map_err(|e| e.context("the snapshot that step 4 read"))?;
        self.probe.check_deeds(self.deeds_found.as_ref().ok_or_else(|| anyhow!("the deeds were not looked up"))?)
    }
}

enum Templates {
    Old(compile::Templates),
    Successor(successor::Templates),
}

/// Step 1.
fn check_compile(served: &Served, network: &Network) -> Result<(Templates, String)> {
    Ok(match served {
        Served::Old(m) => verify::check_compile(m, network).map(|(t, detail)| (Templates::Old(t), detail))?,
        Served::Successor(m) => successor::check_compile(m, network).map(|(t, detail)| (Templates::Successor(t), detail))?,
    })
}

/// Step 2.
fn check_genesis(served: &Served, t: &Templates, args: &Args) -> Result<(RpcHash, String)> {
    match (served, t) {
        (Served::Old(m), Templates::Old(t)) => verify::check_genesis(m, t, &args.network),
        (Served::Successor(m), Templates::Successor(t)) => successor::check_genesis(m, t, &args.network, args.pinned),
        _ => unreachable!("step 1 compiled the templates of the served registry"),
    }
}

struct Chain<'a> {
    ui: &'a Ui,
    http: &'a reqwest::Client,
    args: &'a Args,
    templates: &'a Templates,
    id: RpcHash,
}

impl Chain<'_> {
    /// A fresh snapshot, with its gaps looked up, and its deeds too if `deeds` is set.
    async fn read(&self, node: &Node, deeds: bool) -> Result<OnChain> {
        let snapshot = api::snapshot(self.http, &self.args.api).await?;
        let prefix = self.args.network.prefix;
        let probe = match self.templates {
            Templates::Old(t) => verify::probe(&snapshot, t, self.id, prefix),
            Templates::Successor(t) => successor::probe(&snapshot, t, self.id, prefix),
        }
        .map_err(|e| anyhow::Error::new(Refuted(e)))?;
        let gaps_found = node.holding(&probe.gaps, self.id).await?;
        let deeds_found = if deeds {
            let addresses: Vec<Address> = probe.deeds.iter().map(|(_, a)| a.clone()).collect();
            Some(node.holding(&addresses, self.id).await?)
        } else {
            None
        };
        Ok(OnChain { probe, gaps_found, deeds_found })
    }

    async fn read_settled(&self, node: &Node, deeds: bool) -> Result<OnChain> {
        for attempt in 1..=ATTEMPTS {
            let current = self.read(node, deeds).await?;
            if current.missing() == 0 || attempt == ATTEMPTS {
                return Ok(current);
            }
            self.ui.warn(&format!(
                "{} UTXOs not found. A registration since the snapshot also causes this, so the verifier \
                 gets a fresh snapshot in {} s (retry {attempt} of {}).",
                current.missing(),
                RETRY_DELAY.as_secs(),
                ATTEMPTS - 1
            ));
            tokio::time::sleep(RETRY_DELAY).await;
        }
        unreachable!("the last attempt returns")
    }
}

/// The node again, or a replacement if it stopped answering during a pause.
async fn reconnected(ui: &Ui, node: Node) -> Result<Node> {
    let before = node.url.clone();
    let node = node.alive().await?;
    if node.url != before {
        ui.warn(&format!("The node stopped answering. Kaspa node: {} (kaspad {})", node.url, node.version));
    }
    Ok(node)
}

/// The registry that a run proves.
struct Subject {
    registry: String,
    /// What a proof of this registry does not say.
    caution: Option<String>,
}

fn subject(old: bool, args: &Args) -> Subject {
    let network = args.network.name;
    if old {
        let new = match args.pinned {
            Some(id) => format!("The registry {id} replaces it."),
            None => format!("This repository pins no new registry on {network} yet."),
        };
        return Subject {
            registry: format!("the old dotk.name registry on {network}, covenant id {}", args.network.registry_covenant_id),
            caution: Some(format!("This is the old registry, not the one of sil/v2. {new}")),
        };
    }
    let caution = "This is a test registry. Its covenant id comes from the command line, not from this repository.";
    Subject {
        registry: format!("the dotk.name registry on {network}, covenant id {}", args.pinned.unwrap_or_default()),
        caution: args.test_registry.then(|| caution.to_string()),
    }
}

/// The proven registry, or `None` for a failed proof.
async fn run(args: &Args) -> Result<Option<Subject>> {
    let mut ui = Ui { quiet: args.quiet, color: colors_on(std::io::stdout().is_terminal()), old: false };
    let http = reqwest::Client::builder().timeout(Duration::from_secs(120)).build()?;

    ui.info(&format!("dotk.name registry verifier: proves that the dotk.name registry on Kaspa {} is produced", args.network.name));
    ui.info("by the contracts of this repository and the registry's parameters.\n");
    ui.info(&format!("Reading the deployment manifest from {}/genesis", args.api));
    let served = successor::choose(api::genesis(&http, &args.api).await?, &args.network, args.pinned)?;
    ui.old = matches!(served, Served::Old(_));
    let subject = subject(ui.old, args);
    println!("Registry: {}", subject.registry);
    if let Some(caution) = &subject.caution {
        println!("{}", paint(ui.color, Color::Yellow, caution));
    }
    if args.node.is_none() {
        let warning = "No node specified. A public node is used. It can be slow or unstable. See README.md";
        eprintln!("{}", paint(colors_on(std::io::stderr().is_terminal()), Color::Yellow, warning));
    }
    let mut node = Node::connect(args.node.as_deref(), &args.network).await?;
    ui.info(&format!("Kaspa node: {} (kaspad {})", node.url, node.version));

    ui.announce(&STEPS[0]);
    let t = match check_compile(&served, &args.network) {
        Ok((t, detail)) => {
            ui.pass(&detail);
            t
        }
        Err(e) => {
            ui.fail(&e);
            return Ok(None);
        }
    };

    ui.announce(&STEPS[1]);
    let id = match check_genesis(&served, &t, args) {
        Ok((id, detail)) => {
            ui.pass(&detail);
            id
        }
        Err(e) => {
            ui.fail(&e);
            return Ok(None);
        }
    };

    let chain = Chain { ui: &ui, http: &http, args, templates: &t, id };

    // Steps 3 and 4 each read their own snapshot, so a long pause at a prompt changes nothing.
    ui.announce(&STEPS[2]);
    node = reconnected(&ui, node).await?;
    let gaps = match chain.read_settled(&node, false).await {
        Ok(gaps) => gaps,
        Err(e) if e.is::<Refuted>() => {
            ui.fail(&e);
            ui.skip(&STEPS[3]);
            node.disconnect().await;
            return Ok(None);
        }
        Err(e) => return Err(e),
    };
    let structure = gaps.check_gaps();
    match &structure {
        Ok(detail) => ui.pass(detail),
        Err(e) => ui.fail(e),
    }

    // Owners mean nothing without a proven key set.
    if structure.is_err() {
        ui.skip(&STEPS[3]);
        node.disconnect().await;
        return Ok(None);
    }

    ui.announce(&STEPS[3]);
    node = reconnected(&ui, node).await?;
    let deeds = match chain.read_settled(&node, true).await {
        Ok(settled) => settled.check_deeds(),
        Err(e) if e.is::<Refuted>() => Err(e),
        Err(e) => return Err(e),
    };
    match &deeds {
        Ok(detail) => ui.pass(detail),
        Err(e) => ui.fail(e),
    }
    node.disconnect().await;
    Ok(deeds.is_ok().then_some(subject))
}

#[tokio::main]
async fn main() -> ExitCode {
    let args = match parse_args(std::env::args().skip(1)) {
        Ok(Some(args)) => args,
        Ok(None) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Err(e) => {
            eprintln!("{e:#}");
            return ExitCode::from(2);
        }
    };
    let quiet = args.quiet;
    let color = colors_on(std::io::stdout().is_terminal());
    let not_proven = |why: &str| println!("\n{}", paint(color, Color::Red, &format!("RESULT: NOT PROVEN: {why}")));
    match run(&args).await {
        Ok(Some(Subject { registry, caution })) => {
            if !quiet {
                let result = format!("RESULT: PROVEN. These contracts and parameters produce {registry}.");
                println!("\n{}", paint(color, Color::Green, &result));
                if let Some(caution) = caution {
                    println!("{}", paint(color, Color::Yellow, &caution));
                }
            }
            ExitCode::SUCCESS
        }
        Ok(None) => {
            if !quiet {
                not_proven("see the failed step above.");
            }
            ExitCode::FAILURE
        }
        Err(e) if e.is::<Refuted>() => {
            not_proven(&format!("{e:#}."));
            ExitCode::FAILURE
        }
        Err(e) if e.is::<Unpinned>() => {
            not_proven(&format!("{e:#}."));
            ExitCode::from(EXIT_UNPINNED)
        }
        Err(e) => {
            // In -q mode, a step's name waits for its result on the current line.
            println!();
            eprintln!("{}", paint(colors_on(std::io::stderr().is_terminal()), Color::Yellow, &format!("error: {e:#}")));
            ExitCode::from(2)
        }
    }
}
