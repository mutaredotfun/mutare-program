//! `register_pool` (permissionless, in the launch transaction): binds a coin to its Meteora DAMM v2 pool, once. The
//! pool must be a real DAMM v2 pool of this coin against an enabled asset of the on-chain asset list (wSOL, a stock,
//! ...), created with the coin PDA as CREATOR (so the launch liquidity position is the coin's, and only Mutare can sign
//! for it), on Mutare's launch terms - a start price worth START_MCAP_LAMPORTS for the supply (exactly
//! START_SQRT_PRICE against wSOL; against another asset, converted with its reference price, within
//! START_PRICE_TOLERANCE_BPS), full range above it, the launch tax (99% in the launch block, 1% after), fees in the
//! pair asset - and holding at least MIN_POOL_BPS of the supply.
//!
//! Every unit of the pool's liquidity must be in the coin's own position (its NFT held by the coin PDA): a launch that
//! adds the supply through a second position of the dev's could pull it back out later. Liquidity added after the
//! launch is anyone's own business; at launch the pool is the coin's alone.
//!
//! The tax-free dev buy: the dev may open the pool ABOVE the start price, with their SOL as the pool's SOL side. That
//! is exactly the pool's state after buying along its own curve from the start price - so the dev pays the curve price,
//! no launch tax, and keeps the tokens the pool did not take, in their own wallet: at most DEV_BUY_MAX_BPS of the
//! supply. Anything more has to come from the pool, at the launch tax (99% in the launch block). The transaction gets
//! a public memo of the dev buy.
//!
//! Accounts: 0 coin [writable], 1 DAMM v2 pool, 2 the pool's token A vault, 3 SPL Memo program, 4 the pair asset's
//!           record (`["asset", asset_mint]`), 5 the coin's DAMM v2 position (`["position", nft_mint]`),
//!           6 its position NFT account (`["position_nft_account", nft_mint]`, held by the coin PDA).
//! Data:     none.

use pinocchio::{error::ProgramError, AccountView, ProgramResult};

