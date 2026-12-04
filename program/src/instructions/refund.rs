//! `refund` (close vote, permissionless): once a round is settled, a vote record of a proposal that did not win is
//! closed and its rent goes back to the voter. (Votes never held tokens: there is nothing else to return. Winners'
//! records close in `claim_reward`.)
//!
//! Accounts: 0 voter [writable], 1 coin, 2 proposal, 3 vote record [writable].
//! Data:     none.

use pinocchio::{error::ProgramError, AccountView, ProgramResult};

use crate::{error::MutareError, state, util};

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
    util::log("Instruction: CloseVote");
    let [voter, coin, proposal, vote, ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    util::done(data, 0)?;
    util::coin_of(coin)?;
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
    {
        let mut p = proposal.try_borrow_mut()?;
        let n = state::read_u32(&p, state::proposal::OPEN_VOTES).saturating_sub(1);
        state::write_u32(&mut p, state::proposal::OPEN_VOTES, n);
    }
    util::close_to(vote, voter)
}
