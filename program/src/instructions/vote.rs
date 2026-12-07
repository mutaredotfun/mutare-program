//! `vote`: a holder of at least MIN_VOTE_TOKENS backs one proposal of the running round with their wallet's balance of
//! the coin. Nothing leaves the wallet: the vote record keeps the balance it read and the token account it read it
//! from. One vote per wallet per round; voting again (same proposal, round still running) refreshes it to the wallet's
//! current balance. `recount` lowers it later if the wallet holds less.
//!
//! A round holds at most MAX_ROUND_VOTES vote records (the crank re-checks every one in the settle's slot). In a full
//! round a new vote names a vote to replace: it takes that place only if that vote's wallet now holds less than the new
//! voter's (the replaced record closes, its rent back to its voter). A bag passed between wallets to fill the round
//! leaves those wallets empty, so any real holder can replace them.
//!
//! Accounts: 0 voter [signer, writable], 1 coin [writable], 2 proposal [writable], 3 voter's token account of the coin,
//!           4 vote record [writable] (`["vote", coin, round, voter]`), 5 system program, then only when the round is
//!           full: 6 the vote record to replace [writable], 7 the token account it voted from, 8 its voter [writable],
//!           9 its proposal [writable].
//! Data:     vote_bump u8.

use pinocchio::{cpi::{Seed, Signer}, error::ProgramError, AccountView, ProgramResult};

use crate::{consts, error::MutareError, state, util};

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
    let [voter, coin, proposal, voter_token, vote, system, rest @ ..] = accounts else {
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
    util::check_current(proposal)?;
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
    if balance < consts::MIN_VOTE_TOKENS {
        return Err(MutareError::NotHolder.into());
    }

    let rb = round.to_le_bytes();
    let vote_addr = util::derive_canonical(&[state::VOTE_SEED, coin.address().as_ref(), &rb, voter.address().as_ref()], vote_bump)?;
    util::expect(vote, &vote_addr)?;
    let new = !vote.owned_by(&crate::ID);
    if new {
        // A full round: the named vote gives way if its wallet now holds less than this one.
        let full = state::read_u32(&coin.try_borrow()?, state::coin::ROUND_VOTES) >= consts::MAX_ROUND_VOTES;
        if full {
            let [old, old_token, old_voter, old_proposal, ..] = rest else {
                return Err(MutareError::RoundFull.into());
            };
            replace(coin, &mint, round, old, old_token, old_voter, old_proposal, balance)?;
        } else {
            let mut c = coin.try_borrow_mut()?;
            let n = state::read_u32(&c, state::coin::ROUND_VOTES) + 1;
            state::write_u32(&mut c, state::coin::ROUND_VOTES, n);
        }
    }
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

/// Closes `old` (a vote of this round) for a new vote of `balance`, if `old`'s wallet now holds less.
#[allow(clippy::too_many_arguments)]
fn replace(
    coin: &AccountView,
    mint: &pinocchio::Address,
    round: u64,
    old: &mut AccountView,
    old_token: &AccountView,
    old_voter: &mut AccountView,
    old_proposal: &mut AccountView,
    balance: u64,
) -> ProgramResult {
    util::check_owned(old, state::VOTE_DISC, state::VOTE_LEN)?;
    let (pround, _) = util::proposal_of(old_proposal, coin.address())?;
    let (amount, voter) = {
        let v = old.try_borrow()?;
        if pround != round
            || state::read_u64(&v, state::vote::ROUND) != round
            || state::read_32(&v, state::vote::PROPOSAL) != *old_proposal.address().as_array()
            || state::read_32(&v, state::vote::TOKEN) != *old_token.address().as_array()
            || state::read_32(&v, state::vote::VOTER) != *old_voter.address().as_array()
        {
            return Err(MutareError::InvalidAccount.into());
        }
        (state::read_u64(&v, state::vote::AMOUNT), state::read_32(&v, state::vote::VOTER))
    };
    if util::held_by(old_token, mint, &voter) >= balance {
        return Err(MutareError::RoundFull.into());
    }
    {
        let mut p = old_proposal.try_borrow_mut()?;
        let t = state::read_u64(&p, state::proposal::TOTAL).saturating_sub(amount);
        state::write_u64(&mut p, state::proposal::TOTAL, t);
        let n = state::read_u32(&p, state::proposal::OPEN_VOTES).saturating_sub(1);
        state::write_u32(&mut p, state::proposal::OPEN_VOTES, n);
    }
    util::close_to(old, old_voter)
}