use crate::{
    consts::{self, damm_pool, damm_position},
    error::MutareError,
    state, util,
};

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
    util::log("Instruction: RegisterPool");
    let [coin, pool, a_vault, memo_program, asset, position, nft_account, ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    util::done(data, 0)?;
    let (mint_addr, _) = util::coin_of(coin)?;
    if coin.try_borrow()?[state::coin::POOL] != [0u8; 32] {
        return Err(MutareError::AlreadyRegistered.into());
    }
    if !pool.owned_by(&consts::DAMM_V2) || pool.data_len() < damm_pool::LEN {
        return Err(MutareError::InvalidPool.into());
    }
    let quote = pinocchio::Address::new_from_array(state::read_32(&pool.try_borrow()?, damm_pool::TOKEN_B_MINT));
    let a = util::asset_of(asset, &quote)?;
    if !a.enabled {
        return Err(MutareError::InvalidPoolAsset.into());
    }
    {
        let p = pool.try_borrow()?;
        if state::read_32(&p, damm_pool::CREATOR) != *coin.address().as_array()
            || state::read_32(&p, damm_pool::TOKEN_A_MINT) != *mint_addr.as_array()
            || state::read_32(&p, damm_pool::TOKEN_A_VAULT) != *a_vault.address().as_array()
        {
            return Err(MutareError::InvalidPool.into());
        }
        let u128_at = |r: core::ops::Range<usize>| u128::from_le_bytes(p[r].try_into().unwrap());
        let start = u128_at(damm_pool::SQRT_MIN_PRICE);
        let start_ok = if quote == consts::WSOL {
            start == consts::START_SQRT_PRICE
        } else {
            // sqrt price within half the price tolerance <=> price within the tolerance (to first order)
            let want = util::start_sqrt_price(&a)?;
            let diff = start.abs_diff(want);
            diff.saturating_mul(20_000) <= want.saturating_mul(consts::START_PRICE_TOLERANCE_BPS as u128)
        };
        if !start_ok
            || u128_at(damm_pool::SQRT_MAX_PRICE) != consts::MAX_SQRT_PRICE
            || state::read_u64(&p, damm_pool::FEE_CLIFF) != consts::LAUNCH_CLIFF_FEE
            || p[damm_pool::FEE_MODE] != consts::LAUNCH_FEE_MODE
            || u16::from_le_bytes(p[damm_pool::FEE_PERIODS].try_into().unwrap()) != consts::LAUNCH_FEE_PERIODS
            || state::read_u64(&p, damm_pool::FEE_FREQUENCY) != consts::LAUNCH_FEE_PERIOD_SLOTS
            || state::read_u64(&p, damm_pool::FEE_REDUCTION) != consts::LAUNCH_FEE_REDUCTION
            || p[damm_pool::ACTIVATION_TYPE] != 0
            || p[damm_pool::COLLECT_FEE_MODE] != 1
            // no dynamic fee on top, trading open now (not a later activation slot), pool enabled
            || p[damm_pool::DYNAMIC_FEE_INITIALIZED] != 0
            || state::read_u64(&p, damm_pool::ACTIVATION_POINT) > util::slot()?
            || p[damm_pool::POOL_STATUS] != 0
        {
            return Err(MutareError::BadLaunchTerms.into());
        }
    }
    // The whole pool's liquidity is the coin's position: its NFT is held by the coin PDA, and its liquidity is all
    // the pool has.
    if !position.owned_by(&consts::DAMM_V2) || position.data_len() < damm_position::LIQUIDITY_LEN {
        return Err(MutareError::PoolNotCoins.into());
    }
    {
        let q = position.try_borrow()?;
        if q[..8] != consts::DAMM_POSITION_DISCRIMINATOR || state::read_32(&q, damm_position::POOL) != *pool.address().as_array() {
            return Err(MutareError::PoolNotCoins.into());
        }
        let (nft_mint, nft_owner, nft_amount) = util::token_account(nft_account)?;
        if !nft_account.owned_by(&consts::TOKEN_2022_PROGRAM)
            || *nft_mint.as_array() != state::read_32(&q, damm_position::NFT_MINT)
            || nft_owner != *coin.address()
            || nft_amount != 1
        {
            return Err(MutareError::PoolNotCoins.into());
        }
        let mine = state::read_u128(&q, damm_position::UNLOCKED_LIQUIDITY)
            .checked_add(state::read_u128(&q, damm_position::VESTED_LIQUIDITY))
            .and_then(|x| x.checked_add(state::read_u128(&q, damm_position::LOCKED_LIQUIDITY)))
            .ok_or(ProgramError::ArithmeticOverflow)?;
        let p = pool.try_borrow()?;
        let all = state::read_u128(&p, damm_pool::LIQUIDITY);
        if all == 0 || mine != all {
            return Err(MutareError::PoolNotCoins.into());
        }
        // The coins that liquidity holds, from the curve (L / sqrt_price - L / sqrt_max, Q64.64, within a unit): tokens
        // merely sent to the vault are not the position's and do not count.
        let (s, s_max) = (state::read_u128(&p, damm_pool::SQRT_PRICE), state::read_u128(&p, damm_pool::SQRT_MAX_PRICE));
        let held = if s == 0 { 0 } else { (mine / s).saturating_sub(mine / s_max).saturating_add(2) };
        if held * 10_000 < (consts::SUPPLY as u128) * consts::MIN_POOL_BPS as u128 {
            return Err(MutareError::PoolUnderfunded.into());
        }
    }
    let in_pool = util::token_account(a_vault)?.2;
    if (in_pool as u128) * 10_000 < (consts::SUPPLY as u128) * consts::MIN_POOL_BPS as u128 {
        return Err(MutareError::PoolUnderfunded.into());
    }
    let dev_buy = consts::SUPPLY - in_pool.min(consts::SUPPLY);
    let pair = util::asset_symbol(&a);
    let text = if dev_buy == 0 {
        format!(brand!("launched against {} with no dev buy. The whole supply is in the pool."), pair)
    } else {
        format!(
            brand!("launched against {}. The dev bought {}% of the supply ({} tokens) at launch, tax-free at the curve's starting price (max {}%)."),
            pair,
            util::pct(dev_buy, consts::SUPPLY),
            util::tokens(dev_buy),
            consts::DEV_BUY_MAX_BPS / 100
        )
    };
    util::memo(memo_program, &text)?;

    let (_, agent_bump) = pinocchio::Address::find_program_address(&[state::AGENT_SEED, mint_addr.as_ref()], &crate::ID);
    let mut d = coin.try_borrow_mut()?;
    d[state::coin::POOL].copy_from_slice(pool.address().as_ref());
    d[state::coin::QUOTE].copy_from_slice(quote.as_ref());
    d[state::coin::QUOTE_IS_2022] = a.is_2022 as u8;
    d[state::coin::QUOTE_MOVABLE] = a.feed.is_some() as u8;
    d[state::coin::AGENT_BUMP] = agent_bump;
    Ok(())
}
