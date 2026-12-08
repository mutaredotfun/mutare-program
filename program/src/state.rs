//! Account layouts. Fixed little-endian byte layouts, read and written in place (no serializer).
//!
//! Coin      (seeds `["coin", mint]`, owned by this program). Also the authority of everything the coin owns:
//!           Metaplex update authority, pool creator (owner of the liquidity position), every vote vault.
//! Proposal  (seeds `["proposal", coin, round_le_u64, index_le_u32]`, owned by this program).
//! Vote      (seeds `["vote", coin, round, voter]`, owned by this program): one wallet's vote in one proposal (its
//!           balance; nothing leaves the wallet).
//! (Vault `["vault", proposal]`: the token account of the 496-byte proposals of 2026-12-07, whose votes locked tokens.)
//! Asset     (seeds `["asset", asset_mint]`, owned by this program): one pair asset a coin may launch against or move
//!           to. Added by the admin; its reference price kept fresh by the crank (used for launch start prices).
//! Agent     (seeds `["agent", mint]`) - a plain system account (no data) used only during a pool move: it holds the
//!           withdrawn liquidity in its token accounts and pays the new pool's rent. Only this program signs for it.

pub const COIN_SEED: &[u8] = b"coin";
pub const PROPOSAL_SEED: &[u8] = b"proposal";
pub const VOTE_SEED: &[u8] = b"vote";
pub const AGENT_SEED: &[u8] = b"agent";
pub const ASSET_SEED: &[u8] = b"asset";

pub const COIN_DISC: u8 = 1;
pub const PROPOSAL_DISC: u8 = 2;
pub const VOTE_DISC: u8 = 3;
pub const ASSET_DISC: u8 = 4;

pub const COIN_LEN: usize = 472;
/// Coins created before per-asset books (devnet): `migrate` grows them to COIN_LEN.
pub const COIN_LEN_V1: usize = 280;
/// Coins whose 4 book slots were fixed to the old built-in asset list (devnet): `migrate` grows them to COIN_LEN.
pub const COIN_LEN_V2: usize = 344;
pub const ASSET_LEN: usize = 128;
pub const TICKET_SEED: &[u8] = b"ticket";
pub const VAULT_SEED: &[u8] = b"vault";
/// Votes are wallet balances, checked in the settle's slot (same-slot recount fields).
pub const PROPOSAL_LEN: usize = 488;
/// 2026-12-07's proposals whose votes locked tokens (never on mainnet; devnet ones are settled and returned): readable.
pub const PROPOSAL_LEN_LOCKED: usize = 496;
/// Proposals made before the same-slot vote checks: still readable for refunds, claims and closing.
pub const PROPOSAL_LEN_V1: usize = 464;
pub const VOTE_LEN: usize = 120;

