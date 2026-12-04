//! `buyback` (crank): spends directed fees from the coin's pot (fee direction FEE_BURN) buying the coin back from its
//! own DAMM v2 pool, then burns everything bought. The crank sets `min_out` from the pool's live price so the buy can't
//! be sandwiched past a small slippage.
//!
//! Accounts: 0 crank [signer], 1 coin [writable], 2 coin fee account for the pair asset [writable] (its ATA),
//!           3 coin base account [writable] (its ATA of the coin), 4 DAMM v2 pool authority, 5 pool [writable],
//!           6 token A vault [writable], 7 token B vault [writable], 8 mint [writable], 9 pair asset mint,
//!           10 token program, 11 pair asset token program, 12 DAMM v2 event authority, 13 DAMM v2 program,
//!           14 SPL Memo program.
//! Data:     amount_in u64, min_out u64.

use pinocchio::{
    cpi::{invoke_signed, Signer},
    error::ProgramError,
    instruction::{InstructionAccount, InstructionView},
    AccountView, ProgramResult,
};

use crate::{
    consts::{self, damm_pool},
    cpi,
    error::MutareError,
    state,
    util::{self, CoinSigner},
};

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
    util::log("Instruction: Buyback");
    let [crank, coin, coin_quote, coin_base, pool_authority, pool, a_vault, b_vault, mint, quote_mint, token, quote_program, event_authority, damm, memo_program, ..] =
        accounts
    else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    let mut off = 0;
    let amount_in = util::take_u64(data, &mut off)?;
    let min_out = util::take_u64(data, &mut off)?;
    util::done(data, off)?;
    util::check_crank(crank)?;
    let (mint_addr, bump) = util::coin_of(coin)?;
    let (quote, _) = util::quote_of(coin)?;
    util::expect(mint, &mint_addr)?;
    util::expect(quote_mint, &quote)?;
    util::mint_program(quote_mint, quote_program)?;
    util::expect(token, &consts::TOKEN_PROGRAM)?;
    util::expect(coin_quote, &util::ata_with(coin.address(), &quote, quote_program.address()))?;
    util::expect(coin_base, &util::ata(coin.address(), &mint_addr))?;
    util::expect(pool_authority, &consts::DAMM_POOL_AUTHORITY)?;
    util::expect(event_authority, &consts::DAMM_EVENT_AUTHORITY)?;
    util::expect(damm, &consts::DAMM_V2)?;
    util::expect(memo_program, &consts::MEMO_PROGRAM)?;
    if amount_in == 0 {
        return Err(MutareError::ZeroAmount.into());
    }
    util::no_move(coin)?;
    {
        let c = coin.try_borrow()?;
        if c[state::coin::FEE_TO] != state::FEE_BURN {
            return Err(MutareError::InvalidFeeDirection.into());
        }
        if c[state::coin::POOL] != *pool.address().as_array() {
            return Err(MutareError::InvalidPool.into());
        }
    }
    let pot = util::book(coin, state::coin::POT_BY, &quote)?;
    if amount_in > pot {
        return Err(MutareError::OverPot.into());
    }
    util::set_book(coin, state::coin::POT_BY, &quote, pot - amount_in)?;
    {
        let p = pool.try_borrow()?;
        if state::read_32(&p, damm_pool::TOKEN_A_MINT) != *mint_addr.as_array()
            || state::read_32(&p, damm_pool::TOKEN_B_MINT) != *quote.as_array()
            || state::read_32(&p, damm_pool::TOKEN_A_VAULT) != *a_vault.address().as_array()
            || state::read_32(&p, damm_pool::TOKEN_B_VAULT) != *b_vault.address().as_array()
        {
            return Err(MutareError::InvalidPool.into());
        }
    }

    let cs = CoinSigner::new(&mint_addr, bump);
    let seeds = cs.seeds();
    let signer = [Signer::from(&seeds)];
    let base_before = util::token_account(coin_base)?.2;
    let mut d = [0u8; 24];
    d[..8].copy_from_slice(&consts::DAMM_SWAP);
    d[8..16].copy_from_slice(&amount_in.to_le_bytes());
    d[16..].copy_from_slice(&min_out.to_le_bytes());
    let metas = [
        InstructionAccount::readonly(pool_authority.address()),
        InstructionAccount::writable(pool.address()),
        InstructionAccount::writable(coin_quote.address()),
        InstructionAccount::writable(coin_base.address()),
        InstructionAccount::writable(a_vault.address()),
        InstructionAccount::writable(b_vault.address()),
        InstructionAccount::readonly(mint.address()),
        InstructionAccount::readonly(quote_mint.address()),
        InstructionAccount::readonly_signer(coin.address()),
        InstructionAccount::readonly(token.address()),
        InstructionAccount::readonly(quote_program.address()),
        InstructionAccount::readonly(damm.address()),
        InstructionAccount::readonly(event_authority.address()),
        InstructionAccount::readonly(damm.address()),
    ];
    invoke_signed(
        &InstructionView { program_id: damm.address(), accounts: &metas, data: &d },
        &[
            &*pool_authority, &*pool, &*coin_quote, &*coin_base, &*a_vault, &*b_vault, &*mint, &*quote_mint, &*coin, &*token,
            &*quote_program, &*damm, &*event_authority, &*damm,
        ],
        &signer,
    )?;
    let bought = util::token_account(coin_base)?.2.saturating_sub(base_before);
    if bought < min_out {
        return Err(MutareError::UnfairSwap.into());
    }
    let all = util::token_account(coin_base)?.2;
    cpi::token_burn(token, coin_base, mint, coin, all, &signer)?;
    let supply = util::mint_supply(mint)?;
    {
        let mut c = coin.try_borrow_mut()?;
        let burned = state::read_u64(&c, state::coin::TOTAL_BURNED).saturating_add(all);
        state::write_u64(&mut c, state::coin::TOTAL_BURNED, burned);
    }
    util::memo(
        memo_program,
        &format!(
            "Mutare: this token's fees bought back and burned {} tokens ({}% of the supply), as its holders directed.",
            util::tokens(all),
            util::pct(all, supply + all)
        ),
    )
}
