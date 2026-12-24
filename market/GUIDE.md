# Listing .k names on the dotk market

This guide tells a partner venue how to open listings of `.k` names that the dotk market finds,
serves and sells. A venue is a party that receives a share of the fee of a sale. The escrow is in
`sil/`:

- `sil/dotk_listing.v3.sil`, the source of the sale escrow.
- `sil/dotk_listing.v3.json`, the compiled escrow, with the template hash
  `9ffee3e1383d51b5756abc515001b457e880a06b52c46f14c4a4a7fdeb8631b6`.

Open every listing under this version 3 escrow. The older versions 1 and 2 list no deed of the
current registry. [Older listings](#older-listings) describes them.

The dotk registry moved to a new registry with a covenant id of its own, and every name moved with
it. This guide calls it the current registry, and the one before it the old registry. A listing
must name the current registry. If the escrow state of a listing holds the old covenant id or the
old deed hash, no entrypoint can move the deed again, and the name is lost for good.

The registry covenants are in [`../registry`](../registry), and
[supertypo/dotk-core](https://github.com/supertypo/dotk-core) builds their transactions. The
escrow compiles with silverscript v1.0.2, and its signature scripts encode with
`silverscript-abi` at the same tag. The deed of the current registry is in
`../registry/sil/v2`, and it compiles with the silverscript fork that `Cargo.toml` pins.

## How a listing works

A listing is a registry `transfer` of the seller's deed to a P2SH owner. The P2SH hash is the
blake2b-256 hash of one escrow script, which holds the terms of that one listing. The escrow has
three entrypoints:

- `buy`: anyone pays the price, and the name goes to the buyer.
- `cancel`: the seller approves, and the name goes back to the seller.
- `expire`: after the window, anyone returns the name to the seller.

The escrow pins every value in its state, so no party can change a term after the listing.

A sale has two venues. The listing venue opens the listing and keeps the listing share of the
fee. The trade venue builds the buy transaction and takes the rest of the fee, the trade share. One
venue can be both.

## Before you start

1. Send your venue address to dotk. The dotk market accepts a listing of any venue, but the
   dotk web app shows a known venue under its name, as `dotk/<your name>`.
2. Make sure that your venue address is a schnorr address, an ECDSA address or a P2SH address.
   The key of a schnorr or ECDSA address must be a point on the curve, or nobody can spend the
   listing share, and the dotk market refuses the listing.

## The terms

| Term | Rule |
|---|---|
| Price | What the buyer pays, in sompi. From 1 KAS (`100000000`) to 80,000,000 KAS. The dotk market serves no listing above that ceiling. |
| Fee | The whole fee, in sompi, out of the price. From 0 to the price divided by 10, rounded down. |
| Listing share | The listing venue's part of the fee, in sompi. From 0 to the fee. |
| Window | The DAA score age after which anyone can run `expire`. `0` means that the listing never expires. At most `4294967295`. |
| Listing venue | Your scheme byte and your 32-byte key or script hash. If the listing share is 0, both are zero. |
| Seller | The deed's owner before the listing, with scheme `0x00`, `0x85`, `0x86` or `0x03`. |

The trade share is the fee less the listing share. Each share must be 0 or at least 0.2 KAS
(`20000000`). A smaller output does not clear the network's storage-mass floor.

At a buy, the seller receives the price less the fee, and the 1 KAS reserve. The buyer pays the
price and the network fee only.

The script refuses a buy whose terms are outside these bounds. The seller can still cancel such a
listing, but nobody can buy it, and the dotk market does not show it.

## The shares

A fee of 0 is valid, and the listing then pays no venue. Otherwise, the fee splits as follows:

| Listing share | Trade share | Who is paid |
|---|---|---|
| 0 | the whole fee | Only the trade venue. The listing has no listing venue. |
| the whole fee | 0 | Only the listing venue. |
| from 0.2 KAS to the fee less 0.2 KAS | the rest | Both venues. |

If the listing share is 0, the listing names no venue. Write the venue scheme as `0x00` and the
venue key as 32 zero bytes, in the state and in the payload. The script refuses a buy of such a
listing whose venue fields are not zero, and the dotk market refuses it too. If the listing share
is above 0, the venue key must not be zero.

## Parties and scheme bytes

The seller, the buyer and the listing venue are each a scheme byte and 32 bytes. The deed stores
its owner in the same two fields, so the seller is the deed's owner type and owner key, unchanged.
Take a venue's or a buyer's two values from a Kaspa address:

| Address version | Address payload | Scheme byte | 32 bytes |
|---|---|---|---|
| `0` (schnorr) | The 32-byte x-only public key | `0x00` | The payload |
| `1` (ECDSA) | The 33-byte compressed public key, `02` or `03` and then x | `0x86` for `02` (even y), `0x85` for `03` (odd y) | The 32 bytes of x |
| `8` (P2SH) | The 32-byte script hash | `0x03` | The payload |

Use no other scheme byte. The dotk market refuses a listing under any other scheme byte. If the
seller scheme is any other byte, every entrypoint fails, and the name stays in the escrow for
good. Only the seller's own listing transaction can write such a byte.

## Build the escrow script

The compiled escrow is in `sil/dotk_listing.v3.json`, under `contracts.DotkListing.compiled`.
`bytecode` is the template script as a list of 2877 byte values. `state_span` says where the
state sits: 260 bytes from offset 1. A listing's escrow script has three parts:

1. Byte 0 of the template.
2. The 260 bytes of the listing's state.
3. Bytes 261 to 2876 of the template.

The script is always 2877 bytes long.

The state is these 14 fields in this order, each one as a data push. An integer is unsigned,
8 bytes, little-endian.

| # | Field | Value | Push |
|---|---|---|---|
| 1 | Seller scheme | The deed's owner type, `0x00`, `0x85`, `0x86` or `0x03` | `0x01` and 1 byte |
| 2 | Seller | The deed's owner key or script hash | `0x20` and 32 bytes |
| 3 | Name key | `blake3(name)`, the 32-byte BLAKE3 hash of the name's bytes | `0x20` and 32 bytes |
| 4 | Price | The price in sompi | `0x08` and the integer |
| 5 | Window | The window in DAA score, or `0` for never | `0x08` and the integer |
| 6 | Venue scheme | Your scheme byte. For a listing share of 0, `0x00` | `0x01` and 1 byte |
| 7 | Venue | Your key or script hash. For a listing share of 0, 32 zero bytes | `0x20` and 32 bytes |
| 8 | Fee | The whole fee in sompi | `0x08` and the integer |
| 9 | Listing share | Your part of the fee in sompi | `0x08` and the integer |
| 10 | Registry covenant id | From the table below | `0x20` and 32 bytes |
| 11 | Deed template hash | From the table below | `0x20` and 32 bytes |
| 12 | Deed prefix length | From the table below | `0x08` and the integer |
| 13 | Deed suffix length | From the table below | `0x08` and the integer |
| 14 | Salt | The deed outpoint that the listing transaction spends | `0x24` and 36 bytes |

The name is the bare lowercase name, without `.k`, as the deed holds it. The salt is 36 bytes. The
first 32 are the outpoint's transaction id, in the order that its hex shows them. Do not reverse
them. The last 4 are the outpoint's index, little-endian. Take the index from the deed's UTXO. It is
1 for a deed that the move to the current registry made, until the first transfer of the name, and
0 after every transfer and registration. With a wrong index, the dotk market never shows the
listing. Because of the salt, no two listings share an escrow.

Fields 10 to 13 depend on the network. The deed prefix and suffix lengths are the byte lengths of
the deed template before and after its state.

| Field | Mainnet | Testnet-10 |
|---|---|---|
| Registry covenant id | `registryCovenantId` of `https://api.dotk.name/v1/genesis` | `registryCovenantId` of `https://api-tn10.dotk.name/v1/genesis` |
| Deed template hash | `c6a9ffa01fca4aa45163f538375db3b8de935d013259faba75335cf87106c398` | The same |
| Deed prefix length | 1 | 1 |
| Deed suffix length | 753 | 753 |

The deed template depends on BOND alone, which is 0.5 KAS. The covenant id of the old mainnet
registry is `ee2128c03dfac7f6d74734bb3c879bd999434c47a55945b8a6daae2a1e4a21de`. Never write it in a
new listing.

The escrow's owner hash is `blake2b-256(script)`, unkeyed, over the whole 2877-byte script. Its
script public key is `OP_BLAKE2B <hash> OP_EQUAL` (`aa 20 <hash> 87`), and its address is the
P2SH address of that hash.

### Example

This listing tests an encoder. It names the old mainnet registry, so fields 10 to 13 are not the
ones of a new listing. It is the one in the test `a_fixed_listing_keeps_its_escrow` in
`tests/escrow.rs`:

| Term | Value |
|---|---|
| Name | `alice` |
| Seller | `0x00`, `62c0a046dacce86ddd0343c6d3c7c79c2208ba0d9c9cf24a6d046d21d21f90f7` |
| Price | 25 KAS (`2500000000`) |
| Window | `864000` |
| Venue | `0x86`, `989c0b76cb563971fdc9bef31ec06c3560f3249d6ee9e5d83c57625596e05f6f` |
| Fee | 0.5 KAS (`50000000`) |
| Listing share | 0.25 KAS (`25000000`), so the trade share is also 0.25 KAS |
| Salt | Transaction id `77` repeated 32 times, index 0 |

Its name key is `71b278f3dc434447fc620500e47b6a80b0cb0df76a1051119fe19ed4953242df`, and its
state is these 260 bytes, one field per line:

```
0100
2062c0a046dacce86ddd0343c6d3c7c79c2208ba0d9c9cf24a6d046d21d21f90f7
2071b278f3dc434447fc620500e47b6a80b0cb0df76a1051119fe19ed4953242df
0800f9029500000000
08002f0d0000000000
0186
20989c0b76cb563971fdc9bef31ec06c3560f3249d6ee9e5d83c57625596e05f6f
0880f0fa0200000000
0840787d0100000000
20ee2128c03dfac7f6d74734bb3c879bd999434c47a55945b8a6daae2a1e4a21de
20238a8d0a5af1ea136d50dd49973487929b8e713a84f1bd1650e97776b9a3f5a0
080100000000000000
082c0c000000000000
24777777777777777777777777777777777777777777777777777777777777777700000000
```

The owner hash is `5974e9fb3c0d5dffde1360b4e7af1a7b243a1823c148caaedd50524c3322ba50`. The escrow
address is `kaspa:ppvhf60m8sx4ml77zdstfea0rfajgwscy0q53j4wm4g9ynpny2a9q8kgw2t8p`, and the deed
address after the listing is `kaspa:pr5anpmj52vfefsayzeztz7r6l8t02h3qcj44s23js7yrt6nq39qxp3hqzhaq`.
The seller's address is `kaspa:qp3vpgzxmtxwsmwaqdpud578c7wzyz96pkwfeuj2d5zx6gwjr7g0wuuvw5fnu`,
and the venue's address is `kaspa:qypf38qtwm94vwt3lhymauc7cpkr2c8nyjwka609mq79wcj4jms97mcenm33gaa`.

To make sure that your encoder is correct, compile `sil/dotk_listing.v3.sil` with silverscript
v1.0.2, with the 14 values as constructor arguments. The bytecode must be the same as your script.
A Rust program can instead call `escrow::escrow` and `escrow::escrow_address` in this crate.

## Approvals

A cancel needs the seller's approval, and a listing needs the approval of the deed's owner. The
approval depends on the party's scheme:

- A key party gives one signature, schnorr for `0x00` and ECDSA for `0x85` and `0x86`. Its
  sighash type must be `SIGHASH_ALL` or `SIGHASH_ALL|ANYONECANPAY`. The script refuses any other
  type.
- A P2SH party gives no signature. It approves through a witness input: an input of the same
  transaction whose script public key is `aa 20 <the party's hash> 87`. That input spends under
  the party's own script, so it carries whatever that script needs. The approving entrypoint
  names the witness by its input index.

The registry's deed approves its owner by the same two rules. The escrow also refuses a witness
at input 0 or input 1, because those inputs are the deed and the escrow.

## Open the listing

The listing transaction has this shape. Funding inputs and change come after the seats below.

| Seat | Content |
|---|---|
| Input 0 | The seller's ACTIVE deed, through the registry's `transfer` with owner type `0x03` and the escrow's owner hash as the new owner. Compute budget 100. |
| Input 1 | For a P2SH seller only: the witness input, and the transfer names witness index 1. A key seller signs the transfer instead, with `SIGHASH_ALL`. |
| Output 0 | The deed continuation of exactly BOND, which is 0.5 KAS (`50000000`). It goes to the deed address of the new state. It is bound to the registry covenant id, with input 0 as its authorizing input. |
| Output 1 | The reserve: exactly 1 KAS (`100000000`) at the escrow's address. |
| Payload | The listing payload below. |

The reserve must be output 1 and must hold exactly 1 KAS. `expire` accepts only that output, and
the dotk market serves a listing only with that reserve. If the reserve is somewhere else, a
listing with a window never expires.

The transaction must not carry a card. A buyer saves records afterwards through the registry.

## The listing payload

The dotk market finds a listing through this payload. It is 66 bytes:

| Bytes | Field |
|---|---|
| 0 to 3 | The magic `dotm` (`64 6f 74 6d`) |
| 4 | The version, `0x03` |
| 5 to 12 | Price, 8 bytes, little-endian |
| 13 to 20 | Fee, 8 bytes, little-endian |
| 21 to 28 | Listing share, 8 bytes, little-endian |
| 29 to 32 | Window, 4 bytes, little-endian |
| 33 | Venue scheme |
| 34 to 65 | Venue key or script hash |

The payload must state the same terms as the escrow state. A payload that differs rebuilds to
another escrow, and the dotk market refuses the listing.

## Close the listing

Every close seats the deed at input 0 and an escrow UTXO at input 1. The deed input spends
through the registry's `transfer` with no signature and with witness index 1. The index points at
the escrow, which is the deed's owner. The compute budget of the deed input is 8.

Each escrow signature script is the entrypoint's ABI encoding, and then a push of the escrow
script. The deed prefix and the deed suffix arguments are the bytes of the registry's deed
template around its state.

The script pays a party at the script public key of its scheme:

| Scheme | Script public key |
|---|---|
| `0x00` | `20 <key> ac` |
| `0x85` | `21 03 <key> ab` |
| `0x86` | `21 02 <key> ab` |
| `0x03` | `aa 20 <hash> 87` |

### Buy

Anyone runs entry `buy(buyerType, buyer, deedPrefix, deedSuffix)`. Nobody signs for the escrow.
The buyer's scheme must be `0x00`, `0x85`, `0x86` or `0x03`. The compute budget of input 1 is 24.
Refuse a buyer of scheme `0x03` whose hash is the escrow's own owner hash. The name then goes
back into the escrow, and the seller can cancel and keep both the name and the price. The escrow
checks no buyer signature, so nothing proves that the buyer can spend the name. Make sure that a
key buyer's key is a point on the curve and that a P2SH buyer's script can spend. A name bought to
any other listing's escrow hash becomes a listing that nobody can cancel.

| Seat | Content |
|---|---|
| Input 1 | Any UTXO at the escrow's address, usually the listing's reserve. The script sets no value for it. |
| Output 0 | The deed continuation to the buyer, BOND, bound to the registry covenant id. |
| Output 1 | Any output that the payer chooses, usually the payer's change. It must exist. |
| Output 2 | At least the price less the fee, plus 1 KAS, to the seller. |
| Output 3 | If the listing share is above 0: at least the listing share, to the listing venue. |
| Next output | If the trade share is above 0: at least the trade share, to any address. If the listing share is 0, this is output 3. Otherwise, it is output 4. |

A small output 1 raises the storage mass of the transaction. Put at least 0.2 KAS there. As the
trade venue, put your own address at the trade-share output.

The buyer funds the price. The escrow UTXO adds the reserve, and output 2 passes it to the seller.
If the escrow UTXO holds less than 1 KAS, the buyer pays the difference. Refuse an escrow UTXO
below 1 KAS.

### Cancel

The seller approves entry `cancel(sigs, witness, deedPrefix, deedSuffix)`. The compute budget of
input 1 is 64.

- A key seller puts one signature in `sigs` and 0 in `witness`.
- A P2SH seller leaves `sigs` empty, seats the witness input at input 2, and puts 2 in `witness`.

| Seat | Content |
|---|---|
| Input 1 | The listing's own reserve, output 1 of the listing transaction. |
| Output 0 | The deed continuation back to the seller. |
| Output 1 | At least 1 KAS, to the seller. |

Other outputs are free. Spend the listing's own reserve. A cancel over any other UTXO at the
escrow's address leaves the reserve there with no deed beside it, so nobody can ever spend it.

### Expire

Anyone runs entry `expire(deedPrefix, deedSuffix)`, with no signature, after the window. Input 1
must be the listing's own reserve, output 1 of the listing transaction. Its sequence is the
window, and its compute budget is 24. A listing with a zero window never expires.

| Seat | Content |
|---|---|
| Output 0 | The deed continuation back to the seller. |
| Output 1 | At least 0.5 KAS (`50000000`), to the seller. |

The party that runs the expiry keeps the rest of the reserve at any address, and pays the network
fee from it. The dotk market runs `expire` for every listing whose window passed, also for yours.

## The sighash rule for payers

The escrow pins the outputs that pay the seller and the venues. A payer's own signatures commit
to the rest of the transaction, the deed's output 0 to the buyer included. Sign every funding
input of a buy with `SIGHASH_ALL` or `SIGHASH_ALL|ANYONECANPAY`. A signature under
`SIGHASH_SINGLE` or `SIGHASH_NONE` leaves outputs unsigned, and a relayer can then rewrite the
buyer and take the name.

## Accepted properties

These properties follow from the design:

- The escrow checks no buyer signature. A buy to a key off the curve, or to a script that can never
  spend, loses the name for the buyer who paid. The seller is still paid.
- A name bought to another listing's escrow hash makes a listing whose seller is that escrow. Its
  seller can never cancel it, and its payout goes to that escrow's address. A buy or an expiry
  still moves the name.

- The trade share goes to the address that the buy transaction names. A buyer who builds the
  transaction can keep the trade share, and only pays less for the name.
- A P2SH approval does not commit to the outputs. If a seller's script lets others spend, they
  can cancel. The name and the reserve still go to the seller.
- If a P2SH seller's script can never spend again, the seller cannot cancel. The name then waits
  for a buy or an expiry.
- A payer who signs under `SIGHASH_SINGLE` or `SIGHASH_NONE` can lose the name to a relayer.
- A cancel can spend another UTXO at the escrow's address in place of the reserve. The reserve
  is then lost, because every entrypoint needs the deed in the escrow beside it.

## Older listings

Listings of the old registry are closed for sale. Each name went back to its seller in the current
registry. What stays on chain is the old deed and the reserve, and the seller gets the reserve back
with `cancel`. Never build a `buy` of an old listing, because the buyer then pays for a deed that no
longer names anything.

Escrow versions 1 and 2 exist on the old registry only. Each listing closes under the script of its
own version, with that version's entrypoints and output seats. The sources and the compiled
templates are in `sil/`.

| | Version 1 | Version 2 |
|---|---|---|
| Source | `sil/dotk_listing.v1.sil` | `sil/dotk_listing.v2.sil` |
| Template hash | `2ea06ef7c56f9e82562a54cdadde34a4ed3c90b04cb83a4f765abba7cce82f85` | `cfc5bc3f94cb3c8d80b30091adaa126ce159e076e72aa13952ac3bde7de179e4` |
| Script length | 2369 bytes | 2401 bytes |
| State | 242 bytes: fields 1 to 7 and 10 to 14 of the version 3 table | 251 bytes: fields 1 to 8 and 10 to 14 of the version 3 table |
| Price | From 10 KAS to 80,000,000 KAS | From 2 KAS to 80,000,000 KAS |
| Fee | The price divided by 50, rounded down. The state holds no fee. | From 0.2 KAS to the price divided by 10 |
| Listing share | None. The venue takes the whole fee. | None. The venue takes the whole fee. |
| Window | From 1 to `4294967295` | From 0, which never expires, to `4294967295` |
| Seller and venue | A schnorr or ECDSA key on the curve. No P2SH party, and never a zero venue. | The same as version 1 |
| Venue rule | The dotk market serves the listing only if the venue is the dotk venue of the network | Any venue |
| Reserve | 0.5 KAS at output 1, if the listing has one. `expire` reads only the outpoint, so any amount at output 1 lets anyone expire the listing, and the party that runs it keeps it. | The same as version 1 |
| Payload | 50 bytes: no fee and no listing share | 58 bytes: no listing share |

In both state tables the fields keep the order of the version 3 table. Field 9, the listing
share, is not in either, and version 1 also has no field 8, the fee. A payload of version 1 or 2
has the layout of the version 3 payload without those fields, and states its own version at byte
4.

The dotk venue is `kaspa:qzecl0sx3cdc22xsqkdlmh3qmyp59x8kqswgwrq77znjukzdg59rc7jhsnrsl` on mainnet
and `kaspatest:qzjyud0ppveauecdxzudylz6zyd6hprzu548q8qcw8eue64azvda2dhpelynx` on testnet-10. The
tests `a_fixed_v1_listing_keeps_its_escrow_and_payload` and
`a_fixed_v2_listing_keeps_its_escrow_and_payload` in `tests/escrow.rs` give one listing of each
version, to test an encoder against.

## Make sure that the dotk market shows your listing

The dotk market API is at `https://market-api.dotk.name/v1` on mainnet and at
`https://market-api-tn10.dotk.name/v1` on testnet-10. Its reference is at the same address.

1. Wait about 5 seconds after the listing transaction is accepted.
2. Read `GET /v1/listings/<name>`. The answer shows your venue, the fee and `listingShare`. If the
   listing share is 0, `venueAddress` is `null`.
3. If the answer is 404, send the terms with `POST /v1/listings`. The answer says why a listing
   does not prove.

The body of the post is this:

```json
{
  "name": "<name>",
  "payload": "<the listing payload, hex>",
  "sellerType": 0,
  "seller": "<the seller key or script hash, 64 hex characters>",
  "saltTxid": "<the deed outpoint's transaction id>",
  "saltIndex": <the deed outpoint's index>
}
```

To prove a listing yourself, run `./verify.sh --name <name>`, with `--network testnet-10` on
testnet-10. The [README](README.md) explains the checks.

Run your first listings on testnet-10 before you open one on mainnet.
