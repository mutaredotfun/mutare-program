# Mutare program

The on-chain programs behind [mutare.fun](https://mutare.fun): a Solana launchpad where holders vote with their
balance to change three things about a coin: its **name** (metadata), where its **fees go**, and which asset its
**pool** is paired with. Pools are on **Meteora DAMM v2**.

| | |
|---|---|
| Mutare program (mainnet) | `MUTAREePjrAzDJ5T6zVbKa7eWVQRCZdAfcdSQNnCT65` |
| Winternitz vault program (mainnet) | `MUTAREJyKTPPXKPvM5fcjc9oH2qnw4r2NPYLuyF7p5H` |
| Framework | [pinocchio](https://github.com/anza-xyz/pinocchio) (no Anchor) |
| Verified build | [OtterSec: Mutare](https://verify.osec.io/status/MUTAREePjrAzDJ5T6zVbKa7eWVQRCZdAfcdSQNnCT65), [OtterSec: Winternitz](https://verify.osec.io/status/MUTAREJyKTPPXKPvM5fcjc9oH2qnw4r2NPYLuyF7p5H) |
| Security | internal review rounds; no third-party audit yet |

## How it works

- **Launch.** A coin is 1,000,000,000 tokens (6 decimals), minted once; the mint authority is then revoked. Its
  pool opens on DAMM v2 against any enabled pair asset (SOL, stablecoins, other crypto, tokenized stocks) at a
  30 SOL starting market cap, converted with the asset's reference price. The launch block pays a 99% tax, the 1%
  floor applies from the next block. The dev may buy up to 5% tax-free in the launch transaction.
- **The coin PDA** (`["coin", mint]`) is the Metaplex update authority and the owner of the pool's liquidity
  position. No person can rename a coin or touch its liquidity.
- **Proposals and votes.** A wallet holding at least 1,000,000 tokens (0.1% of supply) proposes a new name, a fee
  direction or a pool move, and votes with its balance: nothing leaves the wallet, nothing is locked or burned. A round
  holds up to 48 voting wallets (a full round takes a new vote only in place of one whose wallet now holds less).
  After the round, votes are recounted against the wallets and can only go down. **Only the crank settles**: it
  re-reads every voting wallet and settles in one slot (one Jito bundle, nothing else in between), so the same tokens
  can't count in two wallets; it can't change a count, every balance is read on chain. If it hasn't settled 2 hours
  after the recount window, anyone closes the round with nothing passed. A proposal passes at **5%** of supply
  (rename, fee direction) or **10%** (pool move).
- **Rounds.** One hour to vote, five minutes of recounts, then the crank's settle; 6 hours of rest after a rename or
  fee change and 24 hours after a pool move.
- **Fees.** Of the pool's fees: 20% to the platform treasury, 60% to the coin's chosen direction (the dev, buyback
  and burn, or all holders), 20% to the voters of the coin's next passed change.
- **Pool moves.** One transaction: the crank withdraws the liquidity, takes the old asset and sells it (through
  Jupiter, straight into the coin's account), and opens the new pool; any unused remainder above 1% refuses the move.
  The swap records what the coin is owed at a price the program reads on chain, and the new pool is refused unless
  the coin's account holds it: at most 2% short of that value (0.25% for anyone else running a move left for an
  hour). The crank needs no capital and can't keep the difference. Crypto is priced by Pyth (at most 60 s old).
  A tokenized stock is priced by its reference Raydium CLMM pool against USDC or SOL: the pool's 20-minute average
  from its own on-chain price history (a swap records the price that held before it, so a price pushed inside a
  transaction never counts), times Pyth USDC/USD or SOL/USD; a pool not traded for 6 hours is refused.
- **Pair assets.** An on-chain list (`["asset", mint]`), managed by the admin (`remove_asset` closes a disabled
  one); reference prices refreshed by the crank. 467 assets: tokenized stocks (xStocks, Backpack, PreStocks) and
  crypto, each with a market. Pool moves only between assets with a price source: 24 crypto assets with a live Pyth
  feed and 50 stocks with a deep reference pool; the other stocks are launch-only.

| Tag | Instruction | Who |
|---|---|---|
| 0 | `launch` | anyone |
| 1 | `register_pool` | anyone, in the launch transaction |
| 2 | `propose` | a holder of 1,000,000+ tokens |
| 3 | `vote` | holders of 1,000,000+ tokens |
| 4 | `settle` | crank (anyone 2 h after the recount window: closes the round, nothing passes) |
| 5 | `refund` | anyone (closes a losing vote, rent to the voter) |
| 6 | `claim_reward` | anyone (a winning vote: reward and rent to the voter) |
| 7 | `collect_fees` | anyone |
| 8-10 | `repool_withdraw` / `repool_swap` / `repool_create` | crank |
| 12 | `close_proposal` | anyone (rent back to the proposer) |
| 13 | `recount` | anyone (only lowers votes) |
| 14 | `airdrop` | crank |
| 15 | `buyback` | crank |
| 16 | `migrate` | anyone (grows older coin accounts) |
| 17-18 | `add_asset` / `set_asset` | admin |
| 19 | `set_asset_price` | crank |
| 20 | `repool_cancel` | crank, or anyone after 6 h |

Meteora DAMM v2, Raydium CLMM (read only), Metaplex, Pyth and SPL instructions and accounts are encoded by hand from their published layouts; no
third-party program code is vendored.

## Winternitz vault

`winternitz/` is a quantum-resistant lamports vault, based on Dean Little's Solana Winternitz Vault (MIT) with one
fix: a **checksum**. Plain Winternitz without it lets anyone who sees a signature forge another for any message whose
digest digits are all smaller. Every spend reveals the key, so each split or close moves the rest to a new vault.

## Falcon vault

`falcon-vault/` holds SOL and tokens in Helius Privacy Rings for a **Falcon-512** (post-quantum) key: the vault is a
program address, and only an approval signed with that Falcon key and verified on chain can move what it owns
(`authorize_call`, then `execute_call`, where the program signs the Rings spend as the vault). Each approval names
the exact instruction, accounts and expiry, and is used once. Built on Helius Privacy Rings and `solana-falcon512`.

## Build and test

Linux / WSL with the Solana CLI:

```bash
bash scripts/build.sh            # devnet build + the Mollusk test suites
bash scripts/build.sh mainnet    # the mainnet build
```

## Verify the deployed programs

The deployed programs are the verifiable (Docker) builds of this repository:

```bash
solana-verify build --base-image solanafoundation/solana-verifiable-build:4.3.0 --arch v3 \
  --library-name mutare_program -- --features bpf-entrypoint,mainnet
solana-verify build --base-image solanafoundation/solana-verifiable-build:4.3.0 --arch v3 \
  --library-name mutare_winternitz -- --features bpf-entrypoint,mainnet
solana-verify build --base-image solanafoundation/solana-verifiable-build:4.3.0 --arch v3 \
  --library-name mutare_falcon_vault -- --features bpf-entrypoint

solana-verify get-program-hash MUTAREePjrAzDJ5T6zVbKa7eWVQRCZdAfcdSQNnCT65   # 05aadc06ced03acc042c9e201dfb4e825cbd69723a7932f973df932b0312f5e1
solana-verify get-program-hash MUTAREJyKTPPXKPvM5fcjc9oH2qnw4r2NPYLuyF7p5H   # 57b47de2c9ff31a91fefe510d68f25b5f1ee67dfe7c73945bfafb3231c9222f1
```

## License

MIT