pub mod coin {
    use core::ops::Range;
    pub const BUMP: usize = 1;
    pub const ROUND_OPEN: usize = 2;
    /// 1 when the pair asset has a Pyth feed (its pool can be moved away by a vote), 0 when it is priced only by
    /// the crank's reference price (launch only).
    pub const QUOTE_MOVABLE: usize = 3;
    /// u32, during a pool move: the old pool's shape (its lower sqrt price bound / its sqrt price, times 2^32), saved
    /// by `repool_withdraw` so `repool_create` never reads the emptied old pool (whose price anyone could move).
    pub const MOVE_SHAPE: core::ops::Range<usize> = 4..8;
    pub const MINT: Range<usize> = 8..40;
    pub const CREATOR: Range<usize> = 40..72;
    pub const POOL: Range<usize> = 72..104;
    pub const ROUND: Range<usize> = 104..112;
    pub const ROUND_END: Range<usize> = 112..120;
    pub const COOLDOWN_UNTIL: Range<usize> = 120..128;
    pub const LEADER: Range<usize> = 128..160;
    pub const LEADER_TOTAL: Range<usize> = 160..168;
    pub const PROPOSAL_COUNT: Range<usize> = 168..172;
    pub const RENAME_COUNT: Range<usize> = 172..176;
    /// wSOL in the coin's fee account already promised to winning voters who have not claimed yet.
    pub const RESERVED: Range<usize> = 176..184;
    /// u64, during a pool move: the least of the new asset the agent must hold when `repool_create` runs (set by
    /// `repool_swap`, the fair value of what it handed the crank). Reuses v1's RESERVED bytes (moved to the books by
    /// `migrate`, zero on every current coin).
    pub const MOVE_OWED: Range<usize> = 176..184;
    pub const LAUNCHED_AT: Range<usize> = 184..192;
    pub const TOTAL_BURNED: Range<usize> = 192..200;
    /// The asset the coin's pool is paired against (token B of its DAMM v2 pool). wSOL at launch.
    pub const QUOTE: Range<usize> = 200..232;
    /// A passed pool move's target asset, until the move completes (zero = none).
    pub const MOVE_TO: Range<usize> = 232..264;
    /// Pool move stage: 0 none, 1 passed (awaiting withdraw), 2 withdrawn (awaiting swap), 3 swapped (awaiting the new pool).
    pub const MOVE_STAGE: usize = 264;
    pub const AGENT_BUMP: usize = 265;
    /// 1 when the pair asset is a Token-2022 mint (e.g. a tokenized stock), 0 for SPL Token (wSOL).
    pub const QUOTE_IS_2022: usize = 266;
    pub const POOL_MOVES: Range<usize> = 268..272;
    /// Where the coin's directed share of fees goes (FEE_*), chosen at launch, changed by a fee-direction vote.
    pub const FEE_TO: usize = 267;
    /// v1 only (moved to POT_BY by `migrate`, which zeroes it).
    pub const POT: Range<usize> = 272..280;
    /// u32 (reuses the v1 POT bytes): vote records in the open round, at most MAX_ROUND_VOTES. Reset when a round opens.
    pub const ROUND_VOTES: Range<usize> = 272..276;
    /// Per pair asset (slot i belongs to the asset in BOOK_ASSET slot i): fees promised to winning voters not yet
    /// claimed, and directed fees waiting for the next buyback / airdrop. Kept per asset because a pool move changes
    /// the asset and the old asset's fee account keeps what it owes. A slot whose two books are both zero is free.
    pub const RESERVED_BY: usize = 280;
    pub const POT_BY: usize = 312;
    pub const BOOK_ASSET: usize = 344;
    pub const BOOK_SLOTS: usize = 4;
}

pub mod asset {
    use core::ops::Range;
    pub const BUMP: usize = 1;
    pub const ENABLED: usize = 2;
    pub const DECIMALS: usize = 3;
    pub const IS_2022: usize = 4;
    /// How FEED prices the asset: PRICE_PYTH (a Pyth feed id) or PRICE_RAYDIUM (the address of its reference Raydium
    /// CLMM pool against USDC or SOL, averaged over TWAP_SECS of the pool's own history). Byte 5 was padding (zero).
    pub const PRICE_KIND: usize = 5;
    pub const MINT: Range<usize> = 8..40;
    /// The price source (see PRICE_KIND); all zero = none (launch only, no pool moves).
    pub const FEED: Range<usize> = 40..72;
    /// u128: lamports per 10^decimals raw units of the asset, times 1e6. Set by the crank from the market.
    pub const REF_PRICE: Range<usize> = 72..88;
    pub const REF_AT: Range<usize> = 88..96;
    pub const SYMBOL_LEN: usize = 96;
    pub const SYMBOL: Range<usize> = 97..107;
}
pub const PRICE_PYTH: u8 = 0;
pub const PRICE_RAYDIUM: u8 = 1;
pub const MOVE_NONE: u8 = 0;
pub const MOVE_PASSED: u8 = 1;
pub const MOVE_WITHDRAWN: u8 = 2;
pub const MOVE_SWAPPED: u8 = 3;

pub mod proposal {
    use core::ops::Range;
    pub const BUMP: usize = 1;
    pub const VAULT_BUMP: usize = 2;
    pub const STATUS: usize = 3;
    pub const INDEX: Range<usize> = 4..8;
    pub const ROUND: Range<usize> = 8..16;
    pub const COIN: Range<usize> = 16..48;
    pub const PROPOSER: Range<usize> = 48..80;
    pub const TOTAL: Range<usize> = 80..88;
    pub const REWARD: Range<usize> = 88..96;
    pub const REWARD_PAID: Range<usize> = 96..104;
    pub const OPEN_VOTES: Range<usize> = 104..108;
    /// For a proposal that won: which rename of the coin it was (1 = the first).
    pub const SEQ: Range<usize> = 108..112;
    pub const CONTENT_HASH: Range<usize> = 112..144;
    pub const NAME_LEN: usize = 144;
    pub const NAME: Range<usize> = 145..177;
    pub const SYMBOL_LEN: usize = 177;
    pub const SYMBOL: Range<usize> = 178..188;
    pub const URI_LEN: usize = 188;
    pub const URI: Range<usize> = 189..389;
    /// 0 = a new name, 1 = a pool move (TARGET is the new pair asset; name/symbol/uri unused).
    pub const KIND: usize = 389;
    pub const SETTLED_AT: Range<usize> = 392..400;
    pub const TARGET: Range<usize> = 400..432;
    /// The asset this proposal's voter reward is paid in (the coin's pair asset when it won).
    pub const REWARD_MINT: Range<usize> = 432..464;
    /// The slot of the latest `recount` of this proposal's votes, how many distinct votes it checked in that slot,
    /// and the sum of those votes as checked (what `settle` counts, only when it runs in that same slot).
    pub const CHECK_SLOT: Range<usize> = 464..472;
    pub const CHECKED: Range<usize> = 472..476;
    pub const CHECK_TOTAL: Range<usize> = 480..488;
}
pub const KIND_RENAME: u8 = 0;
pub const KIND_REPOOL: u8 = 1;
/// A fee-direction proposal: TARGET[0] is the new FEE_*.
pub const KIND_FEES: u8 = 2;

