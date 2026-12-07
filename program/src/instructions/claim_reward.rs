//! `claim_reward` (permissionless): pays one voter of a proposal that WON their share of its reward - the proposal's
//! reward times their counted balance over all the counted votes for it - in the reward's asset (the coin's pair asset when the
//! proposal won) to their own token account, and closes their vote record (rent to the voter). When the last voter
//! has claimed, any rounding dust is released.
//!
//! Accounts: 0 voter [writable], 1 coin [writable], 2 proposal [writable], 3 vote record [writable],
//!           4 the coin's fee account for the reward asset [writable] (its ATA), 5 voter's token account of the reward
//!           asset [writable], 6 reward asset mint, 7 its token program (SPL Token or Token-2022), then for a
//!           proposal whose votes lock tokens (their tokens come back here too): 8 the proposal's vault [writable],
//!           9 a token account of the coin owned by the voter [writable], 10 SPL Token program.
//! Data:     none.

use pinocchio::{cpi::Signer, error::ProgramError, AccountView, Address, ProgramResult};

use crate::{
    cpi,
    error::MutareError,
    state,
    util::{self, CoinSigner},
};

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
    util::log("Instruction: ClaimReward");
    let [voter, coin, proposal, vote, fee_account, voter_account, reward_mint, reward_program, rest @ ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    util::done(data, 0)?;
    let (mint, bump) = util::coin_of(coin)?;
    util::proposal_of(proposal, coin.address())?;
    util::check_owned(vote, state::VOTE_DISC, state::VOTE_LEN)?;
    let amount = {
        let v = vote.try_borrow()?;
        if state::read_32(&v, state::vote::PROPOSAL) != *proposal.address().as_array()
            || state::read_32(&v, state::vote::VOTER) != *voter.address().as_array()
        {
            return Err(MutareError::InvalidAccount.into());
        }
        state::read_u64(&v, state::vote::AMOUNT)
    };
    let reward_asset = Address::new_from_array(state::read_32(&proposal.try_borrow()?, state::proposal::REWARD_MINT));
    util::expect(reward_mint, &reward_asset)?;
    util::mint_program(reward_mint, reward_program)?;
    util::expect(fee_account, &util::ata_with(coin.address(), &reward_asset, reward_program.address()))?;
    let (wmint, wowner, _) = util::token_account(voter_account)?;
    if wmint != reward_asset || wowner != *voter.address() {
        return Err(MutareError::InvalidAccount.into());
    }

    let (share, release) = {
        let mut p = proposal.try_borrow_mut()?;
        if p[state::proposal::STATUS] != state::STATUS_WON {
            return Err(MutareError::NotWinner.into());
        }
        let reward = state::read_u64(&p, state::proposal::REWARD);
        let total = state::read_u64(&p, state::proposal::TOTAL);
        let share = if total == 0 { 0 } else { (reward as u128 * amount as u128 / total as u128) as u64 };
        let paid = state::read_u64(&p, state::proposal::REWARD_PAID) + share;
        state::write_u64(&mut p, state::proposal::REWARD_PAID, paid);
        let open = state::read_u32(&p, state::proposal::OPEN_VOTES).saturating_sub(1);
        state::write_u32(&mut p, state::proposal::OPEN_VOTES, open);
        (share, if open == 0 { reward.saturating_sub(paid) } else { 0 })
    };
    if util::is_escrow(proposal) {
        let [vault, voter_token, token, ..] = rest else {
            return Err(ProgramError::NotEnoughAccountKeys);
        };
        util::check_vault(proposal, vault)?;
        util::check_token_owner(voter_token, &mint, voter.address())?;
        util::vault_pay(token, vault, voter_token, coin, &mint, bump, amount)?;
    }
    if share > 0 {
        let cs = CoinSigner::new(&mint, bump);
        let seeds = cs.seeds();
        let decimals = util::mint_decimals(reward_mint)?;
        cpi::transfer_checked(reward_program, fee_account, reward_mint, voter_account, coin, share, decimals, &[Signer::from(&seeds)])?;
    }
    // The reward's own asset book (a pool move does not touch what an older asset still owes).
    let r = util::book(coin, state::coin::RESERVED_BY, &reward_asset)?.saturating_sub(share + release);
    util::set_book(coin, state::coin::RESERVED_BY, &reward_asset, r)?;
    util::close_to(vote, voter)
}
