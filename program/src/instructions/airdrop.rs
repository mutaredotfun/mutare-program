//! `airdrop` (crank): pays a coin's holders their share of its directed fees (fee direction FEE_HOLDERS). The crank
//! snapshots the coin's holders off-chain (every token account of the mint except the pool's and the program's own),
//! works out each one's share of the pot pro rata by balance, skips dust, and pays them in batches with this
//! instruction. Paid out of the coin's pot for that asset only, never more than it holds; the asset may be an earlier
//! pair asset whose pot stayed behind in its fee account after a pool move. Not during a pool move. A wallet with no
//! SOL that would receive less than the rent-exempt minimum (a transfer the runtime refuses) is skipped and its
//! share stays in the pot.
//!   - pair asset wSOL: holders get native SOL in their wallets (the pot's wSOL is unwrapped through a temporary
//!     account; the crank's rent for it comes back to the crank);
//!   - any other pair asset: holders get it in their token account of that asset.
//!
//! Accounts: 0 crank [signer, writable], 1 coin [writable], 2 coin fee account for the pair asset [writable],
//!           3 pair asset mint, 4 pair asset token program, 5 system program, 6 temporary wSOL account [writable]
//!           (`["airdrop", mint, "wsol"]`), 7 unwrap account [writable] (`["airdrop", mint]`),
//!           8.. recipients [writable] (wallets for wSOL, else their token accounts of the pair asset).
//! Data:     one u64 amount per recipient.

use pinocchio::{
    cpi::{invoke_signed, Seed, Signer},
    error::ProgramError,
    instruction::{InstructionAccount, InstructionView},
    AccountView, Address, ProgramResult,
};

use crate::{
    consts, cpi,
    error::MutareError,
    state,
    util::{self, CoinSigner},
};

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
    util::log("Instruction: Airdrop");
    let [crank, coin, coin_quote, quote_mint, quote_program, system, temp, unwrap, recipients @ ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    util::check_crank(crank)?;
    util::expect(system, &consts::SYSTEM_PROGRAM)?;
    let (mint, bump) = util::coin_of(coin)?;
    util::no_move(coin)?;
    let quote = *quote_mint.address();
    util::mint_program(quote_mint, quote_program)?;
    util::expect(coin_quote, &util::ata_with(coin.address(), &quote, quote_program.address()))?;
    if data.len() != recipients.len() * 8 || recipients.is_empty() {
        return Err(MutareError::InvalidInstructionData.into());
    }
    let amounts: Vec<u64> = data.chunks(8).map(|c| u64::from_le_bytes(c.try_into().unwrap())).collect();
    let total = amounts.iter().try_fold(0u64, |a, &b| a.checked_add(b)).ok_or(ProgramError::ArithmeticOverflow)?;
    if coin.try_borrow()?[state::coin::FEE_TO] != state::FEE_HOLDERS {
        return Err(MutareError::InvalidFeeDirection.into());
    }
    let pot = util::book(coin, state::coin::POT_BY, &quote)?;
    if total > pot {
        return Err(MutareError::OverPot.into());
    }
    // Recipients a transfer can't reach (no SOL and less than the rent minimum) keep their share in the pot.
    let rent_min = {
        use pinocchio::sysvars::{rent::Rent, Sysvar};
        Rent::get()?.try_minimum_balance(0)?
    };
    let amounts: Vec<u64> = recipients
        .iter()
        .zip(&amounts)
        .map(|(to, &a)| if quote == consts::WSOL && to.lamports() == 0 && a < rent_min { 0 } else { a })
        .collect();
    let total: u64 = amounts.iter().sum();
    util::set_book(coin, state::coin::POT_BY, &quote, pot - total)?;
    let cs = CoinSigner::new(&mint, bump);
    let seeds = cs.seeds();
    let coin_signer = [Signer::from(&seeds)];
    let decimals = util::mint_decimals(quote_mint)?;

    if quote != consts::WSOL {
        for (to, &amount) in recipients.iter().zip(&amounts) {
            let (m, _, _) = util::token_account(to)?;
            if m != quote {
                return Err(MutareError::InvalidAccount.into());
            }
            cpi::transfer_checked(quote_program, coin_quote, quote_mint, to, coin, amount, decimals, &coin_signer)?;
        }
    } else {
        // Unwrap: pot wSOL -> a temporary wSOL account -> closed into the unwrap PDA -> SOL to each holder.
        let (temp_addr, tb) = Address::find_program_address(&[state::AIRDROP_SEED, mint.as_ref(), b"wsol"], &crate::ID);
        let (unwrap_addr, ub) = Address::find_program_address(&[state::AIRDROP_SEED, mint.as_ref()], &crate::ID);
        util::expect(temp, &temp_addr)?;
        util::expect(unwrap, &unwrap_addr)?;
        let tbb = [tb];
        let tseeds = [Seed::from(state::AIRDROP_SEED), Seed::from(mint.as_ref()), Seed::from(&b"wsol"[..]), Seed::from(&tbb[..])];
        util::create_account(crank, temp, 165, &consts::TOKEN_PROGRAM, &[Signer::from(&tseeds)])?;
        cpi::initialize_account(quote_program, temp, quote_mint, coin.address().as_array())?;
        cpi::transfer_checked(quote_program, coin_quote, quote_mint, temp, coin, total, decimals, &coin_signer)?;
        let m = [
            InstructionAccount::writable(temp.address()),
            InstructionAccount::writable(unwrap.address()),
            InstructionAccount::readonly_signer(coin.address()),
        ];
        invoke_signed(
            &InstructionView { program_id: quote_program.address(), accounts: &m, data: &[9] },
            &[&*temp, &*unwrap, &*coin],
            &coin_signer,
        )?;
        let ubb = [ub];
        let useeds = [Seed::from(state::AIRDROP_SEED), Seed::from(mint.as_ref()), Seed::from(&ubb[..])];
        let unwrap_signer = [Signer::from(&useeds)];
        for (to, &amount) in recipients.iter().zip(&amounts) {
            if amount > 0 {
                pinocchio_system::instructions::Transfer { from: unwrap, to, lamports: amount }.invoke_signed(&unwrap_signer)?;
            }
        }
        // What is left is the temporary account's rent: back to the crank that paid it.
        let left = unwrap.lamports();
        if left > 0 {
            pinocchio_system::instructions::Transfer { from: unwrap, to: crank, lamports: left }.invoke_signed(&unwrap_signer)?;
        }
    }
    util::log(&format!("Airdrop: {} to {} holders", total, recipients.len()));
    Ok(())
}
