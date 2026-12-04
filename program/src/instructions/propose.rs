//! `propose`: a holder (any wallet holding at least MIN_PROPOSER_TOKENS of the coin, signing) proposes a new name, ticker and metadata URI for a coin. The first proposal after a settled
//! round (and after the cooldown) opens a new round of ROUND_SECS.
//!
//! Accounts: 0 proposer [signer, writable], 1 coin [writable], 2 proposal [writable]
//!           (`["proposal", coin, round, index]` - round and index are the ones this call will use), 3 mint,
//!           4 proposer's token account of the coin, 5 system program, 6 the proposer's ticket for this round [writable]
//!           (`["ticket", coin, round, proposer]`: one proposal per wallet per round),
//!           7 (pool move only) the target asset's record (`["asset", target]`), 8 (pool move only) the DAMM v2
//!           customizable pool address of the pair (`["cpool", max(mint, target), min(mint, target)]`): it must not exist
//!           (no moving back to an asset the coin was paired with before).
//!           No fee: the proposer only pays the proposal's rent, returned by `close_proposal`.
//! Data:     proposal_bump u8, kind u8, then
//!           kind 0 (new name): name, symbol, uri (u8 len + bytes each), content_hash [32]
//!           kind 1 (pool move): target asset mint [32] (an enabled asset with a Pyth feed, not the current one; the
//!           coin's current pair must have a feed too), content_hash [32]
//!           kind 2 (fee direction): fee_to u8 (FEE_DEV / FEE_BURN / FEE_HOLDERS, not the current one), content_hash [32].

use pinocchio::{cpi::{Seed, Signer}, error::ProgramError, AccountView, ProgramResult};

