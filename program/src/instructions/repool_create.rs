//! `repool_create` (crank, step 3 of a pool move): opens the coin's new Meteora DAMM v2 pool against the new asset
//! from everything the agent holds, with the coin PDA as creator again (so the new liquidity position is the coin's),
//! a flat 1% fee and fees collected in the new asset. The crank chooses the opening price and liquidity, and the
//! program refuses the pool unless it took at least (100% - REPOOL_MAX_LEFTOVER_BPS) of BOTH sides: a pool opened at
//! a price that does not match what was withdrawn and swapped leaves one side behind. Leftover coins are burned. The
//! crank lends the agent the rent and gets back whatever is left of it. The move is then complete.
//!
//! The new pool keeps the OLD pool's shape: its lower price bound sits in the same proportion to its opening price
//! as the old pool's did (a launch pool's liquidity only starts at the launch price). With the same coins and the
//! swapped pair asset, the coin then opens at the same value in the new asset. A full-range pool would take the same
//! amounts at a far lower price (every coin in the pool sellable at any price) and wipe out the holders.
//!
//! Accounts: 0 crank [signer, writable], 1 coin [writable], 2 agent [writable], 3 position NFT mint [signer, writable],
//!           4 position NFT account [writable], 5 DAMM v2 pool authority, 6 new pool [writable], 7 position [writable],
//!           8 mint [writable], 9 new asset mint, 10 token A vault [writable], 11 token B vault [writable],
//!           12 agent's coin account [writable], 13 agent's new-asset account [writable], 14 token program,
//!           15 new asset token program, 16 Token-2022 program, 17 system program, 18 DAMM v2 event authority,
//!           19 DAMM v2 program, 20 SPL Memo program, 21 the old pool (the coin's current pool, emptied by the
//!           withdraw), then (mode 1 only) a public DAMM v2 config, then optionally token badge A and token
//!           badge B (for Token-2022 assets), then optionally the old and new assets' records (the memo names them by
//!           their symbols).
//! Data:     sqrt_price u128 (Q64.64), liquidity u128, mode u8: 0 = a customizable pool (one per pair: used the first
//!           time a coin is paired with an asset; `propose` refuses a move to a pair the coin had before), 1 = a pool
//!           from a public DAMM v2 config, ONLY as a way out when someone else created the pair's customizable pool
//!           after the vote passed (a config pool is full range, so it re-prices the coin). The config must be public,
//!           full price range, collect fees in token B only, and charge at most REPOOL_MAX_CONFIG_FEE.

use pinocchio::{
    cpi::{invoke_signed_with_bounds, Signer},
    error::ProgramError,
    instruction::{InstructionAccount, InstructionView},
    AccountView, Address, ProgramResult,
};

use crate::{
    consts::{self, damm_pool},
    cpi,
    error::MutareError,
    state,
    util::{self, AgentSigner},
};

