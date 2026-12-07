//! The on-chain asset list: every pair asset a coin may launch against or move to.
//!
//! `add_asset` (admin): lists a new asset (`["asset", mint]`), enabled.
//!   Accounts: 0 admin [signer, writable], 1 asset [writable], 2 asset mint, 3 its token program, 4 system program.
//!   Data:     asset_bump u8, feed [32] (Pyth feed id; all zero = none: launch only, no pool moves),
//!             symbol (u8 len + up to 10 bytes).
//! `set_asset` (admin): enables / disables an asset and sets its price source. A disabled asset takes no new
//!   launches and no pool moves; coins already paired with it keep trading.
//!   Accounts: 0 admin [signer], 1 asset [writable], 2 (kind 1 only) the reference Raydium CLMM pool.
//!   Data:     enabled u8, feed [32], kind u8 (optional, default 0): 0 = Pyth (feed = its feed id; zero = none),
//!             1 = Raydium (feed = the reference pool's address: a Raydium CLMM pool of this asset against USDC or
//!             SOL, priced by its own average - `util::raydium_twap`).
//! `remove_asset` (admin): closes a DISABLED asset record, its rent to the admin. Only for an asset no coin is paired
//!   with (the admin checks; a coin paired with a removed asset keeps trading but can't vote a pool move).
//!   Accounts: 0 admin [signer, writable], 1 asset [writable].
//!   Data:     none.
//! `set_asset_price` (crank): the reference prices launches start from, from the market.
//!   Accounts: 0 crank [signer], 1.. asset records [writable].
//!   Data:     one u128 per asset: lamports per 10^decimals raw units of the asset, times 1e6.

use pinocchio::{
    cpi::{Seed, Signer},
    error::ProgramError,
    AccountView, Address, ProgramResult,
};

use crate::{consts, error::MutareError, state, util};

fn check_admin(admin: &AccountView) -> ProgramResult {
    if !admin.is_signer() || admin.address() != &consts::ADMIN {
        return Err(MutareError::NotAdmin.into());
    }
    Ok(())
}

pub fn add(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
    util::log("Instruction: AddAsset");
    let [admin, asset, mint, program, system, ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    let mut off = 0;
    let bump = util::take_u8(data, &mut off)?;
    let feed = *util::take::<32>(data, &mut off)?;
    let symbol = util::take_str(data, &mut off, 10, false)?;
    util::done(data, off)?;
    check_admin(admin)?;
    util::expect(system, &consts::SYSTEM_PROGRAM)?;
    let is_2022 = util::mint_program(mint, program)?;
    let decimals = util::mint_decimals(mint)?;
    let addr = util::derive_canonical(&[state::ASSET_SEED, mint.address().as_ref()], bump)?;
    util::expect(asset, &addr)?;
    let b = [bump];
    let seeds = [Seed::from(state::ASSET_SEED), Seed::from(mint.address().as_ref()), Seed::from(&b[..])];
    util::create_account(admin, asset, state::ASSET_LEN, &crate::ID, &[Signer::from(&seeds)])?;
    let mut d = asset.try_borrow_mut()?;
    d[0] = state::ASSET_DISC;
    d[state::asset::BUMP] = bump;
    d[state::asset::ENABLED] = 1;
    d[state::asset::DECIMALS] = decimals;
    d[state::asset::IS_2022] = is_2022 as u8;
    d[state::asset::MINT].copy_from_slice(mint.address().as_ref());
    d[state::asset::FEED].copy_from_slice(&feed);
    d[state::asset::SYMBOL_LEN] = symbol.len() as u8;
    d[state::asset::SYMBOL.start..state::asset::SYMBOL.start + symbol.len()].copy_from_slice(symbol);
    Ok(())
}

pub fn set(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
    util::log("Instruction: SetAsset");
    let [admin, asset, rest @ ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    let mut off = 0;
    let enabled = util::take_u8(data, &mut off)?;
    let feed = *util::take::<32>(data, &mut off)?;
    let kind = if off < data.len() { util::take_u8(data, &mut off)? } else { state::PRICE_PYTH };
    util::done(data, off)?;
    check_admin(admin)?;
    if enabled > 1 || kind > state::PRICE_RAYDIUM {
        return Err(MutareError::InvalidInstructionData.into());
    }
    util::check_owned(asset, state::ASSET_DISC, state::ASSET_LEN)?;
    let mint = Address::new_from_array(state::read_32(&asset.try_borrow()?, state::asset::MINT));
    util::asset_of(asset, &mint)?;
    if kind == state::PRICE_RAYDIUM {
        // The reference pool: a Raydium CLMM pool of this asset against USDC or SOL.
        let pool = rest.first().ok_or(ProgramError::NotEnoughAccountKeys)?;
        let (m0, m1, _) = util::raydium_pool(pool)?;
        let other = if m0 == mint { m1 } else if m1 == mint { m0 } else { return Err(MutareError::BadPrice.into()) };
        if pool.address().as_array() != &feed || (other != consts::USDC && other != consts::WSOL) {
            return Err(MutareError::BadPrice.into());
        }
    }
    let mut d = asset.try_borrow_mut()?;
    d[state::asset::ENABLED] = enabled;
    d[state::asset::FEED].copy_from_slice(&feed);
    d[state::asset::PRICE_KIND] = kind;
    Ok(())
}

pub fn remove(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
    util::log("Instruction: RemoveAsset");
    let [admin, asset, ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    util::done(data, 0)?;
    check_admin(admin)?;
    util::check_owned(asset, state::ASSET_DISC, state::ASSET_LEN)?;
    let mint = Address::new_from_array(state::read_32(&asset.try_borrow()?, state::asset::MINT));
    if util::asset_of(asset, &mint)?.enabled {
        return Err(MutareError::InvalidPoolAsset.into());
    }
    util::close_to(asset, admin)
}

pub fn set_price(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
    util::log("Instruction: SetAssetPrice");
    let [crank, assets @ ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    util::check_crank(crank)?;
    if assets.is_empty() || data.len() != assets.len() * 16 {
        return Err(MutareError::InvalidInstructionData.into());
    }
    let now = util::now()?;
    for (asset, price) in assets.iter_mut().zip(data.chunks(16)) {
        let price = u128::from_le_bytes(price.try_into().unwrap());
        if price == 0 {
            return Err(MutareError::BadPrice.into());
        }
        util::check_owned(asset, state::ASSET_DISC, state::ASSET_LEN)?;
        let mint = Address::new_from_array(state::read_32(&asset.try_borrow()?, state::asset::MINT));
        util::asset_of(asset, &mint)?;
        let mut d = asset.try_borrow_mut()?;
        d[state::asset::REF_PRICE].copy_from_slice(&price.to_le_bytes());
        state::write_i64(&mut d, state::asset::REF_AT, now);
    }
    Ok(())
}
