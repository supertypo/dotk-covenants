# The dotk.name registry

The covenant contracts of the [dotk.name](https://dotk.name) registry, which holds `.k` names on
Kaspa, and a verifier that proves that the registry runs on them.

`sil/v2/` holds the contracts of the registry:

- `dotk_gap.sil` holds the open intervals of unregistered names.
- `dotk_deed.sil` holds one registered name and its owner.
- `dotk_commit.sil` holds the stake of a registration, which takes two steps.

This registry replaces an old one, and carries its names over from a Merkle root. The gap and deed
contracts of the old registry are `sil/dotk_gap.sil` and `sil/dotk_deed.sil`. The
[developers page](https://dotk.name/developers) explains the design. The rest of the project is at
[supertypo/dotk](https://github.com/supertypo/dotk).

## Verify the registry

Install Rust with [rustup](https://rustup.rs), then run:

```sh
git clone https://github.com/supertypo/dotk-covenants
cd dotk-covenants/registry
./verify.sh
```

The verifier compiles the contracts with the registry's parameters and proves four facts:

1. The contracts compile to the deployed bytecode.
2. The pinned covenant id of the registry commits to that bytecode, and to the old registry that
   this one replaces.
3. The gaps on chain cover the whole keyspace, so the registered keys are exactly the ones that
   the dotk API lists. Every gap holds the same migration root and number of names, and no name is
   left to migrate.
4. Every deed on chain has the name and owner that the API lists.

It reads the claims from the dotk API and checks each one against a Kaspa node. You trust only the
SilverScript compiler, the pinned rusty-kaspa crates and the node. The compiler of `sil/v2/` is the
silverscript fork that `Cargo.toml` pins by revision. Before each step, the verifier explains the
check and waits for a key press.

| Exit code | Meaning |
|---|---|
| 0 | The registry is proven. |
| 1 | A step failed, or the API serves a registry that this repository does not know. |
| 2 | The run did not finish. |
| 3 | The API serves a new registry on a network for which this repository pins none yet. |

| Option | Effect |
|---|---|
| `-s <node>` | Use this Kaspa node (wRPC Borsh), for example `ws://127.0.0.1:17110`, not the public resolver |
| `--network <name>` | `mainnet`, the default, or `testnet-10` |
| `--api <url>` | Read the claims from this API, by default `https://api.dotk.name/v1`, or `https://api-tn10.dotk.name/v1` on testnet-10 |
| `--covenant-id <id>` | Prove the test registry with this covenant id, only on testnet-10 |
| `--predecessor <id>` | The covenant id of the registry that the test registry replaces, if it is not the pinned one |
| `-q` | Print only the proven registry and the name and result of each check |

The proof ties the live registry to these exact sources, so a review of `sil/v2/` is a review of
what runs on the network. `cargo test` shows that every tampered or wrong answer from the API or
the node fails the proof.

## The covenant ids

The API never chooses the registry that the verifier trusts. This repository pins the covenant id
of each network's registry in the table `SUCCESSORS` in `src/successor.rs`, which the listing
verifier in [`../market`](../market) reads too. `MAINNET` and `TESTNET_10` in `src/verify.rs` pin
the old registries.

The covenant id that the API serves selects the proof. If the API serves the old registry, the
verifier proves that registry from its own contracts, with its pending registrations. It prints
that this is the old registry, and which registry replaces it. To prove the old registry, name an
API that serves it with `--api <url>`.
