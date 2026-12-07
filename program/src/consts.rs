//! Rules every Mutare coin runs on, and the outside programs it calls.

use pinocchio::Address;

#[cfg(not(any(feature = "devnet", feature = "mainnet")))]
compile_error!("build Mutare with --features devnet or --features mainnet");
#[cfg(all(feature = "devnet", feature = "mainnet"))]
compile_error!("devnet and mainnet are exclusive");

/// Every coin: 1,000,000,000 tokens with 6 decimals, minted once at launch; the mint authority is then revoked.
pub const DECIMALS: u8 = 6;
pub const SUPPLY: u64 = 1_000_000_000 * 1_000_000;
/// The most a dev may buy at launch (tax-free, at the curve price): the pool must receive the rest of the supply.
pub const DEV_BUY_MAX_BPS: u64 = 500;
pub const MIN_POOL_BPS: u64 = 10_000 - DEV_BUY_MAX_BPS;

/// Every launch pool: starts at ~30 SOL market cap (sqrt price Q64.64 of 30e9 lamports / 1e15 base units), full range
/// above it, and the launch tax counted in BLOCKS (slot activation): 99% in the launch block only - a block-0 sniper
/// pays it - then the 1% floor from block 1 on (linear scheduler, one period of one slot, one 98% step).
pub const START_SQRT_PRICE: u128 = 101_036_978_416_954_620;
pub const LAUNCH_CLIFF_FEE: u64 = 990_000_000;
pub const LAUNCH_FEE_MODE: u8 = 0; // DAMM v2 base fee mode 0 = linear
pub const LAUNCH_FEE_PERIODS: u16 = 1;
pub const LAUNCH_FEE_PERIOD_SLOTS: u64 = 1;
pub const LAUNCH_FEE_REDUCTION: u64 = 980_000_000; // 99% - 98% = the 1% floor

/// A rename passes when the votes for the leading proposal (its voters' wallet balances) add up to this share of the supply.
pub const PASS_BPS: u64 = 500;
/// A proposer must hold at least this many tokens: 1,000,000 whole tokens, 0.1% of the supply (nothing is locked).
pub const MIN_PROPOSER_TOKENS: u64 = 1_000_000 * 1_000_000;
/// A wallet votes only while it holds at least this many (0.1% of the supply): dust wallets can't fill a round.
pub const MIN_VOTE_TOKENS: u64 = 1_000_000 * 1_000_000;
/// Most vote records one round holds: the crank re-checks every one of them in the settle's slot (one Jito bundle of
/// at most 5 transactions). A full round takes a new vote only in place of a vote whose wallet holds less.
pub const MAX_ROUND_VOTES: u32 = 48;
/// Most proposals one round can hold (each has its own vault, so this bounds a round's rent and settle work).
pub const MAX_PROPOSALS: u32 = 16;
/// Share of the pool's trading fees that goes to the treasury.
pub const PLATFORM_FEE_BPS: u64 = 2_000;
/// Share of the pool's trading fees that follows the coin's fee direction (dev / buyback and burn / all holders).
/// What is left (20%) waits for the voters of the coin's next passed proposal.
pub const DIRECTED_FEE_BPS: u64 = 6_000;
/// A fee-direction vote passes at this share of the supply.
pub const FEES_PASS_BPS: u64 = 500;

/// A pool move passes at this share of the current supply (10%): it moves the coin's whole liquidity, so it needs more.
pub const REPOOL_PASS_BPS: u64 = 1_000;
/// After a pool move, the new pool may hold at most this share of the withdrawn tokens UNUSED (else the crank
/// opened it at a price that does not match what it withdrew and swapped, and the move is refused).
pub const REPOOL_MAX_LEFTOVER_BPS: u64 = 100;
/// A pool move's opening sqrt price may differ from the one that fits what the agent holds by at most this much.
pub const REPOOL_PRICE_TOLERANCE_BPS: u64 = 50;
/// The new pool's trading fee: flat 1% (no launch tax on a pool move).
pub const REPOOL_FEE_NUMERATOR: u64 = 10_000_000;
/// Lamports the crank lends the coin's agent to pay the new pool's rent.
pub const REPOOL_RENT_LAMPORTS: u64 = 100_000_000;

