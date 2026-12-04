//! `launch`: a new coin. Creates the mint (6 decimals, no freeze authority), its Metaplex metadata with the coin
//! PDA as update authority, the coin record, and mints the whole supply to the dev's token account - then revokes
//! the mint authority. The same transaction then creates the coin's Meteora DAMM v2 pool from that supply (the coin
//! PDA as pool creator) and calls `register_pool`; a coin without a registered pool can't be voted on.
//!
//! Accounts: 0 dev [signer, writable], 1 mint [signer, writable] (a fresh keypair), 2 coin [writable]
//!           (`["coin", mint]`), 3 metadata [writable] (Metaplex PDA), 4 dev token account [writable] (the dev's ATA),
//!           5 token program, 6 associated token program, 7 system program, 8 Metaplex token metadata program.
//! Data:     coin_bump u8, name (u8 len + bytes), symbol, uri, fee_to u8 (FEE_DEV / FEE_BURN / FEE_HOLDERS).

use pinocchio::{cpi::Signer, error::ProgramError, AccountView, Address, ProgramResult};

use crate::{
    consts, cpi,
    error::MutareError,
    state,
    util::{self, CoinSigner},
};

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
    util::log("Instruction: Launch");
    let [dev, mint, coin, metadata, dev_token, token, ata_program, system, meta, ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    let mut off = 0;
    let bump = util::take_u8(data, &mut off)?;
    let name = util::take_str(data, &mut off, consts::MAX_NAME, false)?;
    let symbol = util::take_str(data, &mut off, consts::MAX_SYMBOL, false)?;
    let uri = util::take_str(data, &mut off, consts::MAX_URI, true)?;
    let fee_to = util::take_u8(data, &mut off)?;
    util::done(data, off)?;
    if !(state::FEE_DEV..=state::FEE_HOLDERS).contains(&fee_to) {
        return Err(MutareError::InvalidFeeDirection.into());
    }

    if !dev.is_signer() || !mint.is_signer() || mint.lamports() != 0 {
        return Err(MutareError::InvalidAccount.into());
    }
    util::expect(token, &consts::TOKEN_PROGRAM)?;
    util::expect(ata_program, &consts::ATA_PROGRAM)?;
    util::expect(system, &consts::SYSTEM_PROGRAM)?;
    util::expect(meta, &consts::METADATA_PROGRAM)?;
    let coin_addr = util::derive_canonical(&[state::COIN_SEED, mint.address().as_ref()], bump)?;
    util::expect(coin, &coin_addr)?;
    let (metadata_addr, _) = Address::find_program_address(
        &[b"metadata", consts::METADATA_PROGRAM.as_ref(), mint.address().as_ref()],
        &consts::METADATA_PROGRAM,
    );
    util::expect(metadata, &metadata_addr)?;
    util::expect(dev_token, &util::ata(dev.address(), mint.address()))?;

    // 1. The mint, its authority the coin PDA for the next few calls only.
    {
        use pinocchio::sysvars::{rent::Rent, Sysvar};
        let lamports = Rent::get()?.try_minimum_balance(82)?;
        pinocchio_system::instructions::CreateAccount { from: dev, to: mint, lamports, space: 82, owner: &consts::TOKEN_PROGRAM }.invoke()?;
    }
    cpi::initialize_mint(token, mint, coin_addr.as_array(), consts::DECIMALS)?;

    // 2. The coin record.
    let cs = CoinSigner::new(mint.address(), bump);
    let seeds = cs.seeds();
    let signer = [Signer::from(&seeds)];
    util::create_account(dev, coin, state::COIN_LEN, &crate::ID, &signer)?;
    {
        let mut d = coin.try_borrow_mut()?;
        d[0] = state::COIN_DISC;
        d[state::coin::BUMP] = bump;
        d[state::coin::MINT].copy_from_slice(mint.address().as_ref());
        d[state::coin::CREATOR].copy_from_slice(dev.address().as_ref());
        state::write_i64(&mut d, state::coin::LAUNCHED_AT, util::now()?);
        d[state::coin::FEE_TO] = fee_to;
    }

    // 3. Metadata (mutable; the coin PDA is its update authority), the supply to the dev, mint authority revoked.
    cpi::create_metadata(meta, metadata, mint, coin, dev, system, name, symbol, uri, &signer)?;
    cpi::create_ata(ata_program, dev, dev_token, dev, mint, system, token)?;
    cpi::token_mint_to(token, mint, dev_token, coin, consts::SUPPLY, &signer)?;
    cpi::revoke_mint_authority(token, mint, coin, &signer)
}
