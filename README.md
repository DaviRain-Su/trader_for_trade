# defiboard

A Solana DeFi dashboard in Rust — inspect wallets and Raydium pools, value
holdings via Jupiter, and (optionally) sign + broadcast swaps. Ships three front
ends over a shared core: a one-shot **CLI**, a terminal **TUI**, and a native
**GUI** (built on [gpui](https://www.gpui.rs)).

> Read-only by default. Swap signing is opt-in and every broadcast requires an
> explicit confirmation. See [Signing & safety](#signing--safety).

## Workspace layout

```
crates/
  defiboard-core              RPC client, domain models, layered config
  defiboard-protocols         Raydium AMM v4 + CLMM pool/position decoding
  defiboard-prices            Jupiter price source
  defiboard-swap              Jupiter quote/swap tx build · sign · send+confirm
  defiboard-wallet            Wallet abstraction (memory / Turnkey) + resolver
  defiboard-data              Shared async fetchers + view types (TUI & GUI)
  defiboard-passkey-gateway   Browser passkey login → keyring-stored sessions
  defiboard-cli               One-shot commands for scripting / CI
  defiboard-tui               ratatui terminal dashboard
  defiboard-gpui              Native desktop GUI
```

Dependency flow: `core → protocols/prices/swap/wallet → data → cli/tui/gpui`.

## Build

Requires a recent stable Rust. The workspace itself is edition 2021, but the
dependency set tracks current stable Rust closely, so using the latest stable
toolchain is recommended.

```sh
cargo build --workspace
cargo test  --workspace
```

The GUI depends on gpui with the `runtime_shaders` feature, which compiles Metal
shaders at runtime — so you do **not** need the (multi-GB) Xcode Metal Toolchain
just to build on macOS.

## Configuration

Config is layered, later layers winning:

1. Built-in fallback — public mainnet (`https://api.mainnet-beta.solana.com`,
   rate-limited).
2. Your Solana CLI config (`solana config get`) — RPC URL + keypair path.
3. `~/.config/defiboard/config.toml`, if present (explicit override).

```toml
# ~/.config/defiboard/config.toml
[rpc]
http_url = "https://your-rpc-provider.example/..."

[wallet]
keypair_path = "~/.config/solana/id.json"

# Optional — Turnkey HSM signing (env vars override these):
[wallet.turnkey]
api_public_key  = "..."
api_private_key_path = "~/.config/defiboard/turnkey.key"  # or api_private_key
organization_id = "..."
private_key_id  = "..."
public_key      = "..."   # base58 Solana pubkey
```

## CLI

The CLI binary is named `defiboard`.

```sh
defiboard balance <ADDRESS>                 # SOL + SPL balances, USD-valued
defiboard pool <AMM_POOL>                   # Raydium AMM v4 pool detail
defiboard clmm-pool <CLMM_POOL>             # Raydium CLMM pool detail
defiboard amm-positions <WALLET>            # AMM v4 LP positions
defiboard clmm-positions <WALLET>           # CLMM positions
defiboard quote <IN_MINT> <OUT_MINT> <AMT>  # Jupiter quote (read-only)
defiboard swap  <IN_MINT> <OUT_MINT> <AMT>  # build+sign (dry run by default)
defiboard config                            # print resolved config
defiboard wallet-help                       # signing backend guide
```

`amount` is in atomic units (1 SOL = 1_000_000_000). `swap` is a **dry run**
until you pass `--execute`; pick a signer with `--backend memory|turnkey|session`
(see `wallet-help`).

## TUI

```sh
defiboard-tui --wallet <ADDRESS>
```

Watch-only. Tabs: **Portfolio · Pools · Positions · Activity**.
Keys: `q` quit · `Tab`/`Shift-Tab` cycle · `1`–`4` jump · `j`/`k` scroll · on the
Pools tab, type a pool address and press `Enter`.

## GUI

```sh
defiboard-gpui --wallet <ADDRESS>                  # watch-only
defiboard-gpui --wallet <ADDRESS> --backend turnkey   # enable swap signing
defiboard-gpui --keypair ~/.config/solana/id.json     # memory-backed signing
```

Tabs: **Portfolio · Pools · Swap · Positions · Activity**. Wallet tabs
auto-refresh every 20s once opened. Addresses, signatures, and the swap result
link are click-to-copy. The Swap tab fetches Jupiter quotes (configurable
slippage in bps) and, when a signing backend is configured, can execute them.

| Flag | Meaning |
|------|---------|
| `--wallet <pubkey>` | Watch address for Portfolio/Positions/Activity |
| `--rpc <url>` | Override the config RPC URL |
| `--config <path>` | Use a specific config file |
| `--backend memory\|turnkey\|session` | Signing backend for swap execution (default `memory`) |
| `--keypair <path>` | Local keypair (memory backend); enables signing |
| `--session-provider`, `--session-label` | Pick a keyring session (session backend) |

## Signing & safety

- **Read-only by default.** No flag, no keypair, no Turnkey config ⇒ nothing can
  sign. The GUI's default `memory` backend only enables signing when you pass
  `--keypair`.
- **Backends:** `memory` (local keypair JSON), `turnkey` (HSM via P-256 API key
  — the Solana key never leaves Turnkey), and `session` (short-lived passkey
  session in the OS keyring, created by `defiboard-passkey-gateway`).
- **Broadcasts are explicit.** The CLI requires `--execute`; the GUI shows a
  native confirmation prompt describing what will be spent before sending. A
  failed Jupiter simulation aborts before signing.
- Never commit secrets. Prefer `api_private_key_path` / env vars over inlining
  Turnkey keys in `config.toml`.

## License

Apache-2.0