/// Round timing. Devnet: short, so a whole rename can be tested in minutes. Mainnet: an hour to vote, five minutes of
/// recounts, then 6 h of rest after a change (24 h after a pool move). After a round ends, votes are re-checked
/// against the wallets for CHECK_SECS (`recount` only LOWERS a vote to what the wallet still holds).
#[cfg(feature = "devnet")]
pub const ROUND_SECS: i64 = 90;
#[cfg(feature = "devnet")]
pub const CHECK_SECS: i64 = 30;
#[cfg(feature = "mainnet")]
pub const CHECK_SECS: i64 = 300;
/// Only the crank settles: its last recount of every vote and the settle land together, one Jito bundle (nothing of
/// anyone else's can run between them, so a bag can't be in two wallets at their checks). If the crank has not
/// settled this long after the check window, anyone may close the round with NOTHING passed: a stopped crank can
/// only delay a change, never let an unchecked count through.
#[cfg(feature = "devnet")]
pub const SETTLE_EXPIRE_SECS: i64 = 120;
#[cfg(feature = "mainnet")]
pub const SETTLE_EXPIRE_SECS: i64 = 2 * 3_600;
#[cfg(feature = "devnet")]
pub const COOLDOWN_SECS: i64 = 60;
#[cfg(feature = "devnet")]
pub const REPOOL_COOLDOWN_SECS: i64 = 120;
#[cfg(feature = "mainnet")]
pub const ROUND_SECS: i64 = 3_600;
#[cfg(feature = "mainnet")]
pub const COOLDOWN_SECS: i64 = 21_600;
#[cfg(feature = "mainnet")]
pub const REPOOL_COOLDOWN_SECS: i64 = 86_400;
/// A passed pool move's steps are the crank's; this long after the vote passed, anyone may run them (every step is
/// checked on chain: the swap against Pyth, the new pool's price against what was withdrawn), and after
/// MOVE_CANCEL_SECS anyone may cancel a move that can't finish (`repool_cancel`): no coin waits on the crank forever.
#[cfg(feature = "devnet")]
pub const MOVE_OPEN_SECS: i64 = 60;
#[cfg(feature = "mainnet")]
pub const MOVE_OPEN_SECS: i64 = 3_600;
#[cfg(feature = "devnet")]
pub const MOVE_CANCEL_SECS: i64 = 120;
#[cfg(feature = "mainnet")]
pub const MOVE_CANCEL_SECS: i64 = 6 * 3_600;

