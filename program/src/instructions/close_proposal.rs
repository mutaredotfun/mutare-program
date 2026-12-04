//! `close_proposal` (permissionless): returns a finished proposal's rent to its proposer once every vote record of
//! it has been closed. A proposal that LOST is closed; one that WON stays on chain as the coin's history (its name /
//! pool, round, votes and reward).
//!
//! Accounts: 0 proposer [writable], 1 coin, 2 proposal [writable], 3 (optional) the proposer's ticket for the
//!           proposal's round [writable] (`["ticket", coin, round, proposer]`), closed too (a winner's as well).
//! Data:     none.

use pinocchio::{error::ProgramError, AccountView, ProgramResult};

use crate::{error::MutareError, state, util};

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
    util::log("Instruction: CloseProposal");
    let [proposer, coin, proposal, rest @ ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    util::done(data, 0)?;
    util::coin_of(coin)?;
    let (round, _) = util::proposal_of(proposal, coin.address())?;
    let (status, open_votes) = {
        let p = proposal.try_borrow()?;
        if state::read_32(&p, state::proposal::PROPOSER) != *proposer.address().as_array() {
            return Err(MutareError::InvalidAccount.into());
        }
        (p[state::proposal::STATUS], state::read_u32(&p, state::proposal::OPEN_VOTES))
    };
    let settled = {
        let c = coin.try_borrow()?;
        state::read_u64(&c, state::coin::ROUND) > round || c[state::coin::ROUND_OPEN] == 0
    };
    let lost = status == state::STATUS_LOST || (status == state::STATUS_OPEN && settled);
    if !(lost || status == state::STATUS_WON) || open_votes != 0 {
        return Err(MutareError::NotRefundable.into()); // still running, or votes not closed
    }
    if let Some(ticket) = rest.first_mut() {
        let (t, _) = pinocchio::Address::find_program_address(
            &[state::TICKET_SEED, coin.address().as_ref(), &round.to_le_bytes(), proposer.address().as_ref()],
            &crate::ID,
        );
        if ticket.address() == &t && ticket.owned_by(&crate::ID) {
            util::close_to(ticket, proposer)?;
        }
    }
    if !lost {
        return Ok(()); // a winner stays on chain as the coin's history
    }
    util::close_to(proposal, proposer)
}
