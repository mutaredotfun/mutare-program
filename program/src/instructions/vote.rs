//! `vote`: a holder backs one proposal of the running round with their wallet's balance of the coin. Nothing leaves
//! the wallet: the vote record keeps the balance it read and the token account it read it from. One vote per wallet
//! per round; voting again (same proposal, round still running) refreshes it to the wallet's current balance.
//! `recount` lowers it later if the wallet holds less.
//!
//! Accounts: 0 voter [signer, writable], 1 coin, 2 proposal [writable], 3 voter's token account of the coin,
//!           4 vote record [writable] (`["vote", coin, round, voter]`), 5 system program.
//! Data:     vote_bump u8.

use pinocchio::{cpi::{Seed, Signer}, error::ProgramError, AccountView, ProgramResult};

use crate::{consts, error::MutareError, state, util};

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
    let [voter, coin, proposal, voter_token, vote, system, ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    let mut off = 0;
    let vote_bump = util::take_u8(data, &mut off)?;
    util::done(data, off)?;
    if !voter.is_signer() {
        return Err(MutareError::InvalidAccount.into());
    }
    util::expect(system, &consts::SYSTEM_PROGRAM)?;
    let (mint, _) = util::coin_of(coin)?;
    let (round, _) = util::proposal_of(proposal, coin.address())?;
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
    let (tmint, towner, balance) = util::token_account(voter_token)?;
    if tmint != mint || towner != *voter.address() {
        return Err(MutareError::InvalidAccount.into());
    }
    if balance == 0 {
        return Err(MutareError::ZeroAmount.into());
    }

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
    {
        let mut d = vote.try_borrow_mut()?;
        state::write_u64(&mut d, state::vote::AMOUNT, balance);
        d[state::vote::TOKEN].copy_from_slice(voter_token.address().as_ref());
    }
    let mut p = proposal.try_borrow_mut()?;
    let t = (state::read_u64(&p, state::proposal::TOTAL) - before).checked_add(balance).ok_or(ProgramError::ArithmeticOverflow)?;
    state::write_u64(&mut p, state::proposal::TOTAL, t);
    if new {
        let n = state::read_u32(&p, state::proposal::OPEN_VOTES) + 1;
        state::write_u32(&mut p, state::proposal::OPEN_VOTES, n);
    }
    Ok(())
}