const PARAMS_LEN: usize = 27 + 3 + 1 + 16 + 16 + 1 + 16 + 16 + 3;

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
    util::log("Instruction: PoolMoveCreate");
    if accounts.len() < 22 {
        return Err(ProgramError::NotEnoughAccountKeys);
    }
    let (fixed, rest) = accounts.split_at_mut(22);
    let [crank, coin, agent, nft_mint, nft_account, pool_authority, pool, position, mint, new_mint, a_vault, b_vault, agent_base, agent_new, token, new_program, token22, system, event_authority, damm, memo_program, old_pool] =
        fixed
    else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    let mut off = 0;
    let sqrt_price = u128::from_le_bytes(*util::take::<16>(data, &mut off)?);
    let liquidity = u128::from_le_bytes(*util::take::<16>(data, &mut off)?);
    let mode = util::take_u8(data, &mut off)?;
    util::done(data, off)?;
    let (config, badges): (Option<&AccountView>, &[AccountView]) = match mode {
        0 => (None, &rest[..]),
        1 => {
            let (c, b) = rest.split_first().ok_or(ProgramError::NotEnoughAccountKeys)?;
            (Some(c), b)
        }
        _ => return Err(MutareError::InvalidInstructionData.into()),
    };
    // Badges are DAMM accounts (or empty PDAs); asset records (owned by this program) come after them.
    let n_badges = badges.iter().take_while(|b| !b.owned_by(&crate::ID)).count();
    let badges = if n_badges >= 2 { &badges[..2] } else { &badges[..0] };
    util::check_crank(crank)?;
    let (mint_addr, _) = util::coin_of(coin)?;
    let target = {
        let c = coin.try_borrow()?;
        if c[state::coin::MOVE_STAGE] != state::MOVE_SWAPPED {
            return Err(MutareError::WrongMoveStage.into());
        }
        Address::new_from_array(state::read_32(&c, state::coin::MOVE_TO))
    };
    let (agent_addr, agent_bump) = util::agent_of(coin, &mint_addr)?;
    util::expect(agent, &agent_addr)?;
    util::expect(mint, &mint_addr)?;
    util::expect(new_mint, &target)?;
    let new_is_2022 = util::mint_program(new_mint, new_program)?;
    util::expect(token, &consts::TOKEN_PROGRAM)?;
    util::expect(token22, &consts::TOKEN_2022_PROGRAM)?;
    util::expect(system, &consts::SYSTEM_PROGRAM)?;
    util::expect(pool_authority, &consts::DAMM_POOL_AUTHORITY)?;
    util::expect(event_authority, &consts::DAMM_EVENT_AUTHORITY)?;
    util::expect(damm, &consts::DAMM_V2)?;
    util::expect(agent_base, &util::ata(&agent_addr, &mint_addr))?;
    util::expect(agent_new, &util::ata_with(&agent_addr, &target, new_program.address()))?;
    if let Some(cfg) = config {
        check_config(cfg)?;
    }
    // The old pool's shape: its lower price bound relative to its price (both sqrt, Q64.64). Removing all liquidity
    // does not move a DAMM pool's price.
    if coin.try_borrow()?[state::coin::POOL] != *old_pool.address().as_array() || !old_pool.owned_by(&consts::DAMM_V2) || old_pool.data_len() < damm_pool::LEN {
        return Err(MutareError::InvalidPool.into());
    }
    let (old_min, old_price) = {
        let p = old_pool.try_borrow()?;
        (u128::from_le_bytes(p[damm_pool::SQRT_MIN_PRICE].try_into().unwrap()), u128::from_le_bytes(p[damm_pool::SQRT_PRICE].try_into().unwrap()))
    };
    if old_price == 0 || old_min > old_price {
        return Err(MutareError::InvalidPool.into());
    }
    let sqrt_min = new_lower_bound(sqrt_price, old_min, old_price);
    if sqrt_min >= sqrt_price {
        return Err(MutareError::BadNewPool.into());
    }

    let base_before = util::token_account(agent_base)?.2;
    let new_before = util::token_account(agent_new)?.2;

    // The agent pays the new pool's rent with lamports the crank lends it.
    pinocchio_system::instructions::Transfer { from: crank, to: agent, lamports: consts::REPOOL_RENT_LAMPORTS }.invoke()?;

    let mut d = [0u8; 8 + PARAMS_LEN];
    let len = match config {
        None => {
            // initialize_customizable_pool: flat 1% fee, the old pool's shape, fees in token B (the new asset), live now.
            d[..8].copy_from_slice(&consts::DAMM_INIT_CUSTOMIZABLE);
            let mut o = 8;
            d[o..o + 8].copy_from_slice(&consts::REPOOL_FEE_NUMERATOR.to_le_bytes()); // cliff fee; no periods, no reduction
            o += 26;
            d[o] = 0; // base fee mode: time scheduler (static: zero periods)
            o += 1 + 3 + 1; // compounding fee bps 0, padding 0, dynamic fee None
            d[o..o + 16].copy_from_slice(&sqrt_min.to_le_bytes());
            o += 16;
            d[o..o + 16].copy_from_slice(&consts::MAX_SQRT_PRICE.to_le_bytes());
            o += 16 + 1; // has_alpha_vault false
            d[o..o + 16].copy_from_slice(&liquidity.to_le_bytes());
            o += 16;
            d[o..o + 16].copy_from_slice(&sqrt_price.to_le_bytes());
            o += 16;
            d[o] = 1; // activation type: timestamp
            d[o + 1] = 1; // collect fee mode: only token B
            o + 3 // activation point: None (now)
        }
        Some(_) => {
            // initialize_pool(liquidity, sqrt_price, activation_point None) on the config's terms.
            d[..8].copy_from_slice(&consts::DAMM_INIT_POOL);
            d[8..24].copy_from_slice(&liquidity.to_le_bytes());
            d[24..40].copy_from_slice(&sqrt_price.to_le_bytes());
            41
        }
    };
    let mut metas: Vec<InstructionAccount> = Vec::with_capacity(23);
    let mut infos: Vec<&AccountView> = Vec::with_capacity(23);
    let mut list: Vec<(&AccountView, bool, bool)> = Vec::with_capacity(23);
    list.push((coin, false, false));
    list.push((nft_mint, true, true));
    list.push((nft_account, true, false));
    list.push((agent, true, true));
    if let Some(cfg) = config {
        list.push((cfg, false, false));
    }
    list.push((pool_authority, false, false));
    list.push((pool, true, false));
    list.push((position, true, false));
    list.push((mint, false, false));
    list.push((new_mint, false, false));
    list.push((a_vault, true, false));
    list.push((b_vault, true, false));
    list.push((agent_base, true, false));
    list.push((agent_new, true, false));
    list.push((token, false, false));
    list.push((new_program, false, false));
    list.push((token22, false, false));
    list.push((system, false, false));
    list.push((event_authority, false, false));
    list.push((damm, false, false));
    for b in badges {
        list.push((b, false, false));
    }
    for (a, w, s) in list.iter() {
        metas.push(InstructionAccount::new(a.address(), *w, *s));
        infos.push(a);
    }
    let a = AgentSigner::new(&mint_addr, agent_bump);
    let seeds = a.seeds();
    let signer = [Signer::from(&seeds)];
    invoke_signed_with_bounds::<24, &AccountView>(
        &InstructionView { program_id: damm.address(), accounts: &metas, data: &d[..len] },
        &infos,
        &signer,
    )?;
    drop(list);

    // The new pool is the coin's (creator = the coin PDA) and took (almost) all of both sides.
    if !pool.owned_by(&consts::DAMM_V2) || pool.data_len() < damm_pool::LEN {
        return Err(MutareError::InvalidPool.into());
    }
    {
        let p = pool.try_borrow()?;
        if state::read_32(&p, damm_pool::CREATOR) != *coin.address().as_array()
            || state::read_32(&p, damm_pool::TOKEN_A_MINT) != *mint_addr.as_array()
            || state::read_32(&p, damm_pool::TOKEN_B_MINT) != *target.as_array()
        {
            return Err(MutareError::InvalidPool.into());
        }
    }
    let base_left = util::token_account(agent_base)?.2;
    let new_left = util::token_account(agent_new)?.2;
    let too_much = |left: u64, before: u64| (left as u128) * 10_000 > (before as u128) * consts::REPOOL_MAX_LEFTOVER_BPS as u128;
    if too_much(base_left, base_before) || too_much(new_left, new_before) {
        return Err(MutareError::BadNewPool.into());
    }
    if base_left > 0 {
        cpi::token_burn(token, agent_base, mint, agent, base_left, &signer)?;
    }

    // What is left of the lent rent goes back to the crank.
    let back = agent.lamports();
    if back > 0 {
        pinocchio_system::instructions::Transfer { from: agent, to: crank, lamports: back }.invoke_signed(&signer)?;
    }

    let (old_pool, old_quote) = {
        let c = coin.try_borrow()?;
        (Address::new_from_array(state::read_32(&c, state::coin::POOL)), Address::new_from_array(state::read_32(&c, state::coin::QUOTE)))
    };
    util::memo(
        memo_program,
        &format!(
            "Mutare: by holder vote, this token's liquidity moved from its {} pool {} to a new {} pool {} ({} tokens + the swapped {}).",
            util::named(&old_quote, rest),
            old_pool,
            util::named(&target, rest),
            pool.address(),
            util::tokens(base_before - base_left),
            util::named(&target, rest)
        ),
    )?;
    let mut c = coin.try_borrow_mut()?;
    c[state::coin::POOL].copy_from_slice(pool.address().as_ref());
    c[state::coin::QUOTE].copy_from_slice(target.as_ref());
    c[state::coin::QUOTE_IS_2022] = new_is_2022 as u8;
    c[state::coin::QUOTE_MOVABLE] = 1; // a pool move only targets assets with a Pyth feed
    c[state::coin::MOVE_TO].copy_from_slice(&[0u8; 32]);
    c[state::coin::MOVE_STAGE] = state::MOVE_NONE;
    let n = state::read_u32(&c, state::coin::POOL_MOVES) + 1;
    state::write_u32(&mut c, state::coin::POOL_MOVES, n);
    Ok(())
}

