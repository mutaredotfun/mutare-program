//! Mutare: coins whose name and pool their holders change, voting with their wallet balance.
//!
//! A coin is launched by `launch` (a fresh SPL mint with Metaplex metadata, the whole supply to the dev) and, in
//! the same transaction, a Meteora DAMM v2 pool seeded with that supply and created with the coin's PDA as the pool
//! CREATOR, so the liquidity position belongs to Mutare from the first block. `register_pool` checks that pool and
//! binds it to the coin. From then on the program is the only thing that can rename the coin:
//!
//! 1. `propose` - any holder opens a proposal (new name, ticker, metadata URI, content hash). The first proposal
//!    opens a round; every proposal in the round gets its own vault, and the proposer locks MIN_PROPOSER_TOKENS in it.
//! 2. `vote` - a holder backs one proposal per round by locking tokens in its vault (`unvote` takes them back while
//!    the round runs). A locked token counts once: moving it to another wallet is impossible until the round ends.
//! 3. `settle` - anyone, once the round ended. The proposal with the most locked votes passes if they reach
//!    PASS_BPS of the supply: the program signs the Metaplex rename and the coin cools down. Nothing is burned.
//! 4. `refund` (close vote) - a vote of a proposal that did not win gets its tokens and its rent back.
//! 5. `collect_fees` - the pool position's trading fees (SOL) come to the coin; PLATFORM_FEE_BPS goes to the
//!    treasury. `claim_reward` - the SOL waiting when a rename passes is shared among that proposal's voters, in
//!    proportion to what they burned.
//! 6. Pool moves: a proposal can instead name a new pair asset (one with a Pyth feed in the on-chain asset list). When it passes (REPOOL_PASS_BPS),
//!    the crank moves the coin's liquidity: `repool_withdraw` (out of the old pool into the coin's agent),
//!    `repool_swap` (old asset for new, at the crank's market quote), `repool_create` (a new DAMM v2 pool owned by the
//!    coin, refused unless it took nearly all of both sides).

/// A public memo's text, prefixed "Mutare: ".
macro_rules! brand {
    ($s:literal) => {
        concat!("Mutare: ", $s)
    };
}

pub mod consts;
pub mod cpi;
pub mod error;
pub mod instructions;
pub mod state;
pub mod util;

use pinocchio::{address::address_eq, error::ProgramError, AccountView, Address, ProgramResult};

#[cfg(feature = "devnet")]
pinocchio::address::declare_id!("33U6dRYzdrZGKsojbpKotvQZG974ZEG8Xhhf2srTJe3U");
#[cfg(feature = "mainnet")]
pinocchio::address::declare_id!("MUTAREePjrAzDJ5T6zVbKa7eWVQRCZdAfcdSQNnCT65");

pub mod tag {
    pub const LAUNCH: u8 = 0;
    pub const REGISTER_POOL: u8 = 1;
    pub const PROPOSE: u8 = 2;
    pub const VOTE: u8 = 3;
    pub const SETTLE: u8 = 4;
    pub const REFUND: u8 = 5;
    pub const CLAIM_REWARD: u8 = 6;
    pub const COLLECT_FEES: u8 = 7;
    pub const REPOOL_WITHDRAW: u8 = 8;
    pub const REPOOL_SWAP: u8 = 9;
    pub const REPOOL_CREATE: u8 = 10;
    // 11 was claim_dev_tokens (the dev escrow, removed).
    pub const CLOSE_PROPOSAL: u8 = 12;
    // 13 was recount (votes read from wallets; votes now lock their tokens).
    pub const AIRDROP: u8 = 14;
    pub const BUYBACK: u8 = 15;
    pub const MIGRATE: u8 = 16;
    pub const ADD_ASSET: u8 = 17;
    pub const SET_ASSET: u8 = 18;
    pub const SET_ASSET_PRICE: u8 = 19;
    pub const REPOOL_CANCEL: u8 = 20;
    pub const UNVOTE: u8 = 21;
}

#[cfg(all(feature = "bpf-entrypoint", not(feature = "no-entrypoint")))]
mod entrypoint {
    pinocchio::entrypoint!(crate::process_instruction);
}

pub fn process_instruction(program_id: &Address, accounts: &mut [AccountView], instruction_data: &[u8]) -> ProgramResult {
    if !address_eq(program_id, &crate::ID) {
        return Err(ProgramError::IncorrectProgramId);
    }
    let (ix, data) = instruction_data.split_first().ok_or(ProgramError::InvalidInstructionData)?;
    match *ix {
        tag::LAUNCH => instructions::launch::process(accounts, data),
        tag::REGISTER_POOL => instructions::register_pool::process(accounts, data),
        tag::PROPOSE => instructions::propose::process(accounts, data),
        tag::VOTE => instructions::vote::process(accounts, data),
        tag::SETTLE => instructions::settle::process(accounts, data),
        tag::REFUND => instructions::refund::process(accounts, data),
        tag::CLAIM_REWARD => instructions::claim_reward::process(accounts, data),
        tag::COLLECT_FEES => instructions::collect_fees::process(accounts, data),
        tag::REPOOL_WITHDRAW => instructions::repool_withdraw::process(accounts, data),
        tag::REPOOL_SWAP => instructions::repool_swap::process(accounts, data),
        tag::REPOOL_CREATE => instructions::repool_create::process(accounts, data),
        tag::CLOSE_PROPOSAL => instructions::close_proposal::process(accounts, data),
        tag::AIRDROP => instructions::airdrop::process(accounts, data),
        tag::BUYBACK => instructions::buyback::process(accounts, data),
        tag::MIGRATE => instructions::migrate::process(accounts, data),
        tag::ADD_ASSET => instructions::asset::add(accounts, data),
        tag::SET_ASSET => instructions::asset::set(accounts, data),
        tag::SET_ASSET_PRICE => instructions::asset::set_price(accounts, data),
        tag::REPOOL_CANCEL => instructions::repool_cancel::process(accounts, data),
        tag::UNVOTE => instructions::vote::unvote(accounts, data),
        _ => Err(ProgramError::InvalidInstructionData),
    }
}
