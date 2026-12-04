//! `migrate` (permissionless, devnet coins made by earlier builds): grows a coin record to COIN_LEN.
//!   - from COIN_LEN_V1 (single RESERVED / POT counters): moves them into the books of the coin's pair asset;
//!   - from COIN_LEN_V2 (4 book slots fixed to the old built-in asset list): labels each slot with its asset.
//! Earlier pair assets all had a Pyth feed, so the coin's pool stays movable. The payer tops up the rent. A coin
//! already at COIN_LEN is refused.
//!
//! Accounts: 0 payer [signer, writable], 1 coin [writable], 2 system program.
//! Data:     none.

use pinocchio::{error::ProgramError, AccountView, Address, ProgramResult, Resize};

use crate::{consts, error::MutareError, state, util};

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
    util::log("Instruction: Migrate");
    let [payer, coin, system, ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    util::done(data, 0)?;
    util::expect(system, &consts::SYSTEM_PROGRAM)?;
    let len = coin.data_len();
    if !payer.is_signer()
        || !coin.owned_by(&crate::ID)
        || (len != state::COIN_LEN_V1 && len != state::COIN_LEN_V2)
        || coin.try_borrow()?[0] != state::COIN_DISC
    {
        return Err(MutareError::InvalidAccount.into());
    }
    {
        let d = coin.try_borrow()?;
        let mint = Address::new_from_array(state::read_32(&d, state::coin::MINT));
        if util::derive(&[state::COIN_SEED, mint.as_ref()], d[state::coin::BUMP])? != *coin.address() {
            return Err(MutareError::InvalidAccount.into());
        }
    }
    let need = {
        use pinocchio::sysvars::{rent::Rent, Sysvar};
        Rent::get()?.try_minimum_balance(state::COIN_LEN)?
    };
    if coin.lamports() < need {
        pinocchio_system::instructions::Transfer { from: payer, to: coin, lamports: need - coin.lamports() }.invoke()?;
    }
    coin.resize(state::COIN_LEN)?;
    let mut d = coin.try_borrow_mut()?;
    let legacy = |a: &Address| consts::LEGACY_ASSETS.iter().position(|x| x == a);
    if len == state::COIN_LEN_V1 {
        let quote = Address::new_from_array(state::read_32(&d, state::coin::QUOTE));
        let i = legacy(&quote).ok_or(MutareError::InvalidPoolAsset)?;
        let (reserved, pot) = (state::read_u64(&d, state::coin::RESERVED), state::read_u64(&d, state::coin::POT));
        state::write_u64(&mut d, state::slot(state::coin::RESERVED_BY, i), reserved);
        state::write_u64(&mut d, state::slot(state::coin::POT_BY, i), pot);
        state::write_u64(&mut d, state::coin::RESERVED, 0);
        state::write_u64(&mut d, state::coin::POT, 0);
    }
    for (i, a) in consts::LEGACY_ASSETS.iter().enumerate().take(state::coin::BOOK_SLOTS) {
        d[state::book_asset(i)].copy_from_slice(a.as_ref());
    }
    d[state::coin::QUOTE_MOVABLE] = 1;
    Ok(())
}
