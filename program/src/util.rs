use pinocchio::{
    cpi::{Seed, Signer},
    error::ProgramError,
    sysvars::{clock::Clock, rent::Rent, Sysvar},
    AccountView, Address, ProgramResult,
};

use crate::{consts, error::MutareError, state};

/// Writes `Program log: <s>` - how explorers show which Mutare instruction ran (VoteName, PoolMoveCreate, ...).
#[inline(always)]
pub fn log(s: &str) {
    #[cfg(target_os = "solana")]
    unsafe {
        pinocchio::syscalls::sol_log_(s.as_ptr(), s.len() as u64)
    };
    #[cfg(not(target_os = "solana"))]
    let _ = s;
}

/// Writes `text` as an SPL Memo in the transaction, so explorers show in plain words what happened.
pub fn memo(memo_program: &AccountView, text: &str) -> ProgramResult {
    expect(memo_program, &consts::MEMO_PROGRAM)?;
    pinocchio::cpi::invoke::<0, &AccountView>(
        &pinocchio::instruction::InstructionView { program_id: &consts::MEMO_PROGRAM, accounts: &[], data: text.as_bytes() },
        &[],
    )
}

/// `1234567` (base units, 6 decimals) -> "1,234,567" whole tokens.
pub fn tokens(base_units: u64) -> String {
    let n = (base_units / 10u64.pow(consts::DECIMALS as u32)).to_string();
    let mut out = String::with_capacity(n.len() + n.len() / 3);
    for (i, ch) in n.chars().enumerate() {
        if i > 0 && (n.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// `part` of `whole` as a percentage with two decimals, e.g. "1.06".
pub fn pct(part: u64, whole: u64) -> String {
    let bp = if whole == 0 { 0 } else { (part as u128 * 10_000 / whole as u128) as u64 };
    format!("{}.{:02}", bp / 100, bp % 100)
}

/// A pool asset's short name for memos: its symbol from the asset list, else SOL / a short mint.
pub fn asset_name(mint: &Address) -> String {
    if *mint == consts::WSOL {
        "SOL".into()
    } else {
        let b = mint.as_ref();
        format!("{:02x}{:02x}..", b[0], b[1])
    }
}
/// A pair asset's name for memos: its symbol from an asset record among `accounts` (callers append the records of
/// the assets involved; any account that is not a valid record of `mint` is ignored), else SOL / a short mint.
pub fn named(mint: &Address, accounts: &[AccountView]) -> String {
    for a in accounts {
        if a.owned_by(&crate::ID) && a.data_len() == state::ASSET_LEN {
            if let Ok(rec) = asset_of(a, mint) {
                return asset_symbol(&rec);
            }
        }
    }
    asset_name(mint)
}
pub fn asset_symbol(a: &Asset) -> String {
    if a.symbol.is_empty() { asset_name(&a.mint) } else { a.symbol.clone() }
}

/// `create_program_address(seeds ++ [bump])`, or `InvalidBump`.
pub fn derive(seeds: &[&[u8]], bump: u8) -> Result<Address, ProgramError> {
    let b = [bump];
    let mut all: [&[u8]; 5] = [&[]; 5];
    let n = seeds.len();
    all[..n].copy_from_slice(seeds);
    all[n] = &b;
    Address::create_program_address(&all[..n + 1], &crate::ID).map_err(|_| MutareError::InvalidBump.into())
}

/// The canonical PDA for `seeds`; `bump` must be the canonical one (so no second account can exist for the seeds).
pub fn derive_canonical(seeds: &[&[u8]], bump: u8) -> Result<Address, ProgramError> {
    let (address, canonical) = Address::find_program_address(seeds, &crate::ID);
    if bump != canonical {
        return Err(MutareError::InvalidBump.into());
    }
    Ok(address)
}

/// Creates `account` (signed by `signer`) with `space` bytes owned by `owner`, rent paid by `payer`. Works when
/// someone pre-funded the address, so nobody can block a coin, proposal or vote by sending lamports to it.
pub fn create_account(payer: &AccountView, account: &AccountView, space: usize, owner: &Address, signer: &[Signer]) -> ProgramResult {
    use pinocchio_system::instructions::{Allocate, Assign, CreateAccount, Transfer};
    let rent = Rent::get()?.try_minimum_balance(space)?;
    if account.lamports() == 0 {
        return CreateAccount { from: payer, to: account, lamports: rent, space: space as u64, owner }.invoke_signed(signer);
    }
    if !account.owned_by(&consts::SYSTEM_PROGRAM) || account.data_len() != 0 {
        return Err(MutareError::InvalidAccount.into());
    }
    let short = rent.saturating_sub(account.lamports());
    if short > 0 {
        Transfer { from: payer, to: account, lamports: short }.invoke()?;
    }
    Allocate { account, space: space as u64 }.invoke_signed(signer)?;
    Assign { account, owner }.invoke_signed(signer)
}

/// Checks the account is a Mutare account of `disc` with `len` bytes.
pub fn check_owned(account: &AccountView, disc: u8, len: usize) -> ProgramResult {
    if !account.owned_by(&crate::ID) || account.data_len() != len || account.try_borrow()?[0] != disc {
        return Err(MutareError::InvalidAccount.into());
    }
    Ok(())
}

pub fn expect(account: &AccountView, address: &Address) -> ProgramResult {
    if account.address() != address {
        return Err(MutareError::InvalidAccount.into());
    }
    Ok(())
}

/// Loads a coin and returns (mint, bump). The coin must sit at its canonical `["coin", mint]` address.
pub fn coin_of(coin: &AccountView) -> Result<(Address, u8), ProgramError> {
    check_owned(coin, state::COIN_DISC, state::COIN_LEN)?;
    let d = coin.try_borrow()?;
    let mint = Address::new_from_array(state::read_32(&d, state::coin::MINT));
    let bump = d[state::coin::BUMP];
    if derive(&[state::COIN_SEED, mint.as_ref()], bump)? != *coin.address() {
        return Err(MutareError::InvalidAccount.into());
    }
    Ok((mint, bump))
}

/// The book slot of `asset` in the coin, if it has one.
fn book_slot(d: &[u8], asset: &Address) -> Option<usize> {
    (0..state::coin::BOOK_SLOTS).find(|&i| d[state::book_asset(i)] == *asset.as_array())
}
/// Reads a coin's per-asset book (state::coin::RESERVED_BY or POT_BY); zero for an asset with no slot.
pub fn book(coin: &AccountView, base: usize, asset: &Address) -> Result<u64, ProgramError> {
    let d = coin.try_borrow()?;
    Ok(book_slot(&d, asset).map_or(0, |i| state::read_u64(&d, state::slot(base, i))))
}
/// Writes a coin's per-asset book. An asset without a slot takes a free one (both books zero); when all 4 hold
/// something for other assets, `BooksFull` (the old assets' rewards must be claimed or spent first).
pub fn set_book(coin: &mut AccountView, base: usize, asset: &Address, v: u64) -> ProgramResult {
    let mut d = coin.try_borrow_mut()?;
    let i = match book_slot(&d, asset) {
        Some(i) => i,
        None if v == 0 => return Ok(()),
        None => {
            let free = (0..state::coin::BOOK_SLOTS)
                .find(|&i| {
                    state::read_u64(&d, state::slot(state::coin::RESERVED_BY, i)) == 0
                        && state::read_u64(&d, state::slot(state::coin::POT_BY, i)) == 0
                })
                .ok_or(MutareError::BooksFull)?;
            d[state::book_asset(free)].copy_from_slice(asset.as_ref());
            free
        }
    };
    state::write_u64(&mut d, state::slot(base, i), v);
    Ok(())
}

/// A pair asset from the on-chain asset list (`["asset", mint]`).
pub struct Asset {
    pub mint: Address,
    pub enabled: bool,
    pub decimals: u8,
    pub is_2022: bool,
    /// The price source (None = launch only): a Pyth feed id, or the reference Raydium pool's address (see `kind`).
    pub feed: Option<[u8; 32]>,
    /// state::PRICE_PYTH or state::PRICE_RAYDIUM.
    pub kind: u8,
    pub ref_price: u128,
    pub ref_at: i64,
    pub symbol: String,
}
/// Loads the asset record of `mint` (must sit at its canonical `["asset", mint]` address).
pub fn asset_of(account: &AccountView, mint: &Address) -> Result<Asset, ProgramError> {
    check_owned(account, state::ASSET_DISC, state::ASSET_LEN).map_err(|_| MutareError::InvalidPoolAsset)?;
    let d = account.try_borrow()?;
    if state::read_32(&d, state::asset::MINT) != *mint.as_array()
        || derive(&[state::ASSET_SEED, mint.as_ref()], d[state::asset::BUMP])? != *account.address()
    {
        return Err(MutareError::InvalidPoolAsset.into());
    }
    let feed = state::read_32(&d, state::asset::FEED);
    let n = (d[state::asset::SYMBOL_LEN] as usize).min(10);
    Ok(Asset {
        mint: *mint,
        enabled: d[state::asset::ENABLED] == 1,
        decimals: d[state::asset::DECIMALS],
        is_2022: d[state::asset::IS_2022] == 1,
        feed: if feed == [0u8; 32] { None } else { Some(feed) },
        kind: d[state::asset::PRICE_KIND],
        ref_price: state::read_u128(&d, state::asset::REF_PRICE),
        ref_at: state::read_i64(&d, state::asset::REF_AT),
        symbol: String::from_utf8_lossy(&d[state::asset::SYMBOL.start..state::asset::SYMBOL.start + n]).into_owned(),
    })
}

/// The share multiplier of a Token-2022 mint with the scaled-UI-amount extension (tokenized stocks: one raw token
/// is `multiplier` shares after splits / dividends), else 1. Pyth prices a SHARE.
pub fn ui_multiplier(mint: &AccountView) -> Result<f64, ProgramError> {
    if !mint.owned_by(&consts::TOKEN_2022_PROGRAM) || mint.data_len() <= 166 {
        return Ok(1.0);
    }
    let d = mint.try_borrow()?;
    let mut o = 166; // 82 mint + padding to 165 + account type byte
    while o + 4 <= d.len() {
        let ty = u16::from_le_bytes([d[o], d[o + 1]]);
        let len = u16::from_le_bytes([d[o + 2], d[o + 3]]) as usize;
        let v = o + 4;
        if v + len > d.len() {
            break;
        }
        if ty == consts::EXT_SCALED_UI_AMOUNT && len >= 56 {
            let f = |at: usize| f64::from_le_bytes(d[v + at..v + at + 8].try_into().unwrap());
            let effective = i64::from_le_bytes(d[v + 40..v + 48].try_into().unwrap());
            let m = if now()? >= effective { f(48) } else { f(32) };
            return if m.is_finite() && m > 0.0 { Ok(m) } else { Err(MutareError::BadPrice.into()) };
        }
        if ty == 0 {
            break;
        }
        o = v + len;
    }
    Ok(1.0)
}

/// The sqrt price (Q64.64) a launch pool against `a` must start at: START_MCAP_LAMPORTS for the whole supply,
/// converted with the asset's reference price (lamports per 10^decimals raw units, x1e6).
pub fn start_sqrt_price(a: &Asset) -> Result<u128, ProgramError> {
    if a.ref_price == 0 || now()? - a.ref_at > consts::MAX_REF_PRICE_AGE_SECS {
        return Err(MutareError::BadPrice.into());
    }
    let lamports_per_unit = a.ref_price as f64 / 1e6 / 10f64.powi(a.decimals as i32);
    let price = (consts::START_MCAP_LAMPORTS as f64 / consts::SUPPLY as f64) / lamports_per_unit; // B units per A unit
    let sqrt = price.sqrt() * 18_446_744_073_709_551_616.0;
    if !sqrt.is_finite() || sqrt < consts::MIN_SQRT_PRICE as f64 || sqrt >= consts::MAX_SQRT_PRICE as f64 {
        return Err(MutareError::BadPrice.into());
    }
    Ok(sqrt as u128)
}
/// Refuses while a pool move is in progress (fees and the pot stay put until the coin has its new pool).
pub fn no_move(coin: &AccountView) -> ProgramResult {
    if coin.try_borrow()?[state::coin::MOVE_STAGE] != state::MOVE_NONE {
        return Err(MutareError::MoveInProgress.into());
    }
    Ok(())
}

/// Seeds the coin PDA signs with.
pub struct CoinSigner {
    mint: [u8; 32],
    bump: [u8; 1],
}
impl CoinSigner {
    pub fn new(mint: &Address, bump: u8) -> Self {
        Self { mint: *mint.as_array(), bump: [bump] }
    }
    pub fn seeds(&self) -> [Seed<'_>; 3] {
        [Seed::from(state::COIN_SEED), Seed::from(&self.mint[..]), Seed::from(&self.bump[..])]
    }
}

/// Loads a proposal of `coin` and returns (round, index, vault address).
pub fn proposal_of(proposal: &AccountView, coin: &Address) -> Result<(u64, u32), ProgramError> {
    if check_owned(proposal, state::PROPOSAL_DISC, state::PROPOSAL_LEN).is_err()
        && check_owned(proposal, state::PROPOSAL_DISC, state::PROPOSAL_LEN_LOCKED).is_err()
    {
        check_owned(proposal, state::PROPOSAL_DISC, state::PROPOSAL_LEN_V1)?;
    }
    let d = proposal.try_borrow()?;
    if state::read_32(&d, state::proposal::COIN) != *coin.as_array() {
        return Err(MutareError::InvalidAccount.into());
    }
    let round = state::read_u64(&d, state::proposal::ROUND);
    let index = state::read_u32(&d, state::proposal::INDEX);
    if derive(&[state::PROPOSAL_SEED, coin.as_ref(), &round.to_le_bytes(), &index.to_le_bytes()], d[state::proposal::BUMP])?
        != *proposal.address()
    {
        return Err(MutareError::InvalidAccount.into());
    }
    Ok((round, index))
}

/// SPL Token / Token-2022 account fields (layout: mint 0..32, owner 32..64, amount 64..72).
pub fn token_account(account: &AccountView) -> Result<(Address, Address, u64), ProgramError> {
    let len = account.data_len();
    if !(account.owned_by(&consts::TOKEN_PROGRAM) && len == 165) && !(account.owned_by(&consts::TOKEN_2022_PROGRAM) && len >= 165) {
        return Err(MutareError::InvalidAccount.into());
    }
    let d = account.try_borrow()?;
    Ok((
        Address::new_from_array(state::read_32(&d, 0..32)),
        Address::new_from_array(state::read_32(&d, 32..64)),
        state::read_u64(&d, 64..72),
    ))
}

/// SPL mint supply (layout: supply at 36..44).
pub fn mint_supply(mint: &AccountView) -> Result<u64, ProgramError> {
    if !mint.owned_by(&consts::TOKEN_PROGRAM) || mint.data_len() != 82 {
        return Err(MutareError::InvalidAccount.into());
    }
    Ok(state::read_u64(&mint.try_borrow()?, 36..44))
}

/// The associated token account of `owner` for `mint` (SPL Token).
pub fn ata(owner: &Address, mint: &Address) -> Address {
    ata_with(owner, mint, &consts::TOKEN_PROGRAM)
}

/// The associated token account of `owner` for `mint` under `token_program` (SPL Token or Token-2022).
pub fn ata_with(owner: &Address, mint: &Address, token_program: &Address) -> Address {
    Address::find_program_address(&[owner.as_ref(), token_program.as_ref(), mint.as_ref()], &consts::ATA_PROGRAM).0
}

/// The token program that owns `mint` (SPL Token or Token-2022), checked against the program account passed.
pub fn mint_program(mint: &AccountView, program: &AccountView) -> Result<bool, ProgramError> {
    let is_2022 = program.address() == &consts::TOKEN_2022_PROGRAM;
    if !(is_2022 || program.address() == &consts::TOKEN_PROGRAM) || !mint.owned_by(program.address()) || mint.data_len() < 82 {
        return Err(MutareError::InvalidAccount.into());
    }
    Ok(is_2022)
}

pub fn mint_decimals(mint: &AccountView) -> Result<u8, ProgramError> {
    Ok(mint.try_borrow()?[44])
}

/// The coin's pair asset and whether it is a Token-2022 mint.
pub fn quote_of(coin: &AccountView) -> Result<(Address, bool), ProgramError> {
    let d = coin.try_borrow()?;
    Ok((Address::new_from_array(state::read_32(&d, state::coin::QUOTE)), d[state::coin::QUOTE_IS_2022] == 1))
}

pub fn token_program_id(is_2022: bool) -> Address {
    if is_2022 { consts::TOKEN_2022_PROGRAM } else { consts::TOKEN_PROGRAM }
}

/// A fully verified Pyth price for feed id `feed_id`: (price, exponent). The account must be a Pyth receiver
/// PriceUpdateV2 for the asset's feed, Full verification, no older than MAX_PRICE_AGE_SECS, confidence within
/// MAX_PRICE_CONF_BPS. Anyone may post such an account; the receiver only writes it from a Wormhole-verified update.
pub fn pyth_price(feed: &AccountView, feed_id: &[u8; 32]) -> Result<(i64, i32), ProgramError> {
    if !feed.owned_by(&consts::PYTH_RECEIVER) {
        return Err(MutareError::BadPrice.into());
    }
    let d = feed.try_borrow()?;
    if d.len() < 8 + 32 + 2 + 84 || d[..8] != consts::PRICE_UPDATE_DISCRIMINATOR || d[40] != 1 {
        return Err(MutareError::BadPrice.into()); // 1 = VerificationLevel::Full (no extra byte)
    }
    let o = 41;
    if d[o..o + 32] != *feed_id {
        return Err(MutareError::BadPrice.into());
    }
    let price = i64::from_le_bytes(d[o + 32..o + 40].try_into().unwrap());
    let conf = u64::from_le_bytes(d[o + 40..o + 48].try_into().unwrap());
    let expo = i32::from_le_bytes(d[o + 48..o + 52].try_into().unwrap());
    let published = i64::from_le_bytes(d[o + 52..o + 60].try_into().unwrap());
    if price <= 0
        || now()? - published > consts::MAX_PRICE_AGE_SECS
        || (conf as u128) * 10_000 > (price as u128) * consts::MAX_PRICE_CONF_BPS as u128
    {
        return Err(MutareError::BadPrice.into());
    }
    Ok((price, expo))
}

/// A Raydium CLMM pool's (mint_0, mint_1, observation account).
pub fn raydium_pool(pool: &AccountView) -> Result<(Address, Address, Address), ProgramError> {
    if !pool.owned_by(&consts::RAYDIUM_CLMM) {
        return Err(MutareError::BadPrice.into());
    }
    let d = pool.try_borrow()?;
    if d.len() < 235 || d[..8] != consts::RAYDIUM_POOL_DISCRIMINATOR {
        return Err(MutareError::BadPrice.into());
    }
    let a = |o: usize| Address::new_from_array(d[o..o + 32].try_into().unwrap());
    Ok((a(73), a(105), a(201)))
}

/// 1.0001^tick: the price at a CLMM tick (integer power, then 1 + x + x^2/2 for the fractional part: error < 1e-12).
fn tick_price(tick: f64) -> f64 {
    let n = tick as i32;
    let x = (tick - n as f64) * 0.000_099_995_000_333_308_34; // ln(1.0001)
    1.0001f64.powi(n) * (1.0 + x + x * x / 2.0)
}

/// The average price of `asset` in its reference Raydium CLMM pool: raw units of the pool's quote (USDC or WSOL)
/// per raw unit of `asset`, over the TWAP_SECS that end at the pool's newest history record; and that quote mint.
/// Only records written by earlier transactions count (a swap records the tick that held BEFORE it, and at most one
/// record per 15 s), so a price pushed inside this transaction changes nothing; holding a false price costs the
/// pusher the whole window against arbitrage. Refused: a newest record older than MAX_TWAP_AGE_SECS (stale pool) or
/// a history that does not reach back the whole window.
pub fn raydium_twap(pool: &AccountView, observation: &AccountView, asset: &Address) -> Result<(f64, Address), ProgramError> {
    let (m0, m1, obs_key) = raydium_pool(pool)?;
    let (inverse, quote) = if m0 == *asset {
        (false, m1)
    } else if m1 == *asset {
        (true, m0)
    } else {
        return Err(MutareError::BadPrice.into());
    };
    if (quote != consts::USDC && quote != consts::WSOL) || observation.address() != &obs_key || !observation.owned_by(&consts::RAYDIUM_CLMM) {
        return Err(MutareError::BadPrice.into());
    }
    const N: usize = 100;
    const LEN: usize = 44; // block_timestamp u32, tick_cumulative i64, padding [u64; 4]
    let d = observation.try_borrow()?;
    if d.len() < 51 + N * LEN || d[..8] != consts::RAYDIUM_OBSERVATION_DISCRIMINATOR || d[19..51] != *pool.address().as_array() {
        return Err(MutareError::BadPrice.into());
    }
    let at = |i: usize| {
        let o = 51 + LEN * i;
        (u32::from_le_bytes(d[o..o + 4].try_into().unwrap()), i64::from_le_bytes(d[o + 4..o + 12].try_into().unwrap()))
    };
    let newest = u16::from_le_bytes([d[17], d[18]]) as usize;
    if newest >= N {
        return Err(MutareError::BadPrice.into());
    }
    let (t_new, c_new) = at(newest);
    if t_new == 0 || now()? - t_new as i64 > consts::MAX_TWAP_AGE_SECS {
        return Err(MutareError::BadPrice.into());
    }
    let start = t_new.checked_sub(consts::TWAP_SECS).ok_or(MutareError::BadPrice)?;
    // The last record at or before the window's start, and the record after it (the tick between them is constant).
    let (mut old, mut next): (Option<(u32, i64)>, Option<(u32, i64)>) = (None, None);
    for i in 0..N {
        let (t, c) = at(i);
        if t != 0 && t <= start && old.map_or(true, |(ot, _)| t > ot) {
            old = Some((t, c));
        }
    }
    let (t_old, c_old) = old.ok_or(MutareError::BadPrice)?;
    for i in 0..N {
        let (t, c) = at(i);
        if t > t_old && next.map_or(true, |(nt, _)| t < nt) {
            next = Some((t, c));
        }
    }
    let (t_next, c_next) = next.ok_or(MutareError::BadPrice)?;
    let held = c_next.wrapping_sub(c_old) as f64 / (t_next - t_old) as f64;
    let avg = (c_new.wrapping_sub(c_old) as f64 - held * (start - t_old) as f64) / consts::TWAP_SECS as f64;
    Ok((tick_price(if inverse { -avg } else { avg }), quote))
}

/// USD per raw unit of a pair asset, from its price source. Pyth: `price_account` is the asset's PriceUpdateV2
/// (a tokenized stock's share multiplier applies: Pyth prices a share). Raydium: `price_account` is its reference
/// pool, followed in `extra` by the pool's observation account and the Pyth price of the pool's quote (USDC/USD or
/// SOL/USD); the pool trades the token itself, so no multiplier. Returns the value and how many `extra` it used.
pub fn usd_per_raw(asset: &Asset, mint: &AccountView, price_account: &AccountView, extra: &[AccountView]) -> Result<(f64, usize), ProgramError> {
    let source = asset.feed.ok_or(MutareError::InvalidPoolAsset)?;
    match asset.kind {
        state::PRICE_PYTH => {
            let (price, expo) = pyth_price(price_account, &source)?;
            Ok((price as f64 * 10f64.powi(expo - mint_decimals(mint)? as i32) * ui_multiplier(mint)?, 0))
        }
        state::PRICE_RAYDIUM => {
            if price_account.address().as_array() != &source {
                return Err(MutareError::BadPrice.into());
            }
            let [observation, quote_price, ..] = extra else {
                return Err(ProgramError::NotEnoughAccountKeys);
            };
            let (in_quote, quote) = raydium_twap(price_account, observation, &asset.mint)?;
            let (feed, decimals) = if quote == consts::USDC { (consts::USDC_USD_FEED, 6) } else { (consts::SOL_USD_FEED, 9) };
            let (price, expo) = pyth_price(quote_price, &feed)?;
            Ok((in_quote * price as f64 * 10f64.powi(expo - decimals), 2))
        }
        _ => Err(MutareError::InvalidPoolAsset.into()),
    }
}

/// Only the launchpad's crank may run the steps of a pool move.
/// A pool move step: the crank any time; any signer once `after` seconds have passed since the move passed (the move
/// set COOLDOWN_UNTIL = passed + REPOOL_COOLDOWN_SECS).
pub fn check_mover(caller: &AccountView, coin: &AccountView, after: i64) -> ProgramResult {
    if !caller.is_signer() {
        return Err(MutareError::NotCrank.into());
    }
    if caller.address() == &consts::CRANK {
        return Ok(());
    }
    let passed = state::read_i64(&coin.try_borrow()?, state::coin::COOLDOWN_UNTIL) - consts::REPOOL_COOLDOWN_SECS;
    if now()? < passed + after {
        return Err(MutareError::NotCrank.into());
    }
    Ok(())
}
/// Like `set_book`, but a full book is not an error: Ok(false), nothing written (the amount simply stays unbooked in
/// the fee account, where the next winning round's reward finds it).
pub fn try_set_book(coin: &mut AccountView, base: usize, asset: &Address, v: u64) -> Result<bool, ProgramError> {
    match set_book(coin, base, asset, v) {
        Ok(()) => Ok(true),
        Err(ProgramError::Custom(c)) if c == MutareError::BooksFull as u32 => Ok(false),
        Err(e) => Err(e),
    }
}

/// The DAMM v2 customizable pool of (mint, target) must not exist: a pool move opens exactly that pool.
pub fn pair_unused(cpool: &AccountView, mint: &Address, target: &[u8; 32]) -> ProgramResult {
    let m = *mint.as_array();
    let (hi, lo) = if m > *target { (m, *target) } else { (*target, m) };
    let (want, _) = Address::find_program_address(&[b"cpool", &hi, &lo], &consts::DAMM_V2);
    expect(cpool, &want)?;
    if cpool.lamports() > 0 || cpool.data_len() > 0 {
        return Err(MutareError::PairUsedBefore.into());
    }
    Ok(())
}

/// A pool move is one transaction: the withdraw must be followed, in the same transaction, by this program's
/// `repool_create` of the same coin (and so its swap in between: the create needs the SWAPPED stage). The coin's
/// liquidity is never left in the agent, and the emptied old pool's price never matters.
pub fn move_is_atomic(sysvar_ixs: &AccountView, coin: &Address) -> ProgramResult {
    use pinocchio::sysvars::instructions::{Instructions, INSTRUCTIONS_ID};
    expect(sysvar_ixs, &INSTRUCTIONS_ID)?;
    let ixs = Instructions::try_from(&*sysvar_ixs)?;
    let here = ixs.load_current_index() as usize;
    for i in here + 1..ixs.num_instructions() {
        let ix = ixs.load_instruction_at(i)?;
        if ix.get_program_id() == &crate::ID
            && ix.get_instruction_data().first() == Some(&crate::tag::REPOOL_CREATE)
            && ix.num_account_metas() > 1
            && ix.get_instruction_account_at(1)?.key == *coin
        {
            return Ok(());
        }
    }
    Err(MutareError::MoveNotAtomic.into())
}

pub fn check_crank(crank: &AccountView) -> ProgramResult {
    if !crank.is_signer() || crank.address() != &consts::CRANK {
        return Err(MutareError::NotCrank.into());
    }
    Ok(())
}

/// The coin's agent (`["agent", mint]`), with the bump stored at registration.
pub fn agent_of(coin: &AccountView, mint: &Address) -> Result<(Address, u8), ProgramError> {
    let bump = coin.try_borrow()?[state::coin::AGENT_BUMP];
    Ok((derive(&[state::AGENT_SEED, mint.as_ref()], bump)?, bump))
}

pub struct AgentSigner {
    mint: [u8; 32],
    bump: [u8; 1],
}
impl AgentSigner {
    pub fn new(mint: &Address, bump: u8) -> Self {
        Self { mint: *mint.as_array(), bump: [bump] }
    }
    pub fn seeds(&self) -> [Seed<'_>; 3] {
        [Seed::from(state::AGENT_SEED), Seed::from(&self.mint[..]), Seed::from(&self.bump[..])]
    }
}

pub fn now() -> Result<i64, ProgramError> {
    Ok(Clock::get()?.unix_timestamp)
}
pub fn slot() -> Result<u64, ProgramError> {
    Ok(Clock::get()?.slot)
}
/// A proposal of a round that is still open: one made with the vote-check fields (not an older layout).
pub fn check_current(proposal: &AccountView) -> ProgramResult {
    if proposal.data_len() != state::PROPOSAL_LEN {
        return Err(MutareError::InvalidAccount.into());
    }
    Ok(())
}
/// What a vote's token account holds now for `voter`, of `mint`: a closed account, or one that is no longer the
/// voter's account of the coin, holds 0.
pub fn held_by(token: &AccountView, mint: &Address, voter: &[u8; 32]) -> u64 {
    if token.lamports() == 0 || !(token.owned_by(&consts::TOKEN_PROGRAM) || token.owned_by(&consts::TOKEN_2022_PROGRAM)) {
        return 0;
    }
    match token_account(token) {
        Ok((m, o, a)) if m == *mint && o.as_array() == voter => a,
        _ => 0,
    }
}

/// Moves all lamports to `to` and closes `account`.
pub fn close_to(account: &mut AccountView, to: &mut AccountView) -> ProgramResult {
    let lamports = account.lamports();
    to.set_lamports(to.lamports().checked_add(lamports).ok_or(ProgramError::ArithmeticOverflow)?);
    account.set_lamports(0);
    account.close()
}

/// Reads a length-prefixed (u8) string of at most `max` bytes, at least 1 unless `allow_empty`.
pub fn take_str<'a>(data: &'a [u8], off: &mut usize, max: usize, allow_empty: bool) -> Result<&'a [u8], ProgramError> {
    let len = *data.get(*off).ok_or(MutareError::InvalidInstructionData)? as usize;
    if len > max || (len == 0 && !allow_empty) {
        return Err(MutareError::InvalidMetadata.into());
    }
    let s = data.get(*off + 1..*off + 1 + len).ok_or(MutareError::InvalidInstructionData)?;
    if core::str::from_utf8(s).is_err() {
        return Err(MutareError::InvalidMetadata.into());
    }
    *off += 1 + len;
    Ok(s)
}

pub fn take<'a, const N: usize>(data: &'a [u8], off: &mut usize) -> Result<&'a [u8; N], ProgramError> {
    let s = data.get(*off..*off + N).ok_or(MutareError::InvalidInstructionData)?;
    *off += N;
    s.try_into().map_err(|_| MutareError::InvalidInstructionData.into())
}

pub fn take_u64(data: &[u8], off: &mut usize) -> Result<u64, ProgramError> {
    Ok(u64::from_le_bytes(*take::<8>(data, off)?))
}

pub fn take_u8(data: &[u8], off: &mut usize) -> Result<u8, ProgramError> {
    Ok(take::<1>(data, off)?[0])
}

pub fn done(data: &[u8], off: usize) -> ProgramResult {
    if off != data.len() {
        return Err(MutareError::InvalidInstructionData.into());
    }
    Ok(())
}
