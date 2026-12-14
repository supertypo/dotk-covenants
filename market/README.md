# The dotk market escrow

This is the sale escrow of the dotk market. The market sells `.k` names of the
[dotk.name](https://dotk.name) registry on Kaspa. A verifier proves the listings that the market
serves.

`sil/dotk_listing.v3.sil` holds one listed name until a buyer pays the price, the seller cancels,
or the listing's window passes. `sil/dotk_listing.v3.json` is the source compiled. Every new
listing runs this template with its own terms in the state. [GUIDE.md](GUIDE.md) tells a venue how
to open listings, and how to buy, cancel and expire them.

The market also serves open listings of the older escrow versions 1 and 2. Their sources and
templates are `sil/dotk_listing.v1.sil`, `sil/dotk_listing.v1.json`, `sil/dotk_listing.v2.sil`
and `sil/dotk_listing.v2.json`. Each listing runs the template of its own version.

## Verify the listings

Install Rust with [rustup](https://rustup.rs), then run:

```sh
git clone https://github.com/supertypo/dotk-covenants
cd dotk-covenants/market
./verify.sh
```

The verifier builds on the registry verifier in [`../registry`](../registry), so it needs the
whole repository. It proves four facts:

1. The registry runs on its contracts, as `../registry` proves it. This gives the registry's
   covenant id and its deed template, which every escrow state names. Where the dotk API serves
   the registry that replaces it, the verifier compiles `../registry/sil/v2` with the silverscript
   fork that `Cargo.toml` pins. It makes sure that the new registry replaces the pinned one, and
   that its covenant id is the one that this repository pins for it. Its deeds list under version
   3 alone.
2. Each escrow source, of versions 1, 2 and 3, compiles to its published template. This
   repository pins the template hash of each version.
3. The terms of every listing rebuild to the escrow of its version. The terms are ones that a buy
   under that version can pass, and every address and hash that the market serves for the
   listing is the one that the terms give. A version 1 listing must pay the dotk venue: the
   address that this repository pins on mainnet, and the registry's own devfund elsewhere. A listing under an unknown version fails the proof.
4. Every listing's deed sits in its escrow on chain. Every reserve that the market serves exists
   at output 1 of the listing transaction, with the DAA score that the expiry counts from, and
   the market serves every reserve that exists. A version 3 listing must have its reserve of
   exactly 1 KAS. A version 1 or 2 listing can have none. Its `expire` reads only the outpoint,
   so any amount at output 1 is its reserve.

The escrow's hash commits to every term, so a deed that the node shows at that escrow proves the
served terms exactly. The verifier reads the listings from the dotk market API and checks each
one against a Kaspa node. You trust only the SilverScript compiler, the pinned rusty-kaspa crates
and the node.

The proof covers the listings that the market serves. It cannot show that the market serves every
listing on chain. The verifier does not read the listing transaction's payload. The escrow's hash
commits to the terms, so the deed in that escrow proves them without it. Before each step, the verifier explains the check and waits for a key press.
Its exit code is 0 for proven listings, 1 for a failed step, and 2 for a run that did not finish.

| Option | Effect |
|---|---|
| `-s <node>` | Use this Kaspa node (wRPC Borsh), for example `ws://127.0.0.1:17110`, not the public resolver |
| `--network <name>` | `mainnet`, the default, or `testnet-10` |
| `--name <name>` | Prove the listing of this one name |
| `--api <url>` | Read the registry from this API, by default `https://api.dotk.name/v1` |
| `--market <url>` | Read the listings from this API, by default `https://market-api.dotk.name/v1` |
| `-q` | Print only the name and result of each check |

`cargo test` shows that each published artifact is its source compiled. It also shows that the
state encoder writes what the compiler writes. A tampered or wrong answer from the API or the node
fails the proof.