#[cfg(feature = "devnet")]
pub const TREASURY: Address = Address::from_str_const("8n4oNzKu9tLK5znUNyZMiCsTwMo269ijCrRpKaVDvbpH");
/// MAINNET TREASURY: the owner's wallet (receives 20% of every coin's pool fees; never signs for Mutare).
#[cfg(feature = "mainnet")]
pub const TREASURY: Address = Address::from_str_const("MUTARECt8MbjYGEthnRmQU29A8uZhEc2EgZZxECyNA3");
/// The only key that may run the steps of a pool move (withdraw, swap at a fresh market price, create the new pool).
/// Its own key (keys/<cluster>-crank.json, lives on the crank server), never the upgrade authority.
#[cfg(feature = "devnet")]
pub const CRANK: Address = Address::from_str_const("3Ydtc6Gt43LuN7XUT3qsYCwU9Sg8kLyHVf5AtV5pfxkZ");
#[cfg(feature = "mainnet")]
pub const CRANK: Address = MAINNET_CRANK;
#[cfg(feature = "mainnet")]
const MAINNET_CRANK: Address = Address::from_str_const("MUTAREJDSKBGv9rkFdiTmFLXSGUUiXF84JEtyCJCtYV");
/// The admin: the only key that may add a pair asset to the on-chain asset list or change / disable one
/// (`add_asset`, `set_asset`). Devnet: the devnet deployer. Mainnet: the mainnet deployer (move it with the upgrade
/// authority).
#[cfg(feature = "devnet")]
pub const ADMIN: Address = Address::from_str_const("8n4oNzKu9tLK5znUNyZMiCsTwMo269ijCrRpKaVDvbpH");
#[cfg(feature = "mainnet")]
pub const ADMIN: Address = Address::from_str_const("MUTARErmgNmK9Ui6pvvFZtNV6GX1jAfmS2c4gVAmBCc");
#[cfg(feature = "devnet")]
pub const LEGACY_ASSETS: [Address; 2] = [
    Address::from_str_const("So11111111111111111111111111111111111111112"),
    Address::from_str_const("CdnGAELbAhTbSPbrT4WXpepNQrqrvMrvkSvMYUnF3CoK"),
];
#[cfg(feature = "mainnet")]
pub const LEGACY_ASSETS: [Address; 0] = [];
/// Every coin starts at this market cap in SOL; a pool against another asset starts at the same value, converted
/// with the asset's reference price.
pub const START_MCAP_LAMPORTS: u64 = 30 * 1_000_000_000;
/// A launch against a non-SOL asset: the pool's start price may differ from the reference conversion by at most
/// this much (the price moves between the page reading it and the transaction landing).
pub const START_PRICE_TOLERANCE_BPS: u64 = 500;
/// A reference price older than this is refused for a launch.
#[cfg(feature = "devnet")]
pub const MAX_REF_PRICE_AGE_SECS: i64 = 7 * 86_400;
#[cfg(feature = "mainnet")]
pub const MAX_REF_PRICE_AGE_SECS: i64 = 86_400;
/// Token-2022 extension type of the scaled UI amount (tokenized stocks' share multiplier, e.g. xStocks).
pub const EXT_SCALED_UI_AMOUNT: u16 = 25;
pub const PYTH_RECEIVER: Address = Address::from_str_const("rec5EKMGg6MxZYaMdyBfgwp4d5rB9T1VQH5pJv5LtFJ");
pub const PRICE_UPDATE_DISCRIMINATOR: [u8; 8] = [34, 241, 35, 99, 157, 126, 244, 205];
/// A price older than this is refused (devnet's USDC/USD updates every ~20 minutes; mainnet will use 60s).
#[cfg(feature = "devnet")]
pub const MAX_PRICE_AGE_SECS: i64 = 3_600;
#[cfg(feature = "mainnet")]
pub const MAX_PRICE_AGE_SECS: i64 = 60;
/// Raydium concentrated-liquidity (CLMM) program: a tokenized stock without a Pyth price is priced from its
/// reference pool's own on-chain price history (ObservationState: up to 100 records, written by swaps at most every
/// 15 s with the tick that held BEFORE the swap, so a price pushed inside a transaction never reaches it).
#[cfg(feature = "devnet")]
pub const RAYDIUM_CLMM: Address = Address::from_str_const("devi51mZmdwUJGU9hjN27vEz64Gps7uUefqxg27EAtH");
#[cfg(feature = "mainnet")]
pub const RAYDIUM_CLMM: Address = Address::from_str_const("CAMMCzo5YL8w4VFF8KVHrK22GGUsp5VTaW7grrKgrWqK");
pub const RAYDIUM_POOL_DISCRIMINATOR: [u8; 8] = [247, 237, 227, 245, 215, 195, 222, 70];
pub const RAYDIUM_OBSERVATION_DISCRIMINATOR: [u8; 8] = [122, 174, 197, 53, 129, 9, 165, 132];
/// A reference pool must quote the stock in USDC or SOL; their USD price comes from Pyth (SOL/USD, USDC/USD).
#[cfg(feature = "devnet")]
pub const USDC: Address = Address::from_str_const("4zMMC9srt5Ri5X14GAgXhaHii3GnPAEERYPJgZJDncDU");
#[cfg(feature = "mainnet")]
pub const USDC: Address = Address::from_str_const("EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v");
pub const SOL_USD_FEED: [u8; 32] = [239, 13, 139, 111, 218, 44, 235, 164, 29, 161, 93, 64, 149, 209, 218, 57, 42, 13, 47, 142, 208, 198, 199, 188, 15, 76, 250, 200, 194, 128, 181, 109];
pub const USDC_USD_FEED: [u8; 32] = [234, 160, 32, 198, 28, 196, 121, 113, 40, 19, 70, 28, 225, 83, 137, 74, 150, 166, 192, 11, 33, 237, 12, 252, 39, 152, 209, 249, 169, 233, 201, 74];
/// The pool price is averaged over this window, ending at the pool's newest history record.
#[cfg(feature = "devnet")]
pub const TWAP_SECS: u32 = 60;
#[cfg(feature = "mainnet")]
pub const TWAP_SECS: u32 = 1_200;
/// The pool's newest history record may be at most this old (a pool nobody trades has a stale price).
pub const MAX_TWAP_AGE_SECS: i64 = 6 * 3_600;

