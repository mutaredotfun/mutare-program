//! `settle` (the CRANK, once the round and its CHECK_SECS check window have ended). It is given every proposal of the
//! round and takes the one with the most counted votes (the earlier one keeps a tie). A vote counts only as `recount`
//! checked it against its wallet IN THIS SAME SLOT, and every vote must have been checked in this slot: the crank sends
//! its recount of every vote and the settle as ONE Jito bundle, so nothing of anyone else's runs between the checks and
//! a bag can't be in two voting wallets at them (a round holds at most MAX_ROUND_VOTES votes, so they fit). The crank
//! can't change a count: every balance is read on chain here.
//! If the crank has not settled SETTLE_EXPIRE_SECS after the check window, anyone may close the round: NOTHING passes
//! (every proposal lost; votes and proposals close as usual). That proposal passes when
//! its votes reach PASS_BPS (a new name) or REPOOL_PASS_BPS (a pool move) of the coin's supply. Nothing is burned and
//! nothing is moved out of anyone's wallet. When it passes, the fees waiting in the coin's fee account (minus what
//! earlier winners still have to claim) become its voters' reward, and:
//!   - a new name: the program signs the Metaplex rename and the coin cools down for COOLDOWN_SECS;
//!   - a pool move: the coin enters the move (stage PASSED) - the crank then withdraws, swaps and opens the new pool -
//!     and cools down for REPOOL_COOLDOWN_SECS.
//!
//! Accounts: 0 the crank [signer] (anyone, after the expiry), 1 coin [writable], 2 mint, 3 metadata [writable],
//!           4 the coin's fee account (its ATA for its pair asset; may not exist yet), 5 the Metaplex token metadata
//!           program, 6 the SPL Memo program (the transaction gets a plain-words memo), then every proposal of the
//!           round [writable], in index order, then optionally the target asset's record (a pool move's memo names
//!           the asset by its symbol).
//! Data:     none.

use pinocchio::{cpi::Signer, error::ProgramError, AccountView, Address, ProgramResult};

