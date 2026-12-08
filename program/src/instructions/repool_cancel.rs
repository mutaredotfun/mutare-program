//! `repool_cancel` (the crank any time; anyone MOVE_CANCEL_SECS after the move passed): a pool move that can't finish
//! (a Pyth feed gone stale or removed, no counterparty for the swap) must not hold the coin forever.
//! Only a move still at PASSED can be cancelled - and only there can one stop: the withdraw, swap and new pool run in
//! one transaction (`repool_withdraw` refuses otherwise), so the liquidity is never left half-moved. Dropping it
//! leaves the coin in its pool; nothing was taken out. (Typical case: someone created the new pair's pool after the
//! vote, so the coin's concentrated pool can't be opened and the withdraw refuses.)
//!
//! Accounts: 0 caller [signer], 1 coin [writable], 2 SPL Memo program.
//! Data:     none.

use pinocchio::{error::ProgramError, AccountView, Address, ProgramResult};

use crate::{consts, error::MutareError, state, util};

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
    util::log("Instruction: PoolMoveCancel");
    let [caller, coin, memo_program, ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    util::done(data, 0)?;
    util::coin_of(coin)?;
    util::check_mover(caller, coin, consts::MOVE_CANCEL_SECS)?;
    let (stage, quote) = {
        let c = coin.try_borrow()?;
        (c[state::coin::MOVE_STAGE], Address::new_from_array(state::read_32(&c, state::coin::QUOTE)))
    };
    if stage != state::MOVE_PASSED {
        return Err(MutareError::WrongMoveStage.into());
    }
    let _ = quote;
    let text = {
        let mut c = coin.try_borrow_mut()?;
        c[state::coin::MOVE_TO].fill(0);
        c[state::coin::MOVE_SHAPE].fill(0);
        state::write_u64(&mut c, state::coin::MOVE_OWED, 0);
        c[state::coin::MOVE_STAGE] = state::MOVE_NONE;
        brand!("the passed pool move could not be carried out and was dropped; the token stays in its pool.")
    };
    util::memo(memo_program, text)
}
