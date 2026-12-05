//! `repool_withdraw` (crank, step 1 of a pool move): after a pool move PASSED, takes all of the coin's liquidity out of
//! its current DAMM v2 pool into the coin's agent, together with the pair-asset fees in the coin's fee account that no
//! earlier winner is owed. The coin then waits at stage WITHDRAWN for the swap.
//!
//! Accounts: 0 crank [signer], 1 coin [writable], 2 agent, 3 agent's coin account [writable] (its ATA),
//!           4 agent's pair-asset account [writable] (its ATA), 5 coin fee account for the pair asset [writable],
//!           6 DAMM v2 pool authority, 7 pool [writable], 8 position [writable], 9 token A vault [writable],
//!           10 token B vault [writable], 11 mint, 12 pair asset mint, 13 position NFT account, 14 token program,
//!           15 pair asset token program, 16 DAMM v2 event authority, 17 DAMM v2 program, 18 the instructions sysvar,
//!           19 the new pair's DAMM customizable pool address (it must not exist).
//! The whole move is one transaction: this withdraw is refused unless the same transaction goes on to `repool_create`
//! this coin (so the swap too) - the liquidity never waits in the agent, and nothing can happen to the emptied old
//! pool in between. If the new pair's pool already exists (someone created it after the vote), the move can't open
//! the coin's concentrated pool and is refused here: the coin stays where it is and `repool_cancel` drops the move.
//! Data:     none.

use pinocchio::{
    cpi::{invoke_signed, Signer},
    error::ProgramError,
    instruction::{InstructionAccount, InstructionView},
    AccountView, ProgramResult,
};