/// Fee directions. 0 = none (coins launched before fee directions: everything after the platform cut waits for voters).
pub const FEE_NONE: u8 = 0;
pub const FEE_DEV: u8 = 1;
pub const FEE_BURN: u8 = 2;
pub const FEE_HOLDERS: u8 = 3;
pub const AIRDROP_SEED: &[u8] = b"airdrop";

pub const STATUS_OPEN: u8 = 0;
pub const STATUS_WON: u8 = 1;
pub const STATUS_LOST: u8 = 2;

pub mod vote {
    use core::ops::Range;
    pub const BUMP: usize = 1;
    /// u48: the slot this vote was last re-checked against its wallet by `recount` (0 = never).
    pub const CHECKED_SLOT: Range<usize> = 2..8;
    pub const PROPOSAL: Range<usize> = 8..40;
    pub const VOTER: Range<usize> = 40..72;
    /// The voter's counted balance: set to the wallet's balance when it votes, only LOWERED after that by `recount`.
    pub const AMOUNT: Range<usize> = 72..80;
    pub const ROUND: Range<usize> = 80..88;
    /// The token account the balance is read from (the voter's own account of the coin).
    pub const TOKEN: Range<usize> = 88..120;
}

#[inline(always)]
pub fn read_u64(d: &[u8], r: core::ops::Range<usize>) -> u64 {
    u64::from_le_bytes(d[r].try_into().unwrap())
}
#[inline(always)]
pub fn read_i64(d: &[u8], r: core::ops::Range<usize>) -> i64 {
    i64::from_le_bytes(d[r].try_into().unwrap())
}
#[inline(always)]
pub fn read_u32(d: &[u8], r: core::ops::Range<usize>) -> u32 {
    u32::from_le_bytes(d[r].try_into().unwrap())
}
#[inline(always)]
pub fn read_32(d: &[u8], r: core::ops::Range<usize>) -> [u8; 32] {
    d[r].try_into().unwrap()
}
#[inline(always)]
pub fn write_u64(d: &mut [u8], r: core::ops::Range<usize>, v: u64) {
    d[r].copy_from_slice(&v.to_le_bytes());
}
#[inline(always)]
pub fn write_i64(d: &mut [u8], r: core::ops::Range<usize>, v: i64) {
    d[r].copy_from_slice(&v.to_le_bytes());
}
#[inline(always)]
pub fn write_u32(d: &mut [u8], r: core::ops::Range<usize>, v: u32) {
    d[r].copy_from_slice(&v.to_le_bytes());
}

/// The u64 slot of `base` (RESERVED_BY / POT_BY) for book slot `i` (< 4).
#[inline(always)]
pub fn slot(base: usize, i: usize) -> core::ops::Range<usize> {
    base + 8 * i..base + 8 * i + 8
}
/// The asset mint owning book slot `i`.
#[inline(always)]
pub fn book_asset(i: usize) -> core::ops::Range<usize> {
    coin::BOOK_ASSET + 32 * i..coin::BOOK_ASSET + 32 * i + 32
}
/// The u48 slot at `r` (6 bytes).
#[inline(always)]
pub fn read_u48(d: &[u8], r: core::ops::Range<usize>) -> u64 {
    let mut b = [0u8; 8];
    b[..6].copy_from_slice(&d[r]);
    u64::from_le_bytes(b)
}
#[inline(always)]
pub fn write_u48(d: &mut [u8], r: core::ops::Range<usize>, v: u64) {
    d[r].copy_from_slice(&v.to_le_bytes()[..6]);
}
#[inline(always)]
pub fn read_u128(d: &[u8], r: core::ops::Range<usize>) -> u128 {
    u128::from_le_bytes(d[r].try_into().unwrap())
}
