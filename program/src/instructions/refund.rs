//! `refund` (close vote, permissionless): once a round is settled, a vote of a proposal that did not win gets its
//! locked tokens back and its record is closed, the rent to the voter. (Winners' votes close in `claim_reward`.)
//!
//! Accounts: 0 voter [writable], 1 coin, 2 proposal [writable], 3 vote record [writable], then for a proposal whose
//!           votes lock tokens: 4 the proposal's vault [writable], 5 a token account of the coin owned by the voter
//!           [writable], 6 SPL Token program.
//! Data:     none.

use pinocchio::{error::ProgramError, AccountView, ProgramResult};

use crate::{error::MutareError, state, util};

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
    util::log("Instruction: CloseVote");
    let [voter, coin, proposal, vote, rest @ ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    util::done(data, 0)?;
    let (mint, bump) = util::coin_of(coin)?;
    let (round, _) = util::proposal_of(proposal, coin.address())?;
    util::check_owned(vote, state::VOTE_DISC, state::VOTE_LEN)?;
    {
        let v = vote.try_borrow()?;
        if state::read_32(&v, state::vote::PROPOSAL) != *proposal.address().as_array()
            || state::read_32(&v, state::vote::VOTER) != *voter.address().as_array()
        {
            return Err(MutareError::InvalidAccount.into());
        }
    }
    let closable = {
        let p = proposal.try_borrow()?;
        let c = coin.try_borrow()?;
        let settled = state::read_u64(&c, state::coin::ROUND) > round || c[state::coin::ROUND_OPEN] == 0;
        match p[state::proposal::STATUS] {
            state::STATUS_LOST => true,
            state::STATUS_OPEN => settled,
            _ => false,
        }
    };
    if !closable {
        return Err(MutareError::NotRefundable.into());
    }
    if util::is_escrow(proposal) {
        let [vault, voter_token, token, ..] = rest else {
            return Err(ProgramError::NotEnoughAccountKeys);
        };
        util::check_vault(proposal, vault)?;
        util::check_token_owner(voter_token, &mint, voter.address())?;
        let amount = state::read_u64(&vote.try_borrow()?, state::vote::AMOUNT);
        util::vault_pay(token, vault, voter_token, coin, &mint, bump, amount)?;
    }
    {
        let mut p = proposal.try_borrow_mut()?;
        let n = state::read_u32(&p, state::proposal::OPEN_VOTES).saturating_sub(1);
        state::write_u32(&mut p, state::proposal::OPEN_VOTES, n);
    }
    util::close_to(vote, voter)
}