use crate::{
    consts::{self, damm_pool, damm_position},
    cpi,
    error::MutareError,
    state,
    util::{self, CoinSigner},
};

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
    util::log("Instruction: PoolMoveWithdraw");
    let [crank, coin, agent, agent_base, agent_quote, coin_quote, pool_authority, pool, position, a_vault, b_vault, mint, quote_mint, nft_account, token, quote_program, event_authority, damm, sysvar_ixs, target_cpool, ..] =
        accounts
    else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    util::done(data, 0)?;
    let (mint_addr, bump) = util::coin_of(coin)?;
    util::check_mover(crank, coin, consts::MOVE_OPEN_SECS)?;
    if coin.try_borrow()?[state::coin::MOVE_STAGE] != state::MOVE_PASSED {
        return Err(MutareError::WrongMoveStage.into());
    }
    util::move_is_atomic(sysvar_ixs, coin.address())?;
    let target = state::read_32(&coin.try_borrow()?, state::coin::MOVE_TO);
    util::pair_unused(target_cpool, &mint_addr, &target)?;
    let (quote, _) = util::quote_of(coin)?;
    let (agent_addr, _) = util::agent_of(coin, &mint_addr)?;
    util::expect(agent, &agent_addr)?;
    util::expect(mint, &mint_addr)?;
    util::expect(quote_mint, &quote)?;
    util::mint_program(quote_mint, quote_program)?;
    util::expect(token, &consts::TOKEN_PROGRAM)?;
    util::expect(agent_base, &util::ata(&agent_addr, &mint_addr))?;
    util::expect(agent_quote, &util::ata_with(&agent_addr, &quote, quote_program.address()))?;
    util::expect(coin_quote, &util::ata_with(coin.address(), &quote, quote_program.address()))?;
    util::expect(pool_authority, &consts::DAMM_POOL_AUTHORITY)?;
    util::expect(event_authority, &consts::DAMM_EVENT_AUTHORITY)?;
    util::expect(damm, &consts::DAMM_V2)?;
    if coin.try_borrow()?[state::coin::POOL] != *pool.address().as_array() {
        return Err(MutareError::InvalidPool.into());
    }
    {
        let p = pool.try_borrow()?;
        if state::read_32(&p, damm_pool::TOKEN_A_VAULT) != *a_vault.address().as_array()
            || state::read_32(&p, damm_pool::TOKEN_B_VAULT) != *b_vault.address().as_array()
        {
            return Err(MutareError::InvalidPool.into());
        }
    }
    if !position.owned_by(&consts::DAMM_V2) || position.data_len() < damm_position::MIN_LEN {
        return Err(MutareError::InvalidPool.into());
    }
    {
        let p = position.try_borrow()?;
        if p[..8] != consts::DAMM_POSITION_DISCRIMINATOR || state::read_32(&p, damm_position::POOL) != *pool.address().as_array() {
            return Err(MutareError::InvalidPool.into());
        }
    }

    // The old pool's shape, saved for the new pool (read now, while the coin's liquidity is still in it).
    let shape = {
        let p = pool.try_borrow()?;
        let (lo, price) = (state::read_u128(&p, damm_pool::SQRT_MIN_PRICE), state::read_u128(&p, damm_pool::SQRT_PRICE));
        if price == 0 || lo > price {
            return Err(MutareError::InvalidPool.into());
        }
        (((lo as f64 / price as f64) * 4_294_967_296.0) as u64).clamp(1, u32::MAX as u64) as u32
    };
    state::write_u32(&mut coin.try_borrow_mut()?, state::coin::MOVE_SHAPE, shape);

    let cs = CoinSigner::new(&mint_addr, bump);
    let seeds = cs.seeds();
    let signer = [Signer::from(&seeds)];

    // 1. All of the coin's liquidity, into the agent (DAMM v2 checks the coin holds the position NFT).
    let mut d = [0u8; 24];
    d[..8].copy_from_slice(&consts::DAMM_REMOVE_ALL_LIQUIDITY);
    let metas = [
        InstructionAccount::readonly(pool_authority.address()),
        InstructionAccount::writable(pool.address()),
        InstructionAccount::writable(position.address()),
        InstructionAccount::writable(agent_base.address()),
        InstructionAccount::writable(agent_quote.address()),
        InstructionAccount::writable(a_vault.address()),
        InstructionAccount::writable(b_vault.address()),
        InstructionAccount::readonly(mint.address()),
        InstructionAccount::readonly(quote_mint.address()),
        InstructionAccount::readonly(nft_account.address()),
        InstructionAccount::readonly_signer(coin.address()),
        InstructionAccount::readonly(token.address()),
        InstructionAccount::readonly(quote_program.address()),
        InstructionAccount::readonly(event_authority.address()),
        InstructionAccount::readonly(damm.address()),
    ];
    invoke_signed(
        &InstructionView { program_id: damm.address(), accounts: &metas, data: &d },
        &[
            &*pool_authority, &*pool, &*position, &*agent_base, &*agent_quote, &*a_vault, &*b_vault, &*mint, &*quote_mint, &*nft_account,
            &*coin, &*token, &*quote_program, &*event_authority, &*damm,
        ],
        &signer,
    )?;

    // 2. Pair-asset fees nobody is owed move with the liquidity.
    if coin_quote.lamports() > 0 {
        let have = util::token_account(coin_quote)?.2;
        // What this asset still owes (winners' rewards, the pot) stays in its fee account.
        let (q, _) = util::quote_of(coin)?;
        // The directed pot moves too (an old asset's pot could never be spent after the move): only the
        // winners' unclaimed rewards stay.
        let owed = util::book(coin, state::coin::RESERVED_BY, &q)?;
        util::set_book(coin, state::coin::POT_BY, &q, 0)?;
        let free = have.saturating_sub(owed);
        if free > 0 {
            let decimals = util::mint_decimals(quote_mint)?;
            cpi::transfer_checked(quote_program, coin_quote, quote_mint, agent_quote, coin, free, decimals, &signer)?;
        }
    }
    coin.try_borrow_mut()?[state::coin::MOVE_STAGE] = state::MOVE_WITHDRAWN;
    Ok(())
}