use crate::{
    consts, cpi,
    error::MutareError,
    state,
    util::{self, CoinSigner},
};

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
    let [caller, coin, mint, metadata, fee_account, meta, memo_program, proposals @ ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    util::done(data, 0)?;
    util::expect(meta, &consts::METADATA_PROGRAM)?;
    let (mint_addr, bump) = util::coin_of(coin)?;
    util::expect(mint, &mint_addr)?;
    let (metadata_addr, _) = Address::find_program_address(
        &[b"metadata", consts::METADATA_PROGRAM.as_ref(), mint_addr.as_ref()],
        &consts::METADATA_PROGRAM,
    );
    util::expect(metadata, &metadata_addr)?;
    let (quote, quote_2022) = util::quote_of(coin)?;
    util::expect(fee_account, &util::ata_with(coin.address(), &quote, &util::token_program_id(quote_2022)))?;

    let now = util::now()?;
    let slot = util::slot()?;
    let (round, count, end) = {
        let c = coin.try_borrow()?;
        if c[state::coin::ROUND_OPEN] != 1 {
            return Err(MutareError::NoRound.into());
        }
        let end = state::read_i64(&c, state::coin::ROUND_END);
        if now < end {
            return Err(MutareError::RoundRunning.into());
        }
        if now < end + consts::CHECK_SECS {
            return Err(MutareError::Checking.into());
        }
        (state::read_u64(&c, state::coin::ROUND), state::read_u32(&c, state::coin::PROPOSAL_COUNT) as usize, end)
    };
    let by_crank = caller.is_signer() && caller.address() == &consts::CRANK;
    if !by_crank && now < end + consts::CHECK_SECS + consts::SETTLE_EXPIRE_SECS {
        return Err(MutareError::NotCrank.into());
    }
    if proposals.len() < count {
        return Err(MutareError::MissingProposals.into());
    }
    let (proposals, extra) = proposals.split_at_mut(count);
    // The leader: most counted votes, earliest index on a tie.
    let (mut lead, mut total) = (0usize, 0u64);
    for (i, p) in proposals.iter().enumerate() {
        let (pr, idx) = util::proposal_of(p, coin.address())?;
        if pr != round || idx as usize != i {
            return Err(MutareError::MissingProposals.into());
        }
        // What counts: the crank's settle counts the votes re-checked in this slot, all of them; an expired round
        // closed by anyone else counts nothing.
        let t = if !by_crank {
            0
        } else {
            util::check_current(p)?;
            let d = p.try_borrow()?;
            let open = state::read_u32(&d, state::proposal::OPEN_VOTES);
            let this_slot = state::read_u64(&d, state::proposal::CHECK_SLOT) == slot;
            let checked = if this_slot { state::read_u32(&d, state::proposal::CHECKED) } else { 0 };
            if open > 0 && checked < open {
                return Err(MutareError::NotRechecked.into());
            }
            if this_slot { state::read_u64(&d, state::proposal::CHECK_TOTAL) } else { 0 }
        };
        if i == 0 || t > total {
            (lead, total) = (i, t);
        }
    }
    let proposal = &mut proposals[lead];
    {
        let mut c = coin.try_borrow_mut()?;
        c[state::coin::LEADER].copy_from_slice(proposal.address().as_ref());
        state::write_u64(&mut c, state::coin::LEADER_TOTAL, total);
    }
    let (kind, target) = {
        let p = proposal.try_borrow()?;
        (p[state::proposal::KIND], state::read_32(&p, state::proposal::TARGET))
    };
    util::log(match kind { state::KIND_REPOOL => "Instruction: SettlePool", state::KIND_FEES => "Instruction: SettleFees", _ => "Instruction: SettleName" });
    let pass_bps = match kind { state::KIND_REPOOL => consts::REPOOL_PASS_BPS, state::KIND_FEES => consts::FEES_PASS_BPS, _ => consts::PASS_BPS };
    let supply = util::mint_supply(mint)?;
    let needed = ((supply as u128 * pass_bps as u128).div_ceil(10_000)) as u64;
    let passes = total > 0 && total >= needed;

    if passes {
        let cs = CoinSigner::new(&mint_addr, bump);
        let seeds = cs.seeds();
        let signer = [Signer::from(&seeds)];
        let voted = format!(brand!("holders of {}% of the supply ({} tokens) voted"), util::pct(total, supply), util::tokens(total));
        if kind == state::KIND_RENAME {
            let p = proposal.try_borrow()?;
            let name = &p[state::proposal::NAME.start..state::proposal::NAME.start + p[state::proposal::NAME_LEN] as usize];
            let symbol = &p[state::proposal::SYMBOL.start..state::proposal::SYMBOL.start + p[state::proposal::SYMBOL_LEN] as usize];
            let uri = &p[state::proposal::URI.start..state::proposal::URI.start + p[state::proposal::URI_LEN] as usize];
            cpi::update_metadata(meta, metadata, coin, name, symbol, uri, &signer)?;
            let text = format!(
                "{} to change this token's metadata to {} / ${}.",
                voted,
                core::str::from_utf8(name).unwrap_or("?"),
                core::str::from_utf8(symbol).unwrap_or("?")
            );
            drop(p);
            util::memo(memo_program, &text)?;
        } else if kind == state::KIND_FEES {
            util::memo(memo_program, &format!("{} to send this token's fees {}.", voted, fee_words(target[0])))?;
        } else {
            let to = Address::new_from_array(target);
            util::memo(memo_program, &format!("{} to move this token's liquidity to a new pool paired against {}.", voted, util::named(&to, &extra)))?;
        }
        // The voter reward: fees in the pair asset not already promised to earlier winners.
        let available = if fee_account.lamports() > 0 { util::token_account(fee_account)?.2 } else { 0 };
        let reserved = util::book(coin, state::coin::RESERVED_BY, &quote)?;
        let mut reward = available.saturating_sub(reserved).saturating_sub(util::book(coin, state::coin::POT_BY, &quote)?);
        // Books full (4 older assets still owe rewards): the change passes anyway, with no reward this time - a
        // round never stays open behind an old asset's unclaimed rewards.
        if !util::try_set_book(coin, state::coin::RESERVED_BY, &quote, reserved + reward)? {
            reward = 0;
        }
        let mut c = coin.try_borrow_mut()?;
        let seq = if kind == state::KIND_RENAME {
            let n = state::read_u32(&c, state::coin::RENAME_COUNT) + 1;
            state::write_u32(&mut c, state::coin::RENAME_COUNT, n);
            state::write_i64(&mut c, state::coin::COOLDOWN_UNTIL, now + consts::COOLDOWN_SECS);
            n
        } else if kind == state::KIND_FEES {
            c[state::coin::FEE_TO] = target[0];
            state::write_i64(&mut c, state::coin::COOLDOWN_UNTIL, now + consts::COOLDOWN_SECS);
            state::read_u32(&c, state::coin::RENAME_COUNT)
        } else {
            c[state::coin::MOVE_TO].copy_from_slice(&target);
            c[state::coin::MOVE_STAGE] = state::MOVE_PASSED;
            state::write_i64(&mut c, state::coin::COOLDOWN_UNTIL, now + consts::REPOOL_COOLDOWN_SECS);
            state::read_u32(&c, state::coin::POOL_MOVES) + 1
        };
        util::log(match kind { state::KIND_REPOOL => "Result: pool move passed", state::KIND_FEES => "Result: fee direction passed", _ => "Result: rename passed" });
        let mut p = proposal.try_borrow_mut()?;
        p[state::proposal::STATUS] = state::STATUS_WON;
        state::write_u64(&mut p, state::proposal::REWARD, reward);
        p[state::proposal::REWARD_MINT].copy_from_slice(quote.as_ref());
        state::write_u32(&mut p, state::proposal::SEQ, seq);
    } else {
        util::log("Result: did not pass");
        let what = match kind { state::KIND_REPOOL => "move this token's pool", state::KIND_FEES => "redirect this token's fees", _ => "change this token's metadata" };
        util::memo(
            memo_program,
            &format!(
                brand!("the vote to {} did not pass (holders of {}% of the supply voted; {}% needed)."),
                what,
                util::pct(total, supply),
                util::pct(needed, supply)
            ),
        )?;
        proposal.try_borrow_mut()?[state::proposal::STATUS] = state::STATUS_LOST;
    }
    state::write_i64(&mut proposal.try_borrow_mut()?, state::proposal::SETTLED_AT, now);
    coin.try_borrow_mut()?[state::coin::ROUND_OPEN] = 0;
    Ok(())
}

/// Plain words for a fee direction, for memos.
pub fn fee_words(to: u8) -> &'static str {
    match to {
        state::FEE_DEV => "to its dev",
        state::FEE_BURN => "to buy it back and burn it",
        state::FEE_HOLDERS => "to all its holders",
        _ => "to its voters",
    }
}
