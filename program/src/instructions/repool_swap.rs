//! `repool_swap` (crank, step 2 of a pool move): the crank buys the agent's old pair asset for the new one. It takes
//! everything the agent holds of the old asset, pays `amount` of the new asset into the agent now (may be 0), and the
//! coin is owed (MOVE_OWED) the least amount of the new asset the agent must hold when `repool_create` runs, later in
//! the same transaction: so the crank can sell what it took (e.g. through Jupiter, straight into the agent's account)
//! and needs no capital of its own. The price is NOT the crank's word: both assets are valued from their on-chain price source - a Pyth price (verified, recent), or for a
//! tokenized stock without one, the average price of its reference Raydium pool (`util::raydium_twap`) - and the
//! agent must end up with at least (100% - MAX_SWAP_SHORTFALL_BPS) of the value taken (`repool_create` refuses the
//! new pool otherwise, and the whole move fails with it). The coin then waits at stage SWAPPED for the new pool.
//!
//! Accounts: 0 crank [signer], 1 coin [writable], 2 agent, 3 agent's old-asset account [writable],
//!           4 crank's old-asset account [writable], 5 old asset mint, 6 old asset token program,
//!           7 crank's new-asset account [writable], 8 agent's new-asset account [writable] (its ATA),
//!           9 new asset mint, 10 new asset token program, 11 old asset price, 12 new asset price, 13 old asset
//!           record, 14 new asset record (`["asset", mint]`; both need a price source). An asset's price account is
//!           its Pyth PriceUpdateV2, or for a Raydium-priced stock its reference pool; then, for each Raydium-priced
//!           asset (old first), 2 more accounts: the pool's observation account and the Pyth price of the pool's quote
//!           (USDC/USD or SOL/USD). A Pyth-priced tokenized stock with a share multiplier (Token-2022 scaled UI
//!           amount) is valued per share, as Pyth prices it.
//! Data:     amount u64 (of the new asset, paid now; 0 = all of it later in the transaction, before `repool_create`).

use pinocchio::{cpi::Signer, error::ProgramError, AccountView, Address, ProgramResult};

use crate::{
    consts, cpi,
    error::MutareError,
    state,
    util::{self, AgentSigner},
};

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
    util::log("Instruction: PoolMoveSwap");
    let [crank, coin, agent, agent_old, crank_old, old_mint, old_program, crank_new, agent_new, new_mint, new_program, old_feed, new_feed, old_asset, new_asset, extra @ ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    let mut off = 0;
    let amount = util::take_u64(data, &mut off)?;
    util::done(data, off)?;
    let (mint, _) = util::coin_of(coin)?;
    util::check_mover(crank, coin, consts::MOVE_OPEN_SECS)?;
    let target = {
        let c = coin.try_borrow()?;
        if c[state::coin::MOVE_STAGE] != state::MOVE_WITHDRAWN {
            return Err(MutareError::WrongMoveStage.into());
        }
        Address::new_from_array(state::read_32(&c, state::coin::MOVE_TO))
    };
    let (quote, _) = util::quote_of(coin)?;
    let (agent_addr, agent_bump) = util::agent_of(coin, &mint)?;
    util::expect(agent, &agent_addr)?;
    util::expect(old_mint, &quote)?;
    util::expect(new_mint, &target)?;
    util::mint_program(old_mint, old_program)?;
    util::mint_program(new_mint, new_program)?;
    util::expect(agent_old, &util::ata_with(&agent_addr, &quote, old_program.address()))?;
    util::expect(agent_new, &util::ata_with(&agent_addr, &target, new_program.address()))?;

    let held = util::token_account(agent_old)?.2;

    // Fair price: what the crank pays must be worth at least (100% - shortfall) of what it takes, by Pyth.
    let old_a = util::asset_of(old_asset, &quote)?;
    let new_a = util::asset_of(new_asset, &target)?;
    // The admin can still stop a passed move by disabling its target asset.
    if !new_a.enabled {
        return Err(MutareError::InvalidPoolAsset.into());
    }
    // USD per raw unit of each side, from its own price source.
    let (old_usd, used) = util::usd_per_raw(&old_a, old_mint, old_feed, extra)?;
    let (new_usd, _) = util::usd_per_raw(&new_a, new_mint, new_feed, &extra[used..])?;
    let taken = held as f64 * old_usd;
    // Anyone may run the move after MOVE_OPEN_SECS: a caller other than the crank must pay nearly the full value.
    let shortfall = if crank.address() == &consts::CRANK { consts::MAX_SWAP_SHORTFALL_BPS } else { consts::OPEN_SWAP_SHORTFALL_BPS };
    // The least of the new asset the agent must hold when the new pool opens (rounded up).
    if new_usd <= 0.0 || !new_usd.is_finite() {
        return Err(MutareError::BadPrice.into());
    }
    let owed = (taken * (10_000 - shortfall) as f64 / 10_000.0 / new_usd).ceil();
    if !(0.0..1.8e19).contains(&owed) {
        return Err(MutareError::BadPrice.into());
    }
    if held > 0 {
        let a = AgentSigner::new(&mint, agent_bump);
        let seeds = a.seeds();
        let decimals = util::mint_decimals(old_mint)?;
        cpi::transfer_checked(old_program, agent_old, old_mint, crank_old, agent, held, decimals, &[Signer::from(&seeds)])?;
    }
    if amount > 0 {
        let decimals = util::mint_decimals(new_mint)?;
        cpi::transfer_checked(new_program, crank_new, new_mint, agent_new, crank, amount, decimals, &[])?;
    }
    let mut c = coin.try_borrow_mut()?;
    state::write_u64(&mut c, state::coin::MOVE_OWED, owed as u64);
    c[state::coin::MOVE_STAGE] = state::MOVE_SWAPPED;
    Ok(())
}
