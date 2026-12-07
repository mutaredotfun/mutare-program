//! `collect_fees` (permissionless): claims the trading fees of the coin's DAMM v2 position (created with the coin PDA
//! as owner) into the coin's fee accounts. Of the pair-asset fees: PLATFORM_FEE_BPS goes to the treasury, DIRECTED_FEE_BPS
//! follows the coin's fee direction - to the dev's account now (FEE_DEV), or into the coin's pot for the crank's next
//! buyback and burn (FEE_BURN) or holder airdrop (FEE_HOLDERS) - and the rest waits for the voters of the coin's next
//! passed proposal. Fees paid in the coin itself are burned.
//!
//! Accounts: 0 coin [writable], 1 coin fee account for the pair asset [writable] (its ATA), 2 coin base account [writable] (its ATA),
//!           3 treasury account for the pair asset [writable] (its ATA), 4 DAMM v2 pool authority, 5 pool,
//!           6 position [writable], 7 token A vault [writable], 8 token B vault [writable], 9 mint [writable],
//!           10 pair asset mint, 11 position NFT account, 12 token program, 13 pair asset token program,
//!           14 DAMM v2 event authority, 15 DAMM v2 program, 16 (FEE_DEV only) the dev's account for the pair asset
//!           [writable] (their ATA; create it first).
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
    util::log("Instruction: CollectFees");
    let [coin, coin_quote, coin_base, treasury_quote, pool_authority, pool, position, a_vault, b_vault, mint, quote_mint, nft_account, token, quote_program, event_authority, damm, rest @ ..] =
        accounts
    else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    util::done(data, 0)?;
    let (mint_addr, bump) = util::coin_of(coin)?;
    // Allowed while a passed move waits (the crank collects in the move's transaction, right before the withdraw:
    // the old position's fees are not left behind); refused once the liquidity has left the pool.
    if coin.try_borrow()?[state::coin::MOVE_STAGE] > state::MOVE_PASSED {
        return Err(MutareError::MoveInProgress.into());
    }
    let (quote, _) = util::quote_of(coin)?;
    util::expect(mint, &mint_addr)?;
    util::expect(quote_mint, &quote)?;
    util::mint_program(quote_mint, quote_program)?;
    util::expect(coin_quote, &util::ata_with(coin.address(), &quote, quote_program.address()))?;
    util::expect(coin_base, &util::ata(coin.address(), &mint_addr))?;
    util::expect(treasury_quote, &util::ata_with(&consts::TREASURY, &quote, quote_program.address()))?;
    util::expect(pool_authority, &consts::DAMM_POOL_AUTHORITY)?;
    util::expect(event_authority, &consts::DAMM_EVENT_AUTHORITY)?;
    util::expect(damm, &consts::DAMM_V2)?;
    util::expect(token, &consts::TOKEN_PROGRAM)?;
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

    let cs = CoinSigner::new(&mint_addr, bump);
    let seeds = cs.seeds();
    let signer = [Signer::from(&seeds)];
    let quote_before = util::token_account(coin_quote)?.2;
    let metas = [
        InstructionAccount::readonly(pool_authority.address()),
        InstructionAccount::readonly(pool.address()),
        InstructionAccount::writable(position.address()),
        InstructionAccount::writable(coin_base.address()),
        InstructionAccount::writable(coin_quote.address()),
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
        &InstructionView { program_id: damm.address(), accounts: &metas, data: &consts::DAMM_CLAIM_POSITION_FEE },
        &[
            &*pool_authority, &*pool, &*position, &*coin_base, &*coin_quote, &*a_vault, &*b_vault, &*mint, &*quote_mint, &*nft_account,
            &*coin, &*token, &*quote_program, &*event_authority, &*damm,
        ],
        &signer,
    )?;
    let claimed = util::token_account(coin_quote)?.2.saturating_sub(quote_before);
    let base = util::token_account(coin_base)?.2;
    if claimed == 0 && base == 0 {
        return Err(MutareError::NothingToDo.into());
    }
    let platform = (claimed as u128 * consts::PLATFORM_FEE_BPS as u128 / 10_000) as u64;
    let decimals = util::mint_decimals(quote_mint)?;
    if platform > 0 {
        cpi::transfer_checked(quote_program, coin_quote, quote_mint, treasury_quote, coin, platform, decimals, &signer)?;
    }
    let (fee_to, creator) = {
        let c = coin.try_borrow()?;
        (c[state::coin::FEE_TO], pinocchio::Address::new_from_array(state::read_32(&c, state::coin::CREATOR)))
    };
    let directed = if fee_to == state::FEE_NONE { 0 } else { (claimed as u128 * consts::DIRECTED_FEE_BPS as u128 / 10_000) as u64 };
    if directed > 0 {
        if fee_to == state::FEE_DEV {
            // Plus anything left in the pot from an earlier direction.
            let pot = util::book(coin, state::coin::POT_BY, &quote)?;
            util::set_book(coin, state::coin::POT_BY, &quote, 0)?;
            let dev_quote = rest.first().ok_or(ProgramError::NotEnoughAccountKeys)?;
            util::expect(dev_quote, &util::ata_with(&creator, &quote, quote_program.address()))?;
            cpi::transfer_checked(quote_program, coin_quote, quote_mint, dev_quote, coin, directed + pot, decimals, &signer)?;
        } else {
            let pot = util::book(coin, state::coin::POT_BY, &quote)?.saturating_add(directed);
            // books full (old assets still owe rewards): the directed share stays unbooked, for the next winners
            util::try_set_book(coin, state::coin::POT_BY, &quote, pot)?;
        }
    }
    if base > 0 {
        cpi::token_burn(token, coin_base, mint, coin, base, &signer)?;
    }
    Ok(())
}
