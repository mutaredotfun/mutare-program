//! `close_proposal` (permissionless): returns a finished proposal's rent to its proposer once every vote record of
//! it has been closed. A proposal that LOST is closed; one that WON stays on chain as the coin's history (its name /
//! pool, round, votes and reward).
//!
//! Accounts: 0 proposer [writable], 1 coin, 2 proposal [writable], 3 (optional for older proposals) the proposer's
//!           ticket for the proposal's round [writable] (`["ticket", coin, round, proposer]`), closed too (a winner's as
//!           well), then for a proposal whose votes lock tokens: 4 the proposal's vault [writable], 5 a token account of
//!           the coin owned by the proposer [writable], 6 SPL Token program. The proposer's stake (and anything else
//!           left in the vault) goes back to them and the vault is closed, its rent to the proposer - a winner's too.
//! Data:     none.

use pinocchio::{error::ProgramError, AccountView, ProgramResult};

use crate::{error::MutareError, state, util};

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
    util::log("Instruction: CloseProposal");
    let [proposer, coin, proposal, rest @ ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    util::done(data, 0)?;
    let (mint, bump) = util::coin_of(coin)?;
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
    if util::is_escrow(proposal) {
        let [_, vault, proposer_token, token, ..] = rest else {
            return Err(ProgramError::NotEnoughAccountKeys);
        };
        util::check_vault(proposal, vault)?;
        util::expect(token, &crate::consts::TOKEN_PROGRAM)?;
        if vault.lamports() > 0 {
            util::check_token_owner(proposer_token, &mint, proposer.address())?;
            // Every vote is closed: what is left is the stake (plus anything sent to the vault).
            let left = util::token_account(vault)?.2;
            util::vault_pay(token, vault, proposer_token, coin, &mint, bump, left)?;
            let cs = util::CoinSigner::new(&mint, bump);
            let seeds = cs.seeds();
            crate::cpi::close_account(token, vault, proposer, coin, &[pinocchio::cpi::Signer::from(&seeds)])?;
        }
        state::write_u64(&mut proposal.try_borrow_mut()?, state::proposal::STAKE, 0);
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