/// The crank must pay at least (100% - this) of the oracle value of what it takes in a pool move's swap.
pub const MAX_SWAP_SHORTFALL_BPS: u64 = 200;
/// The same, for anyone other than the crank running a move after MOVE_OPEN_SECS (no profit from an open move).
pub const OPEN_SWAP_SHORTFALL_BPS: u64 = 25;
/// A price whose confidence interval is wider than this share of the price is refused.
pub const MAX_PRICE_CONF_BPS: u64 = 200;
pub const TOKEN_2022_PROGRAM: Address = Address::from_str_const("TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb");
pub const MIN_SQRT_PRICE: u128 = 4_295_048_016;
pub const MAX_SQRT_PRICE: u128 = 79_226_673_521_066_979_257_578_248_091;
/// DAMM v2 `initialize_customizable_pool(params)` and `remove_all_liquidity(a_min u64, b_min u64)`.
pub const DAMM_INIT_CUSTOMIZABLE: [u8; 8] = [20, 161, 241, 24, 189, 221, 180, 2];
pub const DAMM_REMOVE_ALL_LIQUIDITY: [u8; 8] = [10, 51, 61, 35, 112, 105, 24, 85];
/// DAMM v2 `initialize_pool(liquidity u128, sqrt_price u128, activation_point Option<u64>)` on a config, and the
/// Config account discriminator. A pool move back to a pair the coin had before uses a public config pool (the
/// customizable pool of that pair already exists).
pub const DAMM_INIT_POOL: [u8; 8] = [95, 180, 10, 172, 84, 174, 232, 40];
pub const DAMM_CONFIG_DISCRIMINATOR: [u8; 8] = [155, 12, 170, 224, 30, 250, 204, 130];
/// The highest base fee a config pool may charge for a pool move (2%).
pub const REPOOL_MAX_CONFIG_FEE: u64 = 20_000_000;

pub const MAX_NAME: usize = 32;
pub const MAX_SYMBOL: usize = 10;
pub const MAX_URI: usize = 200;

pub const SYSTEM_PROGRAM: Address = Address::from_str_const("11111111111111111111111111111111");
pub const TOKEN_PROGRAM: Address = Address::from_str_const("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA");
pub const ATA_PROGRAM: Address = Address::from_str_const("ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL");
pub const METADATA_PROGRAM: Address = Address::from_str_const("metaqbxxUerdq28cj1RbAWkYQm3ybzjb6a8bt518x1s");
pub const MEMO_PROGRAM: Address = Address::from_str_const("MemoSq4gqABAXKb96qnH8TysNcWxMyWCqXgDLGmfcHr");
pub const WSOL: Address = Address::from_str_const("So11111111111111111111111111111111111111112");