/// The new pool's lower sqrt price bound: `sqrt_price` scaled by the old pool's min/price ratio, never below DAMM's
/// minimum. (f64: the ratio needs no more than 53 bits; the crank computes the same expression.)
pub fn new_lower_bound(sqrt_price: u128, old_min: u128, old_price: u128) -> u128 {
    let b = (sqrt_price as f64 * (old_min as f64 / old_price as f64)) as u128;
    b.max(consts::MIN_SQRT_PRICE)
}

/// A public DAMM v2 config, static, full price range, fees in token B only, base fee at most REPOOL_MAX_CONFIG_FEE.
fn check_config(cfg: &AccountView) -> ProgramResult {
    if !cfg.owned_by(&consts::DAMM_V2) || cfg.data_len() != 328 {
        return Err(MutareError::InvalidPool.into());
    }
    let d = cfg.try_borrow()?;
    let o = 8;
    let cliff = state::read_u64(&d, o + 64..o + 72);
    let ok = d[..8] == consts::DAMM_CONFIG_DISCRIMINATOR
        && d[o + 32..o + 64] == [0u8; 32]
        && d[o + 193] == 1
        && d[o + 194] == 0
        && u128::from_le_bytes(d[o + 208..o + 224].try_into().unwrap()) == consts::MIN_SQRT_PRICE
        && u128::from_le_bytes(d[o + 224..o + 240].try_into().unwrap()) == consts::MAX_SQRT_PRICE
        && cliff <= consts::REPOOL_MAX_CONFIG_FEE;
    if !ok {
        return Err(MutareError::InvalidPool.into());
    }
    Ok(())
}
