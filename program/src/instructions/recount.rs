//! `recount` (permissionless): re-reads voters' wallets and LOWERS each vote to what the wallet holds now (never
//! raises it). Allowed while the round runs and through its CHECK_SECS window, until it is settled. The crank runs it
//! over every vote, again and again, in that window: a token sold or moved to a second wallet after voting stops
//! counting, so one bag can't be counted twice.
//!
//! Accounts: 0 coin, then pairs of [vote record [writable], the token account it voted from]. Each vote's proposal
//!           must follow its pair when it changes: the list is grouped as
//!           proposal [writable], (vote, token)*, proposal, (vote, token)*, ...
//! Data:     none.

use pinocchio::{error::ProgramError, AccountView, ProgramResult};

use crate::{consts, error::MutareError, state, util};

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
    util::log("Instruction: Recount");
    util::done(data, 0)?;
    let (coin, rest) = accounts.split_first_mut().ok_or(ProgramError::NotEnoughAccountKeys)?;
    let (mint, _) = util::coin_of(coin)?;
    let round = {
        let c = coin.try_borrow()?;
        if c[state::coin::ROUND_OPEN] != 1 {
            return Err(MutareError::NoRound.into());
        }
        state::read_u64(&c, state::coin::ROUND)
    };
    let mut i = 0;
    while i < rest.len() {
        // A proposal of this round, followed by its votes.
        let (proposal, more) = rest[i..].split_first_mut().ok_or(ProgramError::NotEnoughAccountKeys)?;
        let (pround, _) = util::proposal_of(proposal, coin.address())?;
        if pround != round {
            return Err(MutareError::InvalidAccount.into());
        }
        let mut j = 0;
        let mut lowered: u64 = 0;
        while j + 1 < more.len() && more[j].owned_by(&crate::ID) && more[j].data_len() == state::VOTE_LEN {
            let (head, tail) = more.split_at_mut(j + 1);
            let (vote, token) = (&mut head[j], &tail[0]);
            util::check_owned(vote, state::VOTE_DISC, state::VOTE_LEN)?;
            let (amount, voter) = {
                let v = vote.try_borrow()?;
                if state::read_32(&v, state::vote::PROPOSAL) != *proposal.address().as_array()
                    || state::read_32(&v, state::vote::TOKEN) != *token.address().as_array()
                {
                    return Err(MutareError::InvalidAccount.into());
                }
                (state::read_u64(&v, state::vote::AMOUNT), state::read_32(&v, state::vote::VOTER))
            };
            // What the wallet holds now: a closed account, or one no longer the voter's account of this coin, holds 0.
            let now = if token.lamports() == 0 || !(token.owned_by(&consts::TOKEN_PROGRAM) || token.owned_by(&consts::TOKEN_2022_PROGRAM)) {
                0
            } else {
                match util::token_account(token) {
                    Ok((m, o, a)) if m == mint && *o.as_array() == voter => a,
                    _ => 0,
                }
            };
            if now < amount {
                state::write_u64(&mut vote.try_borrow_mut()?, state::vote::AMOUNT, now);
                lowered += amount - now;
            }
            j += 2;
        }
        if lowered > 0 {
            let mut p = proposal.try_borrow_mut()?;
            let t = state::read_u64(&p, state::proposal::TOTAL).saturating_sub(lowered);
            state::write_u64(&mut p, state::proposal::TOTAL, t);
        }
        i += 1 + j;
    }
    Ok(())
}