/// Meteora DAMM v2 (cp-amm). Instructions are encoded by hand from its public IDL; no Meteora code is used.
pub const DAMM_V2: Address = Address::from_str_const("cpamdpZCGKUy5JxQXB4dcpGPiikHawvSWAd6mEn1sGG");
pub const DAMM_POOL_AUTHORITY: Address = Address::from_str_const("HLnpSz9h2S4hiLQ43rnSD9XkcUThA7B8hQMKmDaiTLcC");
pub const DAMM_EVENT_AUTHORITY: Address = Address::from_str_const("3rmHSu74h1ZcmAisVcWerTCiRDQbUrBKmcwptYGjHfet");
/// DAMM v2 `claim_position_fee()`.
pub const DAMM_CLAIM_POSITION_FEE: [u8; 8] = [180, 38, 154, 17, 133, 33, 162, 211];
/// DAMM v2 `swap(amount_in u64, minimum_amount_out u64)`.
pub const DAMM_SWAP: [u8; 8] = [248, 198, 158, 145, 225, 117, 135, 200];
/// DAMM v2 Pool account (cp_amm IDL): token_a_mint @168, token_b_mint @200, token_a_vault @232, token_b_vault @264,
/// creator @648; size 1112.
pub mod damm_pool {
    pub const TOKEN_A_MINT: core::ops::Range<usize> = 168..200;
    pub const TOKEN_B_MINT: core::ops::Range<usize> = 200..232;
    pub const TOKEN_A_VAULT: core::ops::Range<usize> = 232..264;
    pub const TOKEN_B_VAULT: core::ops::Range<usize> = 264..296;
    /// u128: the pool's total liquidity, every position's together.
    pub const LIQUIDITY: core::ops::Range<usize> = 360..376;
    pub const CREATOR: core::ops::Range<usize> = 648..680;
    pub const LEN: usize = 1112;
    /// Base fee (pod-aligned time scheduler): cliff u64 @8, mode u8 @16, periods u16 @22, frequency u64 @24,
    /// reduction u64 @32. Price range and fee mode as the pool stores them.
    pub const FEE_CLIFF: core::ops::Range<usize> = 8..16;
    pub const FEE_MODE: usize = 16;
    pub const FEE_PERIODS: core::ops::Range<usize> = 22..24;
    pub const FEE_FREQUENCY: core::ops::Range<usize> = 24..32;
    pub const FEE_REDUCTION: core::ops::Range<usize> = 32..40;
    pub const SQRT_MIN_PRICE: core::ops::Range<usize> = 424..440;
    pub const SQRT_MAX_PRICE: core::ops::Range<usize> = 440..456;
    pub const SQRT_PRICE: core::ops::Range<usize> = 456..472;
    /// DynamicFeeStruct.initialized (pool_fees: base fee 8..48, 3 fee percents + padding, then the dynamic fee).
    pub const DYNAMIC_FEE_INITIALIZED: usize = 56;
    pub const ACTIVATION_POINT: core::ops::Range<usize> = 472..480;
    pub const ACTIVATION_TYPE: usize = 480;
    pub const POOL_STATUS: usize = 481;
    pub const COLLECT_FEE_MODE: usize = 484;
}
/// DAMM v2 Position account: discriminator, pool @8, nft_mint @40, then (u128 each) unlocked_liquidity @152,
/// vested_liquidity @168, permanent_locked_liquidity @184 (checked against a mainnet pool: one position's three add up
/// to the pool's LIQUIDITY).
pub const DAMM_POSITION_DISCRIMINATOR: [u8; 8] = [170, 188, 143, 228, 122, 64, 247, 208];
pub mod damm_position {
    pub const POOL: core::ops::Range<usize> = 8..40;
    pub const NFT_MINT: core::ops::Range<usize> = 40..72;
    pub const UNLOCKED_LIQUIDITY: core::ops::Range<usize> = 152..168;
    pub const VESTED_LIQUIDITY: core::ops::Range<usize> = 168..184;
    pub const LOCKED_LIQUIDITY: core::ops::Range<usize> = 184..200;
    pub const MIN_LEN: usize = 72;
    pub const LIQUIDITY_LEN: usize = 200;
}
