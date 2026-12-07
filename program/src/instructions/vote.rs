//! `vote`: a holder backs one proposal of the running round by LOCKING tokens in the proposal's vault. A token counts
//! once, wherever it moves afterwards: the tokens are in the vault, not in a wallet. One vote record per wallet per
//! round; voting again (same proposal, round still running) locks `amount` more. `unvote` takes tokens back while the
//! round runs; after the round, `refund` (a proposal that did not win) or `claim_reward` (one that won) returns them.
//!
//! Accounts: 0 voter [signer, writable], 1 coin, 2 proposal [writable], 3 voter's token account of the coin
//!           [writable], 4 vote record [writable] (`["vote", coin, round, voter]`), 5 system program,
//!           6 the proposal's vault [writable] (`["vault", proposal]`), 7 SPL Token program.
//! Data:     vote_bump u8, amount u64 (tokens to lock, base units).

use pinocchio::{cpi::{Seed, Signer}, error::ProgramError, AccountView, ProgramResult};

use crate::{consts, cpi, error::MutareError, state, util};

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
    let [voter, coin, proposal, voter_token, vote, system, vault, token, ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    let mut off = 0;
    let vote_bump = util::take_u8(data, &mut off)?;
    let amount = util::take_u64(data, &mut off)?;
    util::done(data, off)?;
    if !voter.is_signer() {
        return Err(MutareError::InvalidAccount.into());
    }
    if amount == 0 {
        return Err(MutareError::ZeroAmount.into());
    }
    util::expect(system, &consts::SYSTEM_PROGRAM)?;
    util::expect(token, &consts::TOKEN_PROGRAM)?;
    let (mint, _) = util::coin_of(coin)?;
    let (round, _) = util::proposal_of(proposal, coin.address())?;
    util::check_current(proposal)?;
    util::check_vault(proposal, vault)?;
    util::log(match proposal.try_borrow()?[state::proposal::KIND] { state::KIND_REPOOL => "Instruction: VotePool", state::KIND_FEES => "Instruction: VoteFees", _ => "Instruction: VoteName" });
    {
        let c = coin.try_borrow()?;
        if c[state::coin::ROUND_OPEN] != 1 || state::read_u64(&c, state::coin::ROUND) != round {
            return Err(MutareError::ProposalClosed.into());
        }
        if util::now()? >= state::read_i64(&c, state::coin::ROUND_END) {
            return Err(MutareError::RoundEnded.into());
        }
    }
    util::check_token_owner(voter_token, &mint, voter.address())?;

    let rb = round.to_le_bytes();
    let vote_addr = util::derive_canonical(&[state::VOTE_SEED, coin.address().as_ref(), &rb, voter.address().as_ref()], vote_bump)?;
    util::expect(vote, &vote_addr)?;
    let new = !vote.owned_by(&crate::ID);
    let before = if new {
        let vb = [vote_bump];
        let seeds = [Seed::from(state::VOTE_SEED), Seed::from(coin.address().as_ref()), Seed::from(&rb[..]), Seed::from(voter.address().as_ref()), Seed::from(&vb[..])];
        util::create_account(voter, vote, state::VOTE_LEN, &crate::ID, &[Signer::from(&seeds)])?;
        let mut d = vote.try_borrow_mut()?;
        d[0] = state::VOTE_DISC;
        d[state::vote::BUMP] = vote_bump;
        d[state::vote::PROPOSAL].copy_from_slice(proposal.address().as_ref());
        d[state::vote::VOTER].copy_from_slice(voter.address().as_ref());
        state::write_u64(&mut d, state::vote::ROUND, round);
        0
    } else {
        util::check_owned(vote, state::VOTE_DISC, state::VOTE_LEN)?;
        let d = vote.try_borrow()?;
        if state::read_32(&d, state::vote::PROPOSAL) != *proposal.address().as_array() {
            return Err(MutareError::AlreadyVoted.into());
        }
        state::read_u64(&d, state::vote::AMOUNT)
    };
    // Lock the tokens (the voter signs; a short balance fails in the token program).
    cpi::token_transfer(token, voter_token, vault, voter, amount, &[])?;
    {
        let mut d = vote.try_borrow_mut()?;
        state::write_u64(&mut d, state::vote::AMOUNT, before.checked_add(amount).ok_or(ProgramError::ArithmeticOverflow)?);
        d[state::vote::TOKEN].copy_from_slice(voter_token.address().as_ref());
    }
    let mut p = proposal.try_borrow_mut()?;
    let t = state::read_u64(&p, state::proposal::TOTAL).checked_add(amount).ok_or(ProgramError::ArithmeticOverflow)?;
    state::write_u64(&mut p, state::proposal::TOTAL, t);
    if new {
        let n = state::read_u32(&p, state::proposal::OPEN_VOTES) + 1;
        state::write_u32(&mut p, state::proposal::OPEN_VOTES, n);
    }
    Ok(())
}

/// `unvote`: while the round runs, a voter takes `amount` of their locked tokens back (all of them closes the vote
/// record, its rent back to the voter).
///
/// Accounts: 0 voter [signer, writable], 1 coin, 2 proposal [writable], 3 vote record [writable], 4 the proposal's
///           vault [writable], 5 voter's token account of the coin [writable], 6 SPL Token program.
/// Data:     amount u64.
pub fn unvote(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
    util::log("Instruction: Unvote");
    let [voter, coin, proposal, vote, vault, voter_token, token, ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    let mut off = 0;
    let amount = util::take_u64(data, &mut off)?;
    util::done(data, off)?;
    if !voter.is_signer() {
        return Err(MutareError::InvalidAccount.into());
    }
    if amount == 0 {
        return Err(MutareError::ZeroAmount.into());
    }
    let (mint, bump) = util::coin_of(coin)?;
    let (round, _) = util::proposal_of(proposal, coin.address())?;
    util::check_current(proposal)?;
    util::check_vault(proposal, vault)?;
    {
        let c = coin.try_borrow()?;
        if c[state::coin::ROUND_OPEN] != 1 || state::read_u64(&c, state::coin::ROUND) != round {
            return Err(MutareError::ProposalClosed.into());
        }
        if util::now()? >= state::read_i64(&c, state::coin::ROUND_END) {
            return Err(MutareError::RoundEnded.into());
        }
    }
    util::check_owned(vote, state::VOTE_DISC, state::VOTE_LEN)?;
    let held = {
        let v = vote.try_borrow()?;
        if state::read_32(&v, state::vote::PROPOSAL) != *proposal.address().as_array()
            || state::read_32(&v, state::vote::VOTER) != *voter.address().as_array()
        {
            return Err(MutareError::InvalidAccount.into());
        }
        state::read_u64(&v, state::vote::AMOUNT)
    };
    if amount > held {
        return Err(MutareError::InvalidInstructionData.into());
    }
    util::check_token_owner(voter_token, &mint, voter.address())?;
    util::vault_pay(token, vault, voter_token, coin, &mint, bump, amount)?;
    {
        let mut p = proposal.try_borrow_mut()?;
        let t = state::read_u64(&p, state::proposal::TOTAL).saturating_sub(amount);
        state::write_u64(&mut p, state::proposal::TOTAL, t);
        if amount == held {
            let n = state::read_u32(&p, state::proposal::OPEN_VOTES).saturating_sub(1);
            state::write_u32(&mut p, state::proposal::OPEN_VOTES, n);
        }
    }
    if amount == held {
        return util::close_to(vote, voter);
    }
    state::write_u64(&mut vote.try_borrow_mut()?, state::vote::AMOUNT, held - amount);
    Ok(())
}