use crate::{consts, error::MutareError, state, util};

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
    let [proposer, coin, proposal, mint, proposer_token, system, ticket, rest @ ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    let mut off = 0;
    let proposal_bump = util::take_u8(data, &mut off)?;
    let kind = util::take_u8(data, &mut off)?;
    let (mut name, mut symbol, mut uri, mut target): (&[u8], &[u8], &[u8], [u8; 32]) = (&[], &[], &[], [0; 32]);
    match kind {
        state::KIND_RENAME => {
            name = util::take_str(data, &mut off, consts::MAX_NAME, false)?;
            symbol = util::take_str(data, &mut off, consts::MAX_SYMBOL, false)?;
            uri = util::take_str(data, &mut off, consts::MAX_URI, true)?;
        }
        state::KIND_REPOOL => target = *util::take::<32>(data, &mut off)?,
        state::KIND_FEES => target[0] = util::take_u8(data, &mut off)?,
        _ => return Err(MutareError::InvalidInstructionData.into()),
    }
    let hash = *util::take::<32>(data, &mut off)?;
    util::log(match kind { state::KIND_REPOOL => "Instruction: ProposePool", state::KIND_FEES => "Instruction: ProposeFees", _ => "Instruction: ProposeName" });
    util::done(data, off)?;

    if !proposer.is_signer() {
        return Err(MutareError::InvalidAccount.into());
    }
    if kind == state::KIND_REPOOL {
        let a = util::asset_of(rest.first().ok_or(ProgramError::NotEnoughAccountKeys)?, &pinocchio::Address::new_from_array(target))?;
        if !a.enabled || a.feed.is_none() {
            return Err(MutareError::InvalidPoolAsset.into());
        }
        // Only to an asset the coin has never been paired with: DAMM allows one customizable pool per pair, and a
        // second visit could only open a full-range pool, which would re-price the coin far down.
        let cpool = rest.get(1).ok_or(ProgramError::NotEnoughAccountKeys)?;
        let m = *mint.address().as_array();
        let (hi, lo) = if m > target { (m, target) } else { (target, m) };
        let (want, _) = pinocchio::Address::find_program_address(&[b"cpool", &hi, &lo], &consts::DAMM_V2);
        util::expect(cpool, &want)?;
        if cpool.lamports() > 0 || cpool.data_len() > 0 {
            return Err(MutareError::PairUsedBefore.into());
        }
    }
    util::expect(system, &consts::SYSTEM_PROGRAM)?;
    let (mint_addr, _) = util::coin_of(coin)?;
    util::expect(mint, &mint_addr)?;
    let (tmint, towner, tamount) = util::token_account(proposer_token)?;
    if tmint != mint_addr || towner != *proposer.address() || tamount < consts::MIN_PROPOSER_TOKENS {
        return Err(MutareError::NotHolder.into());
    }

    // The round this proposal joins (or opens).
    let now = util::now()?;
    let (round, index) = {
        let mut d = coin.try_borrow_mut()?;
        if d[state::coin::POOL] == [0u8; 32] {
            return Err(MutareError::NotRegistered.into());
        }
        if d[state::coin::MOVE_STAGE] != state::MOVE_NONE {
            return Err(MutareError::MoveInProgress.into());
        }
        if kind == state::KIND_REPOOL && (target == d[state::coin::QUOTE] || d[state::coin::QUOTE_MOVABLE] != 1) {
            return Err(MutareError::InvalidPoolAsset.into());
        }
        if kind == state::KIND_FEES && (!(state::FEE_DEV..=state::FEE_HOLDERS).contains(&target[0]) || target[0] == d[state::coin::FEE_TO]) {
            return Err(MutareError::InvalidFeeDirection.into());
        }
        if d[state::coin::ROUND_OPEN] == 1 {
            if now >= state::read_i64(&d, state::coin::ROUND_END) {
                return Err(MutareError::RoundEnded.into());
            }
        } else {
            if now < state::read_i64(&d, state::coin::COOLDOWN_UNTIL) {
                return Err(MutareError::Cooldown.into());
            }
            let r = state::read_u64(&d, state::coin::ROUND) + 1;
            state::write_u64(&mut d, state::coin::ROUND, r);
            state::write_i64(&mut d, state::coin::ROUND_END, now + consts::ROUND_SECS);
            d[state::coin::ROUND_OPEN] = 1;
            state::write_u32(&mut d, state::coin::PROPOSAL_COUNT, 0);
            d[state::coin::LEADER].copy_from_slice(&[0u8; 32]);
            state::write_u64(&mut d, state::coin::LEADER_TOTAL, 0);
        }
        let index = state::read_u32(&d, state::coin::PROPOSAL_COUNT);
        if index >= consts::MAX_PROPOSALS {
            return Err(MutareError::TooManyProposals.into());
        }
        state::write_u32(&mut d, state::coin::PROPOSAL_COUNT, index + 1);
        (state::read_u64(&d, state::coin::ROUND), index)
    };

    let (rb, ib) = (round.to_le_bytes(), index.to_le_bytes());
    let proposal_addr = util::derive_canonical(&[state::PROPOSAL_SEED, coin.address().as_ref(), &rb, &ib], proposal_bump)?;
    util::expect(proposal, &proposal_addr)?;

    // One proposal per wallet per round: the ticket exists for as long as the proposal does.
    let (ticket_addr, tb) = pinocchio::Address::find_program_address(&[state::TICKET_SEED, coin.address().as_ref(), &rb, proposer.address().as_ref()], &crate::ID);
    util::expect(ticket, &ticket_addr)?;
    if ticket.owned_by(&crate::ID) {
        return Err(MutareError::AlreadyProposed.into());
    }
    let tbb = [tb];
    let tseeds = [Seed::from(state::TICKET_SEED), Seed::from(coin.address().as_ref()), Seed::from(&rb[..]), Seed::from(proposer.address().as_ref()), Seed::from(&tbb[..])];
    util::create_account(proposer, ticket, 1, &crate::ID, &[Signer::from(&tseeds)])?;

    // The proposal record.
    let pb = [proposal_bump];
    let pseeds = [Seed::from(state::PROPOSAL_SEED), Seed::from(coin.address().as_ref()), Seed::from(&rb[..]), Seed::from(&ib[..]), Seed::from(&pb[..])];
    util::create_account(proposer, proposal, state::PROPOSAL_LEN, &crate::ID, &[Signer::from(&pseeds)])?;

    let mut d = proposal.try_borrow_mut()?;
    d[0] = state::PROPOSAL_DISC;
    d[state::proposal::BUMP] = proposal_bump;
    d[state::proposal::STATUS] = state::STATUS_OPEN;
    state::write_u32(&mut d, state::proposal::INDEX, index);
    state::write_u64(&mut d, state::proposal::ROUND, round);
    d[state::proposal::COIN].copy_from_slice(coin.address().as_ref());
    d[state::proposal::PROPOSER].copy_from_slice(proposer.address().as_ref());
    d[state::proposal::CONTENT_HASH].copy_from_slice(&hash);
    d[state::proposal::KIND] = kind;
    d[state::proposal::TARGET].copy_from_slice(&target);
    d[state::proposal::NAME_LEN] = name.len() as u8;
    d[state::proposal::NAME.start..state::proposal::NAME.start + name.len()].copy_from_slice(name);
    d[state::proposal::SYMBOL_LEN] = symbol.len() as u8;
    d[state::proposal::SYMBOL.start..state::proposal::SYMBOL.start + symbol.len()].copy_from_slice(symbol);
    d[state::proposal::URI_LEN] = uri.len() as u8;
    d[state::proposal::URI.start..state::proposal::URI.start + uri.len()].copy_from_slice(uri);
    Ok(())
}
