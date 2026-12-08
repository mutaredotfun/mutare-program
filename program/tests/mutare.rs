//! Runs the built program (target/deploy-devnet/mutare_program.so) under Mollusk with the real mainnet SPL Token,
//! Associated Token Account and Metaplex Token Metadata programs (tests/fixtures). The DAMM v2 pool is a stand-in
//! account with the fields register_pool reads; collect_fees (a CPI into DAMM v2) is tested on devnet.
//! Run with `bash scripts/build.sh`.

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use mollusk_svm::{
    program::loader_keys::{LOADER_V2, LOADER_V3},
    result::{InstructionResult, ProgramResult as PR},
    Mollusk, MolluskContext,
};
use mutare_program::{consts, state, tag};
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_program_error::ProgramError;
use solana_pubkey::Pubkey;

type Ctx = MolluskContext<HashMap<Pubkey, Account>>;

const SOL: u64 = 1_000_000_000;
const TOKENS: u64 = 1_000_000; // 1 whole token in base units (6 decimals)
const RENT_TOKEN_ACCOUNT: u64 = 2_039_280;
/// Pyth feed ids: SOL/USD, and USDC/USD (the devnet mock stock plays a $1 stock).
const SOL_FEED: [u8; 32] = [239, 13, 139, 111, 218, 44, 235, 164, 29, 161, 93, 64, 149, 209, 218, 57, 42, 13, 47, 142, 208, 198, 199, 188, 15, 76, 250, 200, 194, 128, 181, 109];
const STOCK_FEED: [u8; 32] = [234, 160, 32, 198, 28, 196, 121, 113, 40, 19, 70, 28, 225, 83, 137, 74, 150, 166, 192, 11, 33, 237, 12, 252, 39, 152, 209, 249, 169, 233, 201, 74];
fn stock() -> Pubkey {
    pk(&consts::LEGACY_ASSETS[1])
}
fn asset_pda(mint: &Pubkey) -> Pubkey {
    Pubkey::find_program_address(&[state::ASSET_SEED, mint.as_ref()], &pid()).0
}
/// An asset record as `add_asset` + `set_asset_price` leave it.
fn put_asset(c: &Ctx, mint: &Pubkey, decimals: u8, feed: Option<[u8; 32]>, ref_price: u128, symbol: &[u8]) {
    let (a, bump) = Pubkey::find_program_address(&[state::ASSET_SEED, mint.as_ref()], &pid());
    let mut d = vec![0u8; state::ASSET_LEN];
    d[0] = state::ASSET_DISC;
    d[state::asset::BUMP] = bump;
    d[state::asset::ENABLED] = 1;
    d[state::asset::DECIMALS] = decimals;
    d[state::asset::MINT].copy_from_slice(mint.as_ref());
    if let Some(f) = feed {
        d[state::asset::FEED].copy_from_slice(&f);
    }
    d[state::asset::REF_PRICE].copy_from_slice(&ref_price.to_le_bytes());
    state::write_i64(&mut d, state::asset::REF_AT, c.mollusk.sysvars.clock.unix_timestamp);
    d[state::asset::SYMBOL_LEN] = symbol.len() as u8;
    d[state::asset::SYMBOL.start..state::asset::SYMBOL.start + symbol.len()].copy_from_slice(symbol);
    put(c, a, Account { lamports: SOL, data: d, owner: pid(), executable: false, rent_epoch: 0 });
}

fn pk(a: &pinocchio::Address) -> Pubkey {
    Pubkey::new_from_array(*a.as_array())
}
fn pid() -> Pubkey {
    pk(&mutare_program::ID)
}
fn token_program() -> Pubkey {
    pk(&consts::TOKEN_PROGRAM)
}
fn meta_program() -> Pubkey {
    pk(&consts::METADATA_PROGRAM)
}
fn wsol() -> Pubkey {
    pk(&consts::WSOL)
}
fn custom(e: mutare_program::error::MutareError) -> PR {
    PR::Failure(ProgramError::Custom(e as u32))
}
fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/tests/fixtures/{name}.so", env!("CARGO_MANIFEST_DIR"))).expect("fixture missing: run scripts/build.sh")
}

fn ctx() -> Ctx {
    let mut m = Mollusk::new(&pid(), "mutare_program");
    m.add_program_with_loader_and_elf(&token_program(), &LOADER_V2, &fixture("spl_token"));
    m.add_program_with_loader_and_elf(&pk(&consts::ATA_PROGRAM), &LOADER_V2, &fixture("spl_ata"));
    m.add_program_with_loader_and_elf(&meta_program(), &LOADER_V3, &fixture("mpl_token_metadata"));
    m.add_program_with_loader_and_elf(&pk(&consts::MEMO_PROGRAM), &LOADER_V2, &fixture("spl_memo"));
    m.sysvars.clock.unix_timestamp = 1_800_000_000;
    let c = m.with_context(HashMap::new());
    put_asset(&c, &wsol(), 9, Some(SOL_FEED), 1_000_000_000 * 1_000_000, b"SOL");
    put_asset(&c, &stock(), 6, Some(STOCK_FEED), 14_577_000 * 1_000_000, b"STOCK");
    put(&c, pk(&consts::CRANK), sol_account(SOL));
    c
}

fn put(c: &Ctx, k: Pubkey, a: Account) {
    c.account_store.borrow_mut().insert(k, a);
}
fn get(c: &Ctx, k: &Pubkey) -> Account {
    c.account_store.borrow().get(k).cloned().unwrap_or_default()
}
fn store(c: &Ctx) -> Rc<RefCell<HashMap<Pubkey, Account>>> {
    c.account_store.clone()
}
fn warp(c: &mut Ctx, secs: i64) {
    c.mollusk.sysvars.clock.unix_timestamp += secs;
    c.mollusk.sysvars.clock.slot += (secs.max(1) as u64) * 5 / 2; // ~400 ms slots
}
/// One slot later, same second.
fn next_slot(c: &mut Ctx) {
    c.mollusk.sysvars.clock.slot += 1;
}

fn sol_account(lamports: u64) -> Account {
    Account::new(lamports, 0, &solana_sdk_ids::system_program::id())
}
fn token_account(mint: &Pubkey, owner: &Pubkey, amount: u64, native: bool) -> Account {
    let mut d = vec![0u8; 165];
    d[0..32].copy_from_slice(mint.as_ref());
    d[32..64].copy_from_slice(owner.as_ref());
    d[64..72].copy_from_slice(&amount.to_le_bytes());
    d[108] = 1; // initialized
    let mut lamports = RENT_TOKEN_ACCOUNT;
    if native {
        d[109..113].copy_from_slice(&1u32.to_le_bytes());
        d[113..121].copy_from_slice(&RENT_TOKEN_ACCOUNT.to_le_bytes());
        lamports += amount;
    }
    Account { lamports, data: d, owner: token_program(), executable: false, rent_epoch: 0 }
}
fn amount_of(c: &Ctx, k: &Pubkey) -> u64 {
    u64::from_le_bytes(get(c, k).data[64..72].try_into().unwrap())
}
fn ata(owner: &Pubkey, mint: &Pubkey) -> Pubkey {
    Pubkey::find_program_address(&[owner.as_ref(), token_program().as_ref(), mint.as_ref()], &pk(&consts::ATA_PROGRAM)).0
}
fn s(bytes: &[u8]) -> Vec<u8> {
    let mut v = vec![bytes.len() as u8];
    v.extend_from_slice(bytes);
    v
}

struct Coin {
    dev: Pubkey,
    mint: Pubkey,
    coin: Pubkey,
    metadata: Pubkey,
}

fn launch(c: &Ctx, name: &[u8], symbol: &[u8], uri: &[u8]) -> (Coin, InstructionResult) {
    let dev = Pubkey::new_unique();
    let mint = Pubkey::new_unique();
    put(c, dev, sol_account(100 * SOL));
    let (coin, bump) = Pubkey::find_program_address(&[state::COIN_SEED, mint.as_ref()], &pid());
    let metadata = Pubkey::find_program_address(&[b"metadata", meta_program().as_ref(), mint.as_ref()], &meta_program()).0;
    let mut data = vec![tag::LAUNCH, bump];
    data.extend(s(name));
    data.extend(s(symbol));
    data.extend(s(uri));
    data.push(state::FEE_HOLDERS);
    let ix = Instruction::new_with_bytes(
        pid(),
        &data,
        vec![
            AccountMeta::new(dev, true),
            AccountMeta::new(mint, true),
            AccountMeta::new(coin, false),
            AccountMeta::new(metadata, false),
            AccountMeta::new(ata(&dev, &mint), false),
            AccountMeta::new_readonly(token_program(), false),
            AccountMeta::new_readonly(pk(&consts::ATA_PROGRAM), false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::id(), false),
            AccountMeta::new_readonly(meta_program(), false),
        ],
    );
    let r = c.process_instruction(&ix);
    (Coin { dev, mint, coin, metadata }, r)
}

/// A stand-in DAMM v2 pool with the fields register_pool checks, and its token A vault holding `in_pool`.
fn fake_pool(c: &Ctx, k: &Coin, creator: &Pubkey, in_pool: u64) -> (Pubkey, Pubkey) {
    fake_pool_q(c, k, creator, in_pool, &wsol(), consts::START_SQRT_PRICE)
}
fn fake_pool_q(c: &Ctx, k: &Coin, creator: &Pubkey, in_pool: u64, quote: &Pubkey, start: u128) -> (Pubkey, Pubkey) {
    let pool = Pubkey::new_unique();
    let a_vault = Pubkey::new_unique();
    let mut d = vec![0u8; consts::damm_pool::LEN];
    d[consts::damm_pool::CREATOR].copy_from_slice(creator.as_ref());
    d[consts::damm_pool::TOKEN_A_MINT].copy_from_slice(k.mint.as_ref());
    d[consts::damm_pool::TOKEN_B_MINT].copy_from_slice(quote.as_ref());
    d[consts::damm_pool::TOKEN_A_VAULT].copy_from_slice(a_vault.as_ref());
    // Mutare's launch terms.
    d[consts::damm_pool::SQRT_MIN_PRICE].copy_from_slice(&start.to_le_bytes());
    d[consts::damm_pool::SQRT_MAX_PRICE].copy_from_slice(&consts::MAX_SQRT_PRICE.to_le_bytes());
    d[consts::damm_pool::FEE_CLIFF].copy_from_slice(&consts::LAUNCH_CLIFF_FEE.to_le_bytes());
    d[consts::damm_pool::FEE_MODE] = consts::LAUNCH_FEE_MODE;
    d[consts::damm_pool::FEE_PERIODS].copy_from_slice(&consts::LAUNCH_FEE_PERIODS.to_le_bytes());
    d[consts::damm_pool::FEE_FREQUENCY].copy_from_slice(&consts::LAUNCH_FEE_PERIOD_SLOTS.to_le_bytes());
    d[consts::damm_pool::FEE_REDUCTION].copy_from_slice(&consts::LAUNCH_FEE_REDUCTION.to_le_bytes());
    d[consts::damm_pool::COLLECT_FEE_MODE] = 1;
    d[consts::damm_pool::ACTIVATION_TYPE] = 0;
    // What DAMM's pool creation leaves the dev: the supply minus what the pool took.
    put(c, ata(&k.dev, &k.mint), token_account(&k.mint, &k.dev, consts::SUPPLY.saturating_sub(in_pool), false));
    // DAMM's pool creation: the liquidity holding `in_pool` tokens from the start price up, all in the creator's position.
    d[consts::damm_pool::SQRT_PRICE].copy_from_slice(&start.to_le_bytes());
    let liquidity = in_pool as u128 * start;
    d[consts::damm_pool::LIQUIDITY].copy_from_slice(&liquidity.to_le_bytes());
    put(c, pool, Account { lamports: SOL, data: d, owner: pk(&consts::DAMM_V2), executable: false, rent_epoch: 0 });
    put(c, a_vault, token_account(&k.mint, &pk(&consts::DAMM_POOL_AUTHORITY), in_pool, false));
    let (position, nft_account) = fake_position(c, &pool, creator, liquidity);
    POSITIONS.with(|m| m.borrow_mut().insert(pool, (position, nft_account)));
    (pool, a_vault)
}
thread_local! { static POSITIONS: RefCell<HashMap<Pubkey, (Pubkey, Pubkey)>> = RefCell::new(HashMap::new()); }
/// A DAMM v2 position of `pool` with `liquidity`, its NFT (Token-2022) held by `owner`.
fn fake_position(c: &Ctx, pool: &Pubkey, owner: &Pubkey, liquidity: u128) -> (Pubkey, Pubkey) {
    let (position, nft_mint, nft_account) = (Pubkey::new_unique(), Pubkey::new_unique(), Pubkey::new_unique());
    let mut q = vec![0u8; 408];
    q[..8].copy_from_slice(&consts::DAMM_POSITION_DISCRIMINATOR);
    q[consts::damm_position::POOL].copy_from_slice(pool.as_ref());
    q[consts::damm_position::NFT_MINT].copy_from_slice(nft_mint.as_ref());
    q[consts::damm_position::UNLOCKED_LIQUIDITY].copy_from_slice(&liquidity.to_le_bytes());
    put(c, position, Account { lamports: SOL, data: q, owner: pk(&consts::DAMM_V2), executable: false, rent_epoch: 0 });
    let mut nft = token_account(&nft_mint, owner, 1, false);
    nft.owner = pk(&consts::TOKEN_2022_PROGRAM);
    put(c, nft_account, nft);
    (position, nft_account)
}

fn register_ix(k: &Coin, pool: &Pubkey, a_vault: &Pubkey) -> Instruction {
    register_ix_q(k, pool, a_vault, &wsol())
}
fn register_ix_q(k: &Coin, pool: &Pubkey, a_vault: &Pubkey, quote: &Pubkey) -> Instruction {
    Instruction::new_with_bytes(
        pid(),
        &[tag::REGISTER_POOL],
        vec![
            AccountMeta::new(k.coin, false),
            AccountMeta::new_readonly(*pool, false),
            AccountMeta::new_readonly(*a_vault, false),
            AccountMeta::new_readonly(pk(&consts::MEMO_PROGRAM), false),
            AccountMeta::new_readonly(asset_pda(quote), false),
            AccountMeta::new_readonly(POSITIONS.with(|m| m.borrow()[pool].0), false),
            AccountMeta::new_readonly(POSITIONS.with(|m| m.borrow()[pool].1), false),
        ],
    )
}

/// A holder with `amount` whole tokens (as if bought from the pool).
fn holder(c: &Ctx, k: &Coin, amount: u64) -> (Pubkey, Pubkey) {
    let who = Pubkey::new_unique();
    put(c, who, sol_account(10 * SOL));
    let acc = ata(&who, &k.mint);
    put(c, acc, token_account(&k.mint, &who, amount * TOKENS, false));
    (who, acc)
}

fn coin_field_u64(c: &Ctx, k: &Coin, r: core::ops::Range<usize>) -> u64 {
    state::read_u64(&get(c, &k.coin).data, r)
}

fn proposal_pda(k: &Coin, round: u64, index: u32) -> (Pubkey, u8) {
    ROUND_HINT.with(|r| *r.borrow_mut() = round);
    Pubkey::find_program_address(&[state::PROPOSAL_SEED, k.coin.as_ref(), &round.to_le_bytes(), &index.to_le_bytes()], &pid())
}

fn propose_ix(k: &Coin, proposer: &Pubkey, proposer_token: &Pubkey, round: u64, index: u32, name: &[u8], symbol: &[u8]) -> (Instruction, Pubkey) {
    let (p, pb) = proposal_pda(k, round, index);
    let mut data = vec![tag::PROPOSE, pb, state::KIND_RENAME];
    data.extend(s(name));
    data.extend(s(symbol));
    data.extend(s(b"https://mutare.fun/m/x.json"));
    data.extend([7u8; 32]);
    (propose_with(k, proposer, proposer_token, p, data), p)
}

fn ticket_pda(k: &Coin, p: &Pubkey, proposer: &Pubkey) -> Pubkey {
    let _ = p;
    Pubkey::find_program_address(&[state::TICKET_SEED, k.coin.as_ref(), &ROUND_HINT.with(|r| *r.borrow()).to_le_bytes(), proposer.as_ref()], &pid()).0
}
thread_local! { static ROUND_HINT: RefCell<u64> = const { RefCell::new(1) }; }

fn propose_with(k: &Coin, proposer: &Pubkey, proposer_token: &Pubkey, p: Pubkey, data: Vec<u8>) -> Instruction {
    let ticket = ticket_pda(k, &p, proposer);
    Instruction::new_with_bytes(
        pid(),
        &data,
        vec![
            AccountMeta::new(*proposer, true),
            AccountMeta::new(k.coin, false),
            AccountMeta::new(p, false),
            AccountMeta::new_readonly(k.mint, false),
            AccountMeta::new_readonly(*proposer_token, false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::id(), false),
            AccountMeta::new(ticket, false),
        ],
    )
}

fn vote_pda(k: &Coin, round: u64, voter: &Pubkey) -> (Pubkey, u8) {
    Pubkey::find_program_address(&[state::VOTE_SEED, k.coin.as_ref(), &round.to_le_bytes(), voter.as_ref()], &pid())
}

fn vote_ix(k: &Coin, round: u64, voter: &Pubkey, voter_token: &Pubkey, proposal: &Pubkey) -> Instruction {
    let (vote, vb) = vote_pda(k, round, voter);
    Instruction::new_with_bytes(
        pid(),
        &[tag::VOTE, vb],
        vec![
            AccountMeta::new(*voter, true),
            AccountMeta::new(k.coin, false),
            AccountMeta::new(*proposal, false),
            AccountMeta::new_readonly(*voter_token, false),
            AccountMeta::new(vote, false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::id(), false),
        ],
    )
}

/// A vote in a full round, naming the vote it replaces.
#[allow(clippy::too_many_arguments)]
fn vote_replacing(k: &Coin, round: u64, voter: &Pubkey, voter_token: &Pubkey, proposal: &Pubkey, old: &Pubkey, old_token: &Pubkey, old_proposal: &Pubkey) -> Instruction {
    let mut ix = vote_ix(k, round, voter, voter_token, proposal);
    ix.accounts.extend([
        AccountMeta::new(vote_pda(k, round, old).0, false),
        AccountMeta::new_readonly(*old_token, false),
        AccountMeta::new(*old, false),
        AccountMeta::new(*old_proposal, false),
    ]);
    ix
}

/// recount over (proposal, [(voter, voter_token)]) groups.
fn recount_ix(k: &Coin, round: u64, groups: &[(Pubkey, Vec<(Pubkey, Pubkey)>)]) -> Instruction {
    let mut metas = vec![AccountMeta::new_readonly(k.coin, false)];
    for (p, votes) in groups {
        metas.push(AccountMeta::new(*p, false));
        for (voter, tok) in votes {
            metas.push(AccountMeta::new(vote_pda(k, round, voter).0, false));
            metas.push(AccountMeta::new_readonly(*tok, false));
        }
    }
    Instruction::new_with_bytes(pid(), &[tag::RECOUNT], metas)
}

/// The crank's settle.
fn settle_ix(k: &Coin, proposals: &[Pubkey]) -> Instruction {
    settle_by(k, &pk(&consts::CRANK), proposals)
}

fn settle_by(k: &Coin, caller: &Pubkey, proposals: &[Pubkey]) -> Instruction {
    let mut metas = vec![
        AccountMeta::new_readonly(*caller, true),
        AccountMeta::new(k.coin, false),
        AccountMeta::new_readonly(k.mint, false),
        AccountMeta::new(k.metadata, false),
        AccountMeta::new_readonly(ata(&k.coin, &wsol()), false),
        AccountMeta::new_readonly(meta_program(), false),
        AccountMeta::new_readonly(pk(&consts::MEMO_PROGRAM), false),
    ];
    metas.extend(proposals.iter().map(|p| AccountMeta::new(*p, false)));
    Instruction::new_with_bytes(pid(), &[tag::SETTLE], metas)
}

fn close_vote_ix(k: &Coin, round: u64, voter: &Pubkey, proposal: &Pubkey) -> Instruction {
    Instruction::new_with_bytes(
        pid(),
        &[tag::REFUND],
        vec![
            AccountMeta::new(*voter, false),
            AccountMeta::new_readonly(k.coin, false),
            AccountMeta::new(*proposal, false),
            AccountMeta::new(vote_pda(k, round, voter).0, false),
        ],
    )
}

fn close_proposal_ix(k: &Coin, proposer: &Pubkey, p: &Pubkey, round: u64) -> Instruction {
    let ticket = Pubkey::find_program_address(&[state::TICKET_SEED, k.coin.as_ref(), &round.to_le_bytes(), proposer.as_ref()], &pid()).0;
    Instruction::new_with_bytes(
        pid(),
        &[tag::CLOSE_PROPOSAL],
        vec![AccountMeta::new(*proposer, false), AccountMeta::new_readonly(k.coin, false), AccountMeta::new(*p, false), AccountMeta::new(ticket, false)],
    )
}

/// The coin's book for pool asset 0 (wSOL): RESERVED_BY or POT_BY.
fn book0(c: &Ctx, k: &Coin, base: usize) -> u64 {
    state::read_u64(&get(c, &k.coin).data, state::slot(base, 0))
}

fn claim_ix(k: &Coin, round: u64, voter: &Pubkey, voter_wsol: &Pubkey, proposal: &Pubkey) -> Instruction {
    Instruction::new_with_bytes(
        pid(),
        &[tag::CLAIM_REWARD],
        vec![
            AccountMeta::new(*voter, false),
            AccountMeta::new(k.coin, false),
            AccountMeta::new(*proposal, false),
            AccountMeta::new(vote_pda(k, round, voter).0, false),
            AccountMeta::new(ata(&k.coin, &wsol()), false),
            AccountMeta::new(*voter_wsol, false),
            AccountMeta::new_readonly(wsol(), false),
            AccountMeta::new_readonly(token_program(), false),
        ],
    )
}

/// Moves `amount` whole tokens between two token accounts (as a wallet transfer would).
fn shift(c: &Ctx, from: &Pubkey, to: &Pubkey, amount: u64) {
    let mut a = get(c, from);
    let mut b = get(c, to);
    let x = state::read_u64(&a.data, 64..72) - amount * TOKENS;
    let y = state::read_u64(&b.data, 64..72) + amount * TOKENS;
    state::write_u64(&mut a.data, 64..72, x);
    state::write_u64(&mut b.data, 64..72, y);
    put(c, *from, a);
    put(c, *to, b);
}

fn total_of(c: &Ctx, p: &Pubkey) -> u64 {
    state::read_u64(&get(c, p).data, state::proposal::TOTAL) / TOKENS
}

/// The native mint (wSOL), as SPL Token keeps it.
fn put_wsol_mint(c: &Ctx) {
    let mut d = vec![0u8; 82];
    d[44] = 9;
    d[45] = 1;
    put(c, wsol(), Account { lamports: SOL, data: d, owner: token_program(), executable: false, rent_epoch: 0 });
}

fn repool_propose_ix(k: &Coin, proposer: &Pubkey, proposer_token: &Pubkey, round: u64, index: u32, target: &Pubkey) -> (Instruction, Pubkey) {
    let (p, pb) = proposal_pda(k, round, index);
    let mut data = vec![tag::PROPOSE, pb, state::KIND_REPOOL];
    data.extend(target.as_ref());
    data.extend([9u8; 32]);
    let mut ix = propose_with(k, proposer, proposer_token, p, data);
    ix.accounts.push(AccountMeta::new_readonly(asset_pda(target), false));
    ix.accounts.push(AccountMeta::new_readonly(cpool_pda(&k.mint, target), false));
    (ix, p)
}

/// DAMM v2's customizable pool address of a pair (one per pair).
fn cpool_pda(a: &Pubkey, b: &Pubkey) -> Pubkey {
    let (hi, lo) = if a.to_bytes() > b.to_bytes() { (a, b) } else { (b, a) };
    Pubkey::find_program_address(&[b"cpool", hi.as_ref(), lo.as_ref()], &pk(&consts::DAMM_V2)).0
}

fn metadata_name_symbol(c: &Ctx, k: &Coin) -> (String, String) {
    let d = get(c, &k.metadata).data;
    let nl = u32::from_le_bytes(d[65..69].try_into().unwrap()) as usize;
    let name = String::from_utf8_lossy(&d[69..69 + nl]).trim_end_matches('\0').to_string();
    let o = 69 + nl;
    let sl = u32::from_le_bytes(d[o..o + 4].try_into().unwrap()) as usize;
    let symbol = String::from_utf8_lossy(&d[o + 4..o + 4 + sl]).trim_end_matches('\0').to_string();
    (name, symbol)
}

fn ok(r: &InstructionResult, what: &str) {
    assert_eq!(r.program_result, PR::Success, "{what} failed: {:?}", r.program_result);
    println!("{what}: {} CU", r.compute_units_consumed);
}

#[test]
fn launch_mints_supply_and_mutable_metadata() {
    let c = ctx();
    let (k, r) = launch(&c, b"Trump", b"TRUMP", b"https://mutare.fun/m/trump.json");
    ok(&r, "launch");
    let mint = get(&c, &k.mint).data;
    assert_eq!(&mint[0..4], &[0, 0, 0, 0], "mint authority must be revoked");
    assert_eq!(state::read_u64(&mint, 36..44), consts::SUPPLY);
    assert_eq!(&mint[46..50], &[0, 0, 0, 0], "no freeze authority");
    assert_eq!(amount_of(&c, &ata(&k.dev, &k.mint)), consts::SUPPLY);
    let md = get(&c, &k.metadata);
    assert_eq!(md.owner, meta_program());
    assert_eq!(&md.data[1..33], k.coin.as_ref(), "the coin PDA is the update authority");
    assert_eq!(metadata_name_symbol(&c, &k), ("Trump".into(), "TRUMP".into()));
    let coin = get(&c, &k.coin).data;
    assert_eq!(coin[0], state::COIN_DISC);
    assert_eq!(&coin[state::coin::CREATOR], k.dev.as_ref());
}

#[test]
fn register_checks_the_pool() {
    let c = ctx();
    let (k, r) = launch(&c, b"Trump", b"TRUMP", b"");
    ok(&r, "launch");
    let stranger = Pubkey::new_unique();
    let (bad, bad_vault) = fake_pool(&c, &k, &stranger, consts::SUPPLY);
    assert_eq!(c.process_instruction(&register_ix(&k, &bad, &bad_vault)).program_result, custom(mutare_program::error::MutareError::InvalidPool));
    let (thin, thin_vault) = fake_pool(&c, &k, &k.coin, consts::SUPPLY / 2);
    assert_eq!(c.process_instruction(&register_ix(&k, &thin, &thin_vault)).program_result, custom(mutare_program::error::MutareError::PoolUnderfunded));
    // A pool on other terms (here: no launch tax) is refused.
    let (cheap, cheap_vault) = fake_pool(&c, &k, &k.coin, consts::SUPPLY);
    let mut acc = get(&c, &cheap);
    acc.data[consts::damm_pool::FEE_CLIFF].copy_from_slice(&10_000_000u64.to_le_bytes());
    put(&c, cheap, acc);
    assert_eq!(c.process_instruction(&register_ix(&k, &cheap, &cheap_vault)).program_result, custom(mutare_program::error::MutareError::BadLaunchTerms));
    // A dynamic fee on top, or trading that only opens later, is refused too.
    let (dynamic, dynamic_vault) = fake_pool(&c, &k, &k.coin, consts::SUPPLY);
    let mut acc = get(&c, &dynamic);
    acc.data[consts::damm_pool::DYNAMIC_FEE_INITIALIZED] = 1;
    put(&c, dynamic, acc);
    assert_eq!(c.process_instruction(&register_ix(&k, &dynamic, &dynamic_vault)).program_result, custom(mutare_program::error::MutareError::BadLaunchTerms));
    let (later, later_vault) = fake_pool(&c, &k, &k.coin, consts::SUPPLY);
    let mut acc = get(&c, &later);
    acc.data[consts::damm_pool::ACTIVATION_POINT].copy_from_slice(&u64::MAX.to_le_bytes());
    put(&c, later, acc);
    assert_eq!(c.process_instruction(&register_ix(&k, &later, &later_vault)).program_result, custom(mutare_program::error::MutareError::BadLaunchTerms));
    // The dev may keep up to 5% (the tax-free dev buy), not more.
    let (greedy, greedy_vault) = fake_pool(&c, &k, &k.coin, consts::SUPPLY / 100 * 94);
    assert_eq!(c.process_instruction(&register_ix(&k, &greedy, &greedy_vault)).program_result, custom(mutare_program::error::MutareError::PoolUnderfunded));
    let (pool, a_vault) = fake_pool(&c, &k, &k.coin, consts::SUPPLY / 100 * 96);
    ok(&c.process_instruction(&register_ix(&k, &pool, &a_vault)), "register_pool (dev kept 4%)");
    assert_eq!(&get(&c, &k.coin).data[state::coin::POOL], pool.as_ref());
    assert_eq!(c.process_instruction(&register_ix(&k, &pool, &a_vault)).program_result, custom(mutare_program::error::MutareError::AlreadyRegistered));
}

#[test]
fn full_rename_round_then_a_failed_round() {
    use mutare_program::error::MutareError as E;
    let mut c = ctx();
    put_wsol_mint(&c);
    let (k, r) = launch(&c, b"Trump", b"TRUMP", b"https://mutare.fun/m/trump.json");
    ok(&r, "launch");

    // Voting needs a registered pool.
    let (a, a_tok) = holder(&c, &k, 30_000_000);
    let (b, b_tok) = holder(&c, &k, 25_000_000);
    let (d, d_tok) = holder(&c, &k, 25_000_000);
    let (ix, _) = propose_ix(&k, &a, &a_tok, 1, 0, b"Make America", b"MAGA");
    assert_eq!(c.process_instruction(&ix).program_result, custom(E::NotRegistered));
    let (pool, a_vault) = fake_pool(&c, &k, &k.coin, consts::SUPPLY);
    ok(&c.process_instruction(&register_ix(&k, &pool, &a_vault)), "register_pool");

    // Only wallets holding at least 0.1% of the supply (1,000,000 tokens) can propose.
    let (nobody, nobody_tok) = holder(&c, &k, 0);
    let (ix, _) = propose_ix(&k, &nobody, &nobody_tok, 1, 0, b"Nope", b"NOPE");
    assert_eq!(c.process_instruction(&ix).program_result, custom(E::NotHolder));
    let (small, small_tok) = holder(&c, &k, 999_999);
    let (ix, _) = propose_ix(&k, &small, &small_tok, 1, 0, b"Nope", b"NOPE");
    assert_eq!(c.process_instruction(&ix).program_result, custom(E::NotHolder), "999,999 tokens (just under 0.1%) is not enough");

    // Round 1: two proposals.
    let (ix, p0) = propose_ix(&k, &a, &a_tok, 1, 0, b"Make America", b"MAGA");
    ok(&c.process_instruction(&ix), "propose #0");
    let (ix, _) = propose_ix(&k, &a, &a_tok, 1, 1, b"Again", b"AGAIN");
    assert_eq!(c.process_instruction(&ix).program_result, custom(E::AlreadyProposed), "one proposal per wallet per round");
    let (ix, p1) = propose_ix(&k, &b, &b_tok, 1, 1, b"Trump Media", b"DJT");
    ok(&c.process_instruction(&ix), "propose #1");

    // Votes are wallet balances; nothing leaves the wallet. MAGA: a 30M + d 25M = 5.5% of supply; DJT: b 25M.
    ok(&c.process_instruction(&vote_ix(&k, 1, &a, &a_tok, &p0)), "vote a");
    ok(&c.process_instruction(&vote_ix(&k, 1, &b, &b_tok, &p1)), "vote b");
    ok(&c.process_instruction(&vote_ix(&k, 1, &d, &d_tok, &p0)), "vote d");
    assert_eq!(amount_of(&c, &a_tok), 30_000_000 * TOKENS, "the voter keeps their tokens");
    assert_eq!(total_of(&c, &p0), 55_000_000);
    assert_eq!(c.process_instruction(&vote_ix(&k, 1, &a, &a_tok, &p1)).program_result, custom(E::AlreadyVoted), "one proposal per wallet per round");
    ok(&c.process_instruction(&vote_ix(&k, 1, &a, &a_tok, &p0)), "a votes again (refresh)");
    assert_eq!(total_of(&c, &p0), 55_000_000, "a refresh does not double the vote");

    // Not before the round ends, nor during the check window; votes can't be closed while it runs.
    assert_eq!(c.process_instruction(&settle_ix(&k, &[p0, p1])).program_result, custom(E::RoundRunning));
    assert_eq!(c.process_instruction(&close_vote_ix(&k, 1, &b, &p1)).program_result, custom(E::NotRefundable));
    warp(&mut c, consts::ROUND_SECS);
    assert_eq!(c.process_instruction(&vote_ix(&k, 1, &b, &b_tok, &p1)).program_result, custom(E::RoundEnded));
    assert_eq!(c.process_instruction(&settle_ix(&k, &[p0, p1])).program_result, custom(E::Checking));
    warp(&mut c, consts::CHECK_SECS);
    assert_eq!(c.process_instruction(&settle_ix(&k, &[p0])).program_result, custom(E::MissingProposals), "every proposal of the round");
    assert_eq!(c.process_instruction(&settle_ix(&k, &[p1, p0])).program_result, custom(E::MissingProposals), "in order");

    // 2 SOL of fees are waiting in the coin's wSOL account: they become MAGA's voter reward.
    let fee = ata(&k.coin, &wsol());
    put(&c, fee, token_account(&wsol(), &k.coin, 2 * SOL, true));
    // Every vote must be re-checked against its wallet in the settle's own slot.
    assert_eq!(c.process_instruction(&settle_ix(&k, &[p0, p1])).program_result, custom(E::NotRechecked), "no recount in this slot");
    ok(&c.process_instruction(&recount_ix(&k, 1, &[(p0, vec![(a, a_tok), (d, d_tok)]), (p1, vec![(b, b_tok)])])), "recount every vote");
    next_slot(&mut c);
    assert_eq!(c.process_instruction(&settle_ix(&k, &[p0, p1])).program_result, custom(E::NotRechecked), "a recount of an earlier slot is not enough");
    ok(&c.process_instruction(&recount_ix(&k, 1, &[(p0, vec![(a, a_tok)]), (p1, vec![(b, b_tok)])])), "recount, d left out");
    assert_eq!(c.process_instruction(&settle_ix(&k, &[p0, p1])).program_result, custom(E::NotRechecked), "every vote, not most");
    ok(&c.process_instruction(&recount_ix(&k, 1, &[(p0, vec![(d, d_tok), (a, a_tok)])])), "recount d (a again: counted once)");
    ok(&c.process_instruction(&settle_ix(&k, &[p0, p1])), "settle (passes)");
    assert_eq!(state::read_u64(&get(&c, &k.mint).data, 36..44), consts::SUPPLY, "nothing is burned");
    assert_eq!(metadata_name_symbol(&c, &k), ("Make America".into(), "MAGA".into()));
    assert_eq!(book0(&c, &k, state::coin::RESERVED_BY), 2 * SOL);
    assert_eq!(c.process_instruction(&recount_ix(&k, 1, &[(p0, vec![(a, a_tok)])])).program_result, custom(E::NoRound), "no recount after settle");

    // Winners share the reward 30:25; losers just close their vote records.
    let a_wsol = ata(&a, &wsol());
    let d_wsol = ata(&d, &wsol());
    put(&c, a_wsol, token_account(&wsol(), &a, 0, true));
    put(&c, d_wsol, token_account(&wsol(), &d, 0, true));
    assert_eq!(c.process_instruction(&close_vote_ix(&k, 1, &a, &p0)).program_result, custom(E::NotRefundable));
    assert_eq!(c.process_instruction(&claim_ix(&k, 1, &b, &ata(&b, &wsol()), &p1)).program_result, custom(E::InvalidAccount));
    ok(&c.process_instruction(&claim_ix(&k, 1, &a, &a_wsol, &p0)), "claim a");
    ok(&c.process_instruction(&claim_ix(&k, 1, &d, &d_wsol, &p0)), "claim d");
    assert_eq!(amount_of(&c, &a_wsol), 2 * SOL * 30 / 55);
    assert_eq!(amount_of(&c, &d_wsol), 2 * SOL * 25 / 55);
    assert_eq!(book0(&c, &k, state::coin::RESERVED_BY), 0, "the rounding dust is released when the last winner claims");
    assert_eq!(c.process_instruction(&close_proposal_ix(&k, &b, &p1, 1)).program_result, custom(E::NotRefundable), "not while a vote record is open");
    ok(&c.process_instruction(&close_vote_ix(&k, 1, &b, &p1)), "close b's vote");
    assert_eq!(get(&c, &vote_pda(&k, 1, &b).0).lamports, 0, "vote record closed");

    // Cooldown, then round 2 fails (below 5%).
    let (ix, _) = propose_ix(&k, &b, &b_tok, 2, 0, b"Trump Media", b"DJT");
    assert_eq!(c.process_instruction(&ix).program_result, custom(E::Cooldown));
    warp(&mut c, consts::COOLDOWN_SECS);
    let (ix, q0) = propose_ix(&k, &b, &b_tok, 2, 0, b"Trump Media", b"DJT");
    ok(&c.process_instruction(&ix), "propose round 2");
    ok(&c.process_instruction(&vote_ix(&k, 2, &b, &b_tok, &q0)), "vote round 2 (2.5%)");
    warp(&mut c, consts::ROUND_SECS + consts::CHECK_SECS);
    ok(&c.process_instruction(&recount_ix(&k, 2, &[(q0, vec![(b, b_tok)])])), "recount");
    ok(&c.process_instruction(&settle_ix(&k, &[q0])), "settle (fails)");
    assert_eq!(metadata_name_symbol(&c, &k).1, "MAGA");
    ok(&c.process_instruction(&close_vote_ix(&k, 2, &b, &q0)), "close round-2 vote");

    // Rent back to proposers: a winning proposal stays as history; losers close.
    ok(&c.process_instruction(&close_proposal_ix(&k, &a, &p0, 1)), "close a winning proposal's ticket");
    assert!(get(&c, &p0).lamports > 0, "a winning proposal stays as history");
    let b_before = get(&c, &b).lamports;
    ok(&c.process_instruction(&close_proposal_ix(&k, &b, &p1, 1)), "close losing proposal");
    assert_eq!(get(&c, &p1).lamports, 0);
    assert!(get(&c, &b).lamports > b_before);
    ok(&c.process_instruction(&close_proposal_ix(&k, &b, &q0, 2)), "close round-2 proposal");
    let _ = store(&c);
}

#[test]
fn recount_stops_one_bag_voting_from_two_wallets() {
    use mutare_program::error::MutareError as E;
    let mut c = ctx();
    put_wsol_mint(&c);
    let (k, r) = launch(&c, b"Trump", b"TRUMP", b"");
    ok(&r, "launch");
    let (pool, a_vault) = fake_pool(&c, &k, &k.coin, consts::SUPPLY);
    ok(&c.process_instruction(&register_ix(&k, &pool, &a_vault)), "register_pool");
    let (a, a_tok) = holder(&c, &k, 30_000_000);
    let (b, b_tok) = holder(&c, &k, 0);
    let (h, h_tok) = holder(&c, &k, 1_000_000);
    let (ix, p0) = propose_ix(&k, &h, &h_tok, 1, 0, b"Make America", b"MAGA");
    ok(&c.process_instruction(&ix), "propose");

    // a votes with 30M, sends them to b, b votes with the same 30M: 60M on paper.
    ok(&c.process_instruction(&vote_ix(&k, 1, &a, &a_tok, &p0)), "vote a");
    shift(&c, &a_tok, &b_tok, 30_000_000);
    ok(&c.process_instruction(&vote_ix(&k, 1, &b, &b_tok, &p0)), "vote b (same tokens)");
    assert_eq!(total_of(&c, &p0), 60_000_000);

    // The recount reads both wallets: a holds nothing now, so a's vote drops to 0.
    warp(&mut c, consts::ROUND_SECS);
    ok(&c.process_instruction(&recount_ix(&k, 1, &[(p0, vec![(a, a_tok), (b, b_tok)])])), "recount");
    assert_eq!(total_of(&c, &p0), 30_000_000);

    // Moving them back to a doesn't revive a's vote (a recount never raises one), and lowers b's on the next pass.
    shift(&c, &b_tok, &a_tok, 30_000_000);
    ok(&c.process_instruction(&recount_ix(&k, 1, &[(p0, vec![(a, a_tok), (b, b_tok)])])), "recount again");
    assert_eq!(total_of(&c, &p0), 0, "the hopping bag counts for nothing");
    assert_eq!(c.process_instruction(&vote_ix(&k, 1, &a, &a_tok, &p0)).program_result, custom(E::RoundEnded), "no re-vote after the round");

    // A sold or closed token account counts 0; the wrong token account is refused.
    assert_eq!(
        c.process_instruction(&recount_ix(&k, 1, &[(p0, vec![(a, b_tok)])])).program_result,
        custom(E::InvalidAccount)
    );
    warp(&mut c, consts::CHECK_SECS);
    ok(&c.process_instruction(&recount_ix(&k, 1, &[(p0, vec![(a, a_tok), (b, b_tok)])])), "last recount");
    ok(&c.process_instruction(&settle_ix(&k, &[p0])), "settle (fails: 0%)");
    assert_eq!(metadata_name_symbol(&c, &k).1, "TRUMP");
}

#[test]
fn a_bag_moved_between_checks_of_different_slots_does_not_count_twice() {
    use mutare_program::error::MutareError as E;
    let mut c = ctx();
    put_wsol_mint(&c);
    let (k, r) = launch(&c, b"Trump", b"TRUMP", b"");
    ok(&r, "launch");
    let (pool, a_vault) = fake_pool(&c, &k, &k.coin, consts::SUPPLY);
    ok(&c.process_instruction(&register_ix(&k, &pool, &a_vault)), "register_pool");
    let (a, a_tok) = holder(&c, &k, 30_000_000);
    let (b, b_tok) = holder(&c, &k, 0);
    let (h, h_tok) = holder(&c, &k, 1_000_000);
    let (ix, p0) = propose_ix(&k, &h, &h_tok, 1, 0, b"Make America", b"MAGA");
    ok(&c.process_instruction(&ix), "propose");
    ok(&c.process_instruction(&vote_ix(&k, 1, &a, &a_tok, &p0)), "vote a (30M = 3%)");
    shift(&c, &a_tok, &b_tok, 30_000_000);
    ok(&c.process_instruction(&vote_ix(&k, 1, &b, &b_tok, &p0)), "vote b (the same 30M)");
    shift(&c, &b_tok, &a_tok, 30_000_000);
    warp(&mut c, consts::ROUND_SECS + consts::CHECK_SECS);

    // The old race: a is checked while it holds the bag, the bag hops to b, b is checked in a LATER slot. Both
    // records keep 30M (6% on paper, a rename would pass) - but settle counts only this slot's checks.
    ok(&c.process_instruction(&recount_ix(&k, 1, &[(p0, vec![(a, a_tok)])])), "check a (holds 30M)");
    shift(&c, &a_tok, &b_tok, 30_000_000);
    next_slot(&mut c);
    ok(&c.process_instruction(&recount_ix(&k, 1, &[(p0, vec![(b, b_tok)])])), "check b (holds 30M), next slot");
    assert_eq!(total_of(&c, &p0), 60_000_000, "both records still say 30M");
    assert_eq!(c.process_instruction(&settle_ix(&k, &[p0])).program_result, custom(E::NotRechecked), "a was not checked in this slot");

    // Checked together in one slot, the bag is only in one wallet.
    ok(&c.process_instruction(&recount_ix(&k, 1, &[(p0, vec![(a, a_tok), (b, b_tok)])])), "check both in one slot");
    ok(&c.process_instruction(&settle_ix(&k, &[p0])), "settle");
    assert_eq!(get(&c, &p0).data[state::proposal::STATUS], state::STATUS_LOST, "3% counted, not 6%");
    assert_eq!(coin_field_u64(&c, &k, state::coin::LEADER_TOTAL), 30_000_000 * TOKENS);
    assert_eq!(metadata_name_symbol(&c, &k).1, "TRUMP");
}

#[test]
fn only_the_crank_settles_and_an_unsettled_round_expires_with_nothing_passed() {
    use mutare_program::error::MutareError as E;
    let mut c = ctx();
    put_wsol_mint(&c);
    let (k, r) = launch(&c, b"Trump", b"TRUMP", b"");
    ok(&r, "launch");
    let (pool, a_vault) = fake_pool(&c, &k, &k.coin, consts::SUPPLY);
    ok(&c.process_instruction(&register_ix(&k, &pool, &a_vault)), "register_pool");
    let (a, a_tok) = holder(&c, &k, 60_000_000);
    let (ix, p0) = propose_ix(&k, &a, &a_tok, 1, 0, b"Make America", b"MAGA");
    ok(&c.process_instruction(&ix), "propose");
    ok(&c.process_instruction(&vote_ix(&k, 1, &a, &a_tok, &p0)), "vote a 6%");
    warp(&mut c, consts::ROUND_SECS + consts::CHECK_SECS);
    // The reviewer's attack needs to run the final checks and the settle itself: anyone but the crank is refused.
    let stranger = Pubkey::new_unique();
    put(&c, stranger, sol_account(SOL));
    ok(&c.process_instruction(&recount_ix(&k, 1, &[(p0, vec![(a, a_tok)])])), "recount (anyone)");
    assert_eq!(c.process_instruction(&settle_by(&k, &stranger, &[p0])).program_result, custom(E::NotCrank));
    // The crank stops: after the expiry anyone closes the round, and nothing passes (6% would have).
    warp(&mut c, consts::SETTLE_EXPIRE_SECS);
    ok(&c.process_instruction(&settle_by(&k, &stranger, &[p0])), "expire the round");
    assert_eq!(get(&c, &p0).data[state::proposal::STATUS], state::STATUS_LOST);
    assert_eq!(metadata_name_symbol(&c, &k).1, "TRUMP", "nothing passed");
    assert_eq!(get(&c, &k.coin).data[state::coin::ROUND_OPEN], 0);
}

#[test]
fn a_vote_needs_a_million_tokens_and_a_full_round_takes_bigger_holders() {
    use mutare_program::error::MutareError as E;
    let c = ctx();
    put_wsol_mint(&c);
    let (k, r) = launch(&c, b"Trump", b"TRUMP", b"");
    ok(&r, "launch");
    let (pool, a_vault) = fake_pool(&c, &k, &k.coin, consts::SUPPLY);
    ok(&c.process_instruction(&register_ix(&k, &pool, &a_vault)), "register_pool");
    let (h, h_tok) = holder(&c, &k, 2_000_000);
    let (ix, p0) = propose_ix(&k, &h, &h_tok, 1, 0, b"Make America", b"MAGA");
    ok(&c.process_instruction(&ix), "propose");
    let (small, small_tok) = holder(&c, &k, 999_999);
    assert_eq!(c.process_instruction(&vote_ix(&k, 1, &small, &small_tok, &p0)).program_result, custom(E::NotHolder), "under 0.1% can't vote");
    // One 1M bag passed through wallet after wallet fills the round.
    let (first, first_tok) = holder(&c, &k, 1_000_000);
    let mut fillers = vec![(first, first_tok)];
    ok(&c.process_instruction(&vote_ix(&k, 1, &first, &first_tok, &p0)), "filler 0");
    for i in 1..consts::MAX_ROUND_VOTES {
        let (w, w_tok) = holder(&c, &k, 0);
        let (prev, prev_tok) = fillers[fillers.len() - 1];
        shift(&c, &prev_tok, &w_tok, 1_000_000);
        let _ = prev;
        ok(&c.process_instruction(&vote_ix(&k, 1, &w, &w_tok, &p0)), &format!("filler {i}"));
        fillers.push((w, w_tok));
    }
    assert_eq!(state::read_u32(&get(&c, &k.coin).data, state::coin::ROUND_VOTES), consts::MAX_ROUND_VOTES);
    let (b, b_tok) = holder(&c, &k, 5_000_000);
    assert_eq!(c.process_instruction(&vote_ix(&k, 1, &b, &b_tok, &p0)).program_result, custom(E::RoundFull), "full: name a vote to replace");
    // The last filler still holds the bag (1M < 5M): replaceable. Filler 0 holds nothing: replaceable too.
    let (holding, holding_tok) = fillers[fillers.len() - 1];
    let (b2, b2_tok) = holder(&c, &k, 1_000_000);
    assert_eq!(c.process_instruction(&vote_replacing(&k, 1, &b2, &b2_tok, &p0, &holding, &holding_tok, &p0)).program_result,
        custom(E::RoundFull), "only a vote whose wallet holds LESS gives way");
    let before = total_of(&c, &p0);
    ok(&c.process_instruction(&vote_replacing(&k, 1, &b, &b_tok, &p0, &first, &first_tok, &p0)), "b replaces an emptied filler");
    assert_eq!(get(&c, &vote_pda(&k, 1, &first).0).lamports, 0, "the replaced record closed");
    assert_eq!(total_of(&c, &p0), before - 1_000_000 + 5_000_000);
    assert_eq!(state::read_u32(&get(&c, &k.coin).data, state::coin::ROUND_VOTES), consts::MAX_ROUND_VOTES);
}

#[test]
fn the_reviewers_same_slot_hop_no_longer_passes() {
    // a votes 3%, hands the bag to b, b votes. In ONE slot the attacker re-checks a, moves the bag, re-checks b and
    // settles: the settle is refused (not the crank); the crank's own bundle re-checks both in its slot and counts 3%.
    use mutare_program::error::MutareError as E;
    let mut c = ctx();
    put_wsol_mint(&c);
    let (k, r) = launch(&c, b"Trump", b"TRUMP", b"");
    ok(&r, "launch");
    let (pool, a_vault) = fake_pool(&c, &k, &k.coin, consts::SUPPLY);
    ok(&c.process_instruction(&register_ix(&k, &pool, &a_vault)), "register_pool");
    let (a, a_tok) = holder(&c, &k, 30_000_000);
    let (b, b_tok) = holder(&c, &k, 0);
    let (h, h_tok) = holder(&c, &k, 1_000_000);
    let (ix, p0) = propose_ix(&k, &h, &h_tok, 1, 0, b"Make America", b"MAGA");
    ok(&c.process_instruction(&ix), "propose");
    ok(&c.process_instruction(&vote_ix(&k, 1, &a, &a_tok, &p0)), "vote a");
    shift(&c, &a_tok, &b_tok, 30_000_000);
    ok(&c.process_instruction(&vote_ix(&k, 1, &b, &b_tok, &p0)), "vote b (same bag)");
    shift(&c, &b_tok, &a_tok, 30_000_000);
    warp(&mut c, consts::ROUND_SECS + consts::CHECK_SECS);
    let attacker = Pubkey::new_unique();
    put(&c, attacker, sol_account(SOL));
    ok(&c.process_instruction(&recount_ix(&k, 1, &[(p0, vec![(a, a_tok)])])), "attacker checks a (holds 30M)");
    shift(&c, &a_tok, &b_tok, 30_000_000);
    ok(&c.process_instruction(&recount_ix(&k, 1, &[(p0, vec![(b, b_tok)])])), "attacker checks b (holds 30M), same slot");
    assert_eq!(c.process_instruction(&settle_by(&k, &attacker, &[p0])).program_result, custom(E::NotCrank), "6% on paper, but not the crank");
    // The crank's bundle, same slot: both re-checked; the bag is in b only.
    ok(&c.process_instruction(&recount_ix(&k, 1, &[(p0, vec![(a, a_tok), (b, b_tok)])])), "crank re-checks every vote");
    ok(&c.process_instruction(&settle_ix(&k, &[p0])), "crank settles");
    assert_eq!(coin_field_u64(&c, &k, state::coin::LEADER_TOTAL), 30_000_000 * TOKENS, "3% counted, not 6%");
    assert_eq!(get(&c, &p0).data[state::proposal::STATUS], state::STATUS_LOST);
}

#[test]
fn register_refuses_liquidity_outside_the_coins_position() {
    use mutare_program::error::MutareError as E;
    let c = ctx();
    let (k, r) = launch(&c, b"Trump", b"TRUMP", b"");
    ok(&r, "launch");
    // The rug: a dust position for the coin, the supply in a second position of the dev's (pool liquidity = both).
    let (pool, a_vault) = fake_pool(&c, &k, &k.coin, consts::SUPPLY);
    let mut acc = get(&c, &pool);
    let all = state::read_u128(&acc.data, consts::damm_pool::LIQUIDITY);
    let (dust, dust_nft) = fake_position(&c, &pool, &k.coin, all / 1_000);
    POSITIONS.with(|m| m.borrow_mut().insert(pool, (dust, dust_nft)));
    assert_eq!(c.process_instruction(&register_ix(&k, &pool, &a_vault)).program_result, custom(E::PoolNotCoins), "a second position holds the rest");
    // A position whose NFT is not the coin's.
    let (theirs, theirs_nft) = fake_position(&c, &pool, &k.dev, all);
    POSITIONS.with(|m| m.borrow_mut().insert(pool, (theirs, theirs_nft)));
    assert_eq!(c.process_instruction(&register_ix(&k, &pool, &a_vault)).program_result, custom(E::PoolNotCoins), "the NFT is the dev's");
    // A position of another pool.
    let (other, _) = fake_pool(&c, &k, &k.coin, consts::SUPPLY);
    let other_pos = POSITIONS.with(|m| m.borrow()[&other]);
    POSITIONS.with(|m| m.borrow_mut().insert(pool, other_pos));
    assert_eq!(c.process_instruction(&register_ix(&k, &pool, &a_vault)).program_result, custom(E::PoolNotCoins), "another pool's position");
    // Tokens merely sent to the vault are not liquidity: a 1% position plus 94% donated does not reach 95%.
    let (thin, thin_vault) = fake_pool(&c, &k, &k.coin, consts::SUPPLY / 100);
    put(&c, thin_vault, token_account(&k.mint, &pk(&consts::DAMM_POOL_AUTHORITY), consts::SUPPLY / 100 * 95, false));
    assert_eq!(c.process_instruction(&register_ix(&k, &thin, &thin_vault)).program_result, custom(E::PoolUnderfunded));
    // The honest pool registers.
    acc.data[consts::damm_pool::LIQUIDITY].copy_from_slice(&all.to_le_bytes());
    put(&c, pool, acc);
    let honest = fake_position(&c, &pool, &k.coin, all);
    POSITIONS.with(|m| m.borrow_mut().insert(pool, honest));
    ok(&c.process_instruction(&register_ix(&k, &pool, &a_vault)), "register_pool");
}

#[test]
fn pool_move_vote_passes_at_ten_percent_and_only_the_crank_moves_it() {
    use mutare_program::error::MutareError as E;
    let mut c = ctx();
    put_wsol_mint(&c);
    let (k, r) = launch(&c, b"Trump", b"TRUMP", b"");
    ok(&r, "launch");
    let (pool, a_vault) = fake_pool(&c, &k, &k.coin, consts::SUPPLY);
    ok(&c.process_instruction(&register_ix(&k, &pool, &a_vault)), "register_pool");
    assert_eq!(&get(&c, &k.coin).data[state::coin::QUOTE], wsol().as_ref(), "pools start against wSOL");
    let stock = stock();
    let (a, a_tok) = holder(&c, &k, 60_000_000);
    let (b, b_tok) = holder(&c, &k, 50_000_000);

    // Only listed assets, and not the current one.
    let (ix, _) = repool_propose_ix(&k, &a, &a_tok, 1, 0, &Pubkey::new_unique());
    assert_eq!(c.process_instruction(&ix).program_result, custom(E::InvalidPoolAsset));
    let (ix, _) = repool_propose_ix(&k, &a, &a_tok, 1, 0, &wsol());
    assert_eq!(c.process_instruction(&ix).program_result, custom(E::InvalidPoolAsset));

    // Never to a pair whose customizable pool exists (the coin had it before, or someone created it): a move only
    // opens the coin's concentrated pool, never a full-range one. The wrong address is refused too.
    let used = cpool_pda(&k.mint, &stock);
    put(&c, used, Account { lamports: SOL, data: vec![0u8; 1112], owner: pk(&consts::DAMM_V2), executable: false, rent_epoch: 0 });
    let (ix, _) = repool_propose_ix(&k, &a, &a_tok, 1, 0, &stock);
    assert_eq!(c.process_instruction(&ix).program_result, custom(E::PairUsedBefore));
    put(&c, used, Account { lamports: 0, data: vec![], owner: Pubkey::default(), executable: false, rent_epoch: 0 });
    let (mut ix, _) = repool_propose_ix(&k, &a, &a_tok, 1, 0, &stock);
    let last = ix.accounts.len() - 1;
    ix.accounts[last] = AccountMeta::new_readonly(Pubkey::new_unique(), false);
    assert!(c.process_instruction(&ix).program_result.is_err(), "a made-up pool address is refused");

    // 6% is enough for a rename but not for a pool move.
    let (ix, p0) = repool_propose_ix(&k, &a, &a_tok, 1, 0, &stock);
    ok(&c.process_instruction(&ix), "propose pool move");
    ok(&c.process_instruction(&vote_ix(&k, 1, &a, &a_tok, &p0)), "vote 6%");
    warp(&mut c, consts::ROUND_SECS + consts::CHECK_SECS);
    ok(&c.process_instruction(&recount_ix(&k, 1, &[(p0, vec![(a, a_tok)])])), "recount");
    ok(&c.process_instruction(&settle_ix(&k, &[p0])), "settle at 6% (fails)");
    assert_eq!(get(&c, &k.coin).data[state::coin::MOVE_STAGE], state::MOVE_NONE);

    // 11% passes: the coin enters the move.
    let (ix, q0) = repool_propose_ix(&k, &a, &a_tok, 2, 0, &stock);
    ok(&c.process_instruction(&ix), "propose pool move again");
    ok(&c.process_instruction(&vote_ix(&k, 2, &a, &a_tok, &q0)), "vote a");
    ok(&c.process_instruction(&vote_ix(&k, 2, &b, &b_tok, &q0)), "vote b");
    warp(&mut c, consts::ROUND_SECS + consts::CHECK_SECS);
    let fee = ata(&k.coin, &wsol());
    put(&c, fee, token_account(&wsol(), &k.coin, SOL, true));
    ok(&c.process_instruction(&recount_ix(&k, 2, &[(q0, vec![(a, a_tok), (b, b_tok)])])), "recount");
    ok(&c.process_instruction(&settle_ix(&k, &[q0])), "settle at 11% (passes)");
    let coin = get(&c, &k.coin).data;
    assert_eq!(coin[state::coin::MOVE_STAGE], state::MOVE_PASSED);
    assert_eq!(&coin[state::coin::MOVE_TO], stock.as_ref());
    assert_eq!(state::read_u64(&get(&c, &k.mint).data, 36..44), consts::SUPPLY, "nothing is burned");
    assert_eq!(metadata_name_symbol(&c, &k).1, "TRUMP", "a pool move does not rename");
    assert_eq!(&get(&c, &q0).data[state::proposal::REWARD_MINT], wsol().as_ref());
    // The steps are the crank's; a stranger can't cancel either, not this early.
    let cancel = |signer: &Pubkey| Instruction::new_with_bytes(pid(), &[tag::REPOOL_CANCEL],
        vec![AccountMeta::new_readonly(*signer, true), AccountMeta::new(k.coin, false), AccountMeta::new_readonly(pk(&consts::MEMO_PROGRAM), false)]);
    let stranger = Pubkey::new_unique();
    put(&c, stranger, sol_account(SOL));
    assert_eq!(c.process_instruction(&cancel(&stranger)).program_result, custom(E::NotCrank));

    // No new proposals mid-move; winners can still claim their SOL.
    warp(&mut c, consts::REPOOL_COOLDOWN_SECS);
    let (e, e_tok) = holder(&c, &k, 2_000_000);
    let (ix, _) = propose_ix(&k, &e, &e_tok, 3, 0, b"Too Soon", b"SOON");
    assert_eq!(c.process_instruction(&ix).program_result, custom(E::MoveInProgress));
    let a_wsol = ata(&a, &wsol());
    put(&c, a_wsol, token_account(&wsol(), &a, 0, true));
    ok(&c.process_instruction(&claim_ix(&k, 2, &a, &a_wsol, &q0)), "claim pool-move reward");
    assert_eq!(amount_of(&c, &a_wsol), SOL * 60 / 110);

    // The move's steps are the crank's only, and only in order.
    let swap = |signer: &Pubkey| {
        let agent = Pubkey::find_program_address(&[state::AGENT_SEED, k.mint.as_ref()], &pid()).0;
        Instruction::new_with_bytes(
            pid(),
            &[&[tag::REPOOL_SWAP][..], &1_000u64.to_le_bytes()].concat(),
            vec![
                AccountMeta::new(*signer, true),
                AccountMeta::new(k.coin, false),
                AccountMeta::new_readonly(agent, false),
                AccountMeta::new(ata(&agent, &wsol()), false),
                AccountMeta::new(ata(signer, &wsol()), false),
                AccountMeta::new_readonly(wsol(), false),
                AccountMeta::new_readonly(token_program(), false),
                AccountMeta::new(ata(signer, &stock), false),
                AccountMeta::new(ata(&agent, &stock), false),
                AccountMeta::new_readonly(stock, false),
                AccountMeta::new_readonly(token_program(), false),
                AccountMeta::new_readonly(Pubkey::new_unique(), false),
                AccountMeta::new_readonly(Pubkey::new_unique(), false),
                AccountMeta::new_readonly(asset_pda(&wsol()), false),
                AccountMeta::new_readonly(asset_pda(&stock), false),
            ],
        )
    };
    // A day after the vote the crank has not moved it: anyone may run the steps (each checked on chain), in order.
    assert_eq!(c.process_instruction(&swap(&stranger)).program_result, custom(E::WrongMoveStage), "open to anyone now, but in order");
    let crank = pk(&consts::CRANK);
    put(&c, crank, sol_account(SOL));
    assert_eq!(c.process_instruction(&airdrop_ix(&k, &crank, &[(a, 1)])).program_result, custom(E::MoveInProgress), "no airdrop mid-move");
    assert_eq!(c.process_instruction(&swap(&pk(&consts::CRANK))).program_result, custom(E::WrongMoveStage), "swap before withdraw");
    // A move that can't be carried out does not hold the coin forever: anyone cancels it after MOVE_CANCEL_SECS.
    ok(&c.process_instruction(&cancel(&stranger)), "cancel the stuck move");
    let coin = get(&c, &k.coin).data;
    assert_eq!(coin[state::coin::MOVE_STAGE], state::MOVE_NONE);
    assert_eq!(&coin[state::coin::MOVE_TO], &[0u8; 32]);
    assert_eq!(c.process_instruction(&cancel(&stranger)).program_result, custom(E::WrongMoveStage), "nothing left to cancel");
    let (ix, _) = propose_ix(&k, &e, &e_tok, 3, 0, b"Now OK", b"OK");
    ok(&c.process_instruction(&ix), "proposals open again");
}

#[test]
fn dev_buy_stays_in_the_dev_wallet_capped_at_five_percent() {
    use mutare_program::error::MutareError as E;
    let c = ctx();
    let (k, r) = launch(&c, b"Trump", b"TRUMP", b"");
    ok(&r, "launch");
    // 6% kept by the dev: refused. 4%: fine, and the tokens stay in the dev's own wallet.
    let (greedy, greedy_vault) = fake_pool(&c, &k, &k.coin, consts::SUPPLY / 100 * 94);
    assert_eq!(c.process_instruction(&register_ix(&k, &greedy, &greedy_vault)).program_result, custom(E::PoolUnderfunded));
    let (pool, a_vault) = fake_pool(&c, &k, &k.coin, consts::SUPPLY / 100 * 96);
    let r = c.process_instruction(&register_ix(&k, &pool, &a_vault));
    ok(&r, "register_pool (dev bought 4%)");
    assert_eq!(amount_of(&c, &ata(&k.dev, &k.mint)), consts::SUPPLY / 100 * 4, "the dev buy is in the dev's wallet");
}

/// A Pyth receiver PriceUpdateV2 (Full verification) for `feed`, published now.
fn put_price(c: &Ctx, at: Pubkey, feed: [u8; 32], price: i64, expo: i32, published: i64) {
    let mut d = vec![0u8; 134];
    d[..8].copy_from_slice(&consts::PRICE_UPDATE_DISCRIMINATOR);
    d[40] = 1;
    d[41..73].copy_from_slice(&feed);
    d[73..81].copy_from_slice(&price.to_le_bytes());
    d[81..89].copy_from_slice(&((price as u64) / 1000).to_le_bytes());
    d[89..93].copy_from_slice(&expo.to_le_bytes());
    d[93..101].copy_from_slice(&published.to_le_bytes());
    put(c, at, Account { lamports: SOL, data: d, owner: pk(&consts::PYTH_RECEIVER), executable: false, rent_epoch: 0 });
}

#[test]
fn pool_move_swap_is_priced_by_pyth() {
    use mutare_program::error::MutareError as E;
    let c = ctx();
    put_wsol_mint(&c);
    let stock = stock();
    let mut sm = vec![0u8; 82];
    sm[44] = 6;
    sm[45] = 1;
    put(&c, stock, Account { lamports: SOL, data: sm, owner: token_program(), executable: false, rent_epoch: 0 });
    let (k, r) = launch(&c, b"Trump", b"TRUMP", b"");
    ok(&r, "launch");
    let (pool, a_vault) = fake_pool(&c, &k, &k.coin, consts::SUPPLY);
    ok(&c.process_instruction(&register_ix(&k, &pool, &a_vault)), "register_pool");
    // Put the coin at "withdrawn, moving to the stock" with 2 SOL in its agent.
    let mut coin = get(&c, &k.coin);
    coin.data[state::coin::MOVE_STAGE] = state::MOVE_WITHDRAWN;
    coin.data[state::coin::MOVE_TO].copy_from_slice(stock.as_ref());
    put(&c, k.coin, coin);
    let agent = Pubkey::find_program_address(&[state::AGENT_SEED, k.mint.as_ref()], &pid()).0;
    let crank = pk(&consts::CRANK);
    put(&c, crank, sol_account(10 * SOL));
    put(&c, ata(&agent, &wsol()), token_account(&wsol(), &agent, 2 * SOL, true));
    put(&c, ata(&crank, &wsol()), token_account(&wsol(), &crank, 0, true));
    put(&c, ata(&crank, &stock), token_account(&stock, &crank, 1_000_000_000, false));
    put(&c, ata(&agent, &stock), token_account(&stock, &agent, 0, false));
    // SOL $68.60, the stock $1.00.
    let now = c.mollusk.sysvars.clock.unix_timestamp;
    let (sol_feed, stock_feed) = (Pubkey::new_unique(), Pubkey::new_unique());
    put_price(&c, sol_feed, SOL_FEED, 6_860_000_000, -8, now);
    put_price(&c, stock_feed, STOCK_FEED, 100_000_000, -8, now);
    let swap = |amount: u64, old_feed: Pubkey, new_feed: Pubkey| {
        Instruction::new_with_bytes(
            pid(),
            &[&[tag::REPOOL_SWAP][..], &amount.to_le_bytes()].concat(),
            vec![
                AccountMeta::new(crank, true),
                AccountMeta::new(k.coin, false),
                AccountMeta::new_readonly(agent, false),
                AccountMeta::new(ata(&agent, &wsol()), false),
                AccountMeta::new(ata(&crank, &wsol()), false),
                AccountMeta::new_readonly(wsol(), false),
                AccountMeta::new_readonly(token_program(), false),
                AccountMeta::new(ata(&crank, &stock), false),
                AccountMeta::new(ata(&agent, &stock), false),
                AccountMeta::new_readonly(stock, false),
                AccountMeta::new_readonly(token_program(), false),
                AccountMeta::new_readonly(old_feed, false),
                AccountMeta::new_readonly(new_feed, false),
                AccountMeta::new_readonly(asset_pda(&wsol()), false),
                AccountMeta::new_readonly(asset_pda(&stock), false),
            ],
        )
    };
    // 2 SOL = $137.20. The feeds must be the right assets'; a stale price is refused.
    assert_eq!(c.process_instruction(&swap(0, stock_feed, sol_feed)).program_result, custom(E::BadPrice));
    let stale = Pubkey::new_unique();
    put_price(&c, stale, SOL_FEED, 6_860_000_000, -8, now - consts::MAX_PRICE_AGE_SECS - 1);
    assert_eq!(c.process_instruction(&swap(0, stale, stock_feed)).program_result, custom(E::BadPrice));
    // The crank takes the 2 SOL now and pays nothing yet: the coin is owed 98% of $137.20 in stock ($1 each), which
    // the agent must hold when the new pool opens (the crank sells the SOL in between, e.g. through Jupiter).
    ok(&c.process_instruction(&swap(0, sol_feed, stock_feed)), "swap: SOL to the crank, stock owed");
    assert_eq!(get(&c, &k.coin).data[state::coin::MOVE_STAGE], state::MOVE_SWAPPED);
    assert_eq!(amount_of(&c, &ata(&crank, &wsol())), 2 * SOL, "the crank holds the coin's SOL");
    assert_eq!(amount_of(&c, &ata(&agent, &wsol())), 0);
    let owed = coin_field_u64(&c, &k, state::coin::MOVE_OWED);
    assert!(owed.abs_diff(134_456_000) <= 1, "owed {owed}: 98% of 137.2 stock");
}

fn fees_propose_ix(k: &Coin, proposer: &Pubkey, proposer_token: &Pubkey, round: u64, index: u32, fee_to: u8) -> (Instruction, Pubkey) {
    let (p, pb) = proposal_pda(k, round, index);
    let mut data = vec![tag::PROPOSE, pb, state::KIND_FEES, fee_to];
    data.extend([5u8; 32]);
    (propose_with(k, proposer, proposer_token, p, data), p)
}

fn set_pot(c: &Ctx, k: &Coin, pot: u64) {
    let mut a = get(c, &k.coin);
    state::write_u64(&mut a.data, state::slot(state::coin::POT_BY, 0), pot);
    a.data[state::book_asset(0)].copy_from_slice(wsol().as_ref()); // slot 0 belongs to wSOL
    put(c, k.coin, a);
}

fn airdrop_ix(k: &Coin, crank: &Pubkey, to: &[(Pubkey, u64)]) -> Instruction {
    let temp = Pubkey::find_program_address(&[state::AIRDROP_SEED, k.mint.as_ref(), b"wsol"], &pid()).0;
    let unwrap = Pubkey::find_program_address(&[state::AIRDROP_SEED, k.mint.as_ref()], &pid()).0;
    let mut metas = vec![
        AccountMeta::new(*crank, true),
        AccountMeta::new(k.coin, false),
        AccountMeta::new(ata(&k.coin, &wsol()), false),
        AccountMeta::new_readonly(wsol(), false),
        AccountMeta::new_readonly(token_program(), false),
        AccountMeta::new_readonly(solana_sdk_ids::system_program::id(), false),
        AccountMeta::new(temp, false),
        AccountMeta::new(unwrap, false),
    ];
    let mut data = vec![tag::AIRDROP];
    for (w, a) in to {
        metas.push(AccountMeta::new(*w, false));
        data.extend(a.to_le_bytes());
    }
    Instruction::new_with_bytes(pid(), &data, metas)
}

#[test]
fn fee_direction_vote_and_holder_airdrop() {
    use mutare_program::error::MutareError as E;
    let mut c = ctx();
    put_wsol_mint(&c);
    let (k, r) = launch(&c, b"Trump", b"TRUMP", b"");
    ok(&r, "launch (fees to all holders)");
    assert_eq!(get(&c, &k.coin).data[state::coin::FEE_TO], state::FEE_HOLDERS);
    let (pool, a_vault) = fake_pool(&c, &k, &k.coin, consts::SUPPLY);
    ok(&c.process_instruction(&register_ix(&k, &pool, &a_vault)), "register_pool");

    // Holders airdrop: 3 SOL waiting in the pot, paid as native SOL to wallets; never more than the pot.
    let fee = ata(&k.coin, &wsol());
    put(&c, fee, token_account(&wsol(), &k.coin, 5 * SOL, true));
    set_pot(&c, &k, 3 * SOL);
    let crank = pk(&consts::CRANK);
    put(&c, crank, sol_account(10 * SOL));
    let (h1, h2) = (Pubkey::new_unique(), Pubkey::new_unique());
    put(&c, h1, sol_account(0));
    put(&c, h2, sol_account(SOL));
    assert_eq!(c.process_instruction(&airdrop_ix(&k, &Pubkey::new_unique(), &[(h1, SOL)])).program_result, custom(E::NotCrank));
    assert_eq!(c.process_instruction(&airdrop_ix(&k, &crank, &[(h1, 2 * SOL), (h2, 2 * SOL)])).program_result, custom(E::OverPot));
    let broke = Pubkey::new_unique();
    put(&c, broke, sol_account(0));
    ok(&c.process_instruction(&airdrop_ix(&k, &crank, &[(broke, 1_000)])), "airdrop to an empty wallet below rent (skipped, not failed)");
    assert_eq!(get(&c, &broke).lamports, 0);
    assert_eq!(book0(&c, &k, state::coin::POT_BY), 3 * SOL, "the skipped share stays in the pot");
    let crank_before = get(&c, &crank).lamports;
    ok(&c.process_instruction(&airdrop_ix(&k, &crank, &[(h1, 2 * SOL), (h2, SOL)])), "airdrop");
    assert_eq!(get(&c, &h1).lamports, 2 * SOL);
    assert_eq!(get(&c, &h2).lamports, 2 * SOL);
    assert_eq!(amount_of(&c, &fee), 2 * SOL, "the pot left the fee account; the rest stays for voters");
    assert_eq!(book0(&c, &k, state::coin::POT_BY), 0);
    assert_eq!(get(&c, &crank).lamports, crank_before, "the crank's rent for the unwrap came back");

    // A fee-direction vote: not the current one; passes at 5%.
    let (a, a_tok) = holder(&c, &k, 40_000_000);
    let (b, b_tok) = holder(&c, &k, 30_000_000);
    let (ix, _) = fees_propose_ix(&k, &a, &a_tok, 1, 0, state::FEE_HOLDERS);
    assert_eq!(c.process_instruction(&ix).program_result, custom(E::InvalidFeeDirection));
    let (ix, _) = fees_propose_ix(&k, &a, &a_tok, 1, 0, 9);
    assert_eq!(c.process_instruction(&ix).program_result, custom(E::InvalidFeeDirection));
    let (ix, p0) = fees_propose_ix(&k, &a, &a_tok, 1, 0, state::FEE_BURN);
    ok(&c.process_instruction(&ix), "propose: fees to buyback and burn");
    ok(&c.process_instruction(&vote_ix(&k, 1, &a, &a_tok, &p0)), "vote 4%");
    warp(&mut c, consts::ROUND_SECS + consts::CHECK_SECS);
    ok(&c.process_instruction(&recount_ix(&k, 1, &[(p0, vec![(a, a_tok)])])), "recount");
    ok(&c.process_instruction(&settle_ix(&k, &[p0])), "settle at 4% (fails)");
    assert_eq!(get(&c, &k.coin).data[state::coin::FEE_TO], state::FEE_HOLDERS);
    warp(&mut c, consts::COOLDOWN_SECS);
    let (ix, q0) = fees_propose_ix(&k, &a, &a_tok, 2, 0, state::FEE_BURN);
    ok(&c.process_instruction(&ix), "propose again");
    ok(&c.process_instruction(&vote_ix(&k, 2, &a, &a_tok, &q0)), "vote a");
    ok(&c.process_instruction(&vote_ix(&k, 2, &b, &b_tok, &q0)), "vote b");
    warp(&mut c, consts::ROUND_SECS + consts::CHECK_SECS);
    ok(&c.process_instruction(&recount_ix(&k, 2, &[(q0, vec![(a, a_tok), (b, b_tok)])])), "recount");
    ok(&c.process_instruction(&settle_ix(&k, &[q0])), "settle at 7% (passes)");
    assert_eq!(get(&c, &k.coin).data[state::coin::FEE_TO], state::FEE_BURN);
    set_pot(&c, &k, SOL);
    assert_eq!(c.process_instruction(&airdrop_ix(&k, &crank, &[(h1, SOL)])).program_result, custom(E::InvalidFeeDirection), "no airdrop once fees go to burn");
}

/// `start_sqrt_price` as the program computes it (30 SOL of market cap, converted with the asset's reference price).
fn start_for(ref_price: u128, decimals: u8) -> u128 {
    let per_unit = ref_price as f64 / 1e6 / 10f64.powi(decimals as i32);
    ((consts::START_MCAP_LAMPORTS as f64 / consts::SUPPLY as f64 / per_unit).sqrt() * 18_446_744_073_709_551_616.0) as u128
}

#[test]
fn asset_list_and_a_launch_against_a_prestock() {
    use mutare_program::error::MutareError as E;
    let mut c = ctx();
    put_wsol_mint(&c);
    // A PreStock-like asset: plain mint, 6 decimals, no Pyth feed (launch only).
    let pre = Pubkey::new_unique();
    let mut pm = vec![0u8; 82];
    pm[44] = 6;
    pm[45] = 1;
    put(&c, pre, Account { lamports: SOL, data: pm, owner: token_program(), executable: false, rent_epoch: 0 });
    let (rec, bump) = Pubkey::find_program_address(&[state::ASSET_SEED, pre.as_ref()], &pid());
    let add = |admin: Pubkey| {
        let mut data = vec![tag::ADD_ASSET, bump];
        data.extend([0u8; 32]);
        data.extend(s(b"OPENAI"));
        Instruction::new_with_bytes(
            pid(),
            &data,
            vec![
                AccountMeta::new(admin, true),
                AccountMeta::new(rec, false),
                AccountMeta::new_readonly(pre, false),
                AccountMeta::new_readonly(token_program(), false),
                AccountMeta::new_readonly(solana_sdk_ids::system_program::id(), false),
            ],
        )
    };
    let stranger = Pubkey::new_unique();
    put(&c, stranger, sol_account(SOL));
    assert_eq!(c.process_instruction(&add(stranger)).program_result, custom(E::NotAdmin), "only the admin lists assets");
    let admin = pk(&consts::ADMIN);
    put(&c, admin, sol_account(SOL));
    ok(&c.process_instruction(&add(admin)), "admin lists OPENAI");
    let d = get(&c, &rec).data;
    assert_eq!((d[state::asset::ENABLED], d[state::asset::DECIMALS]), (1, 6));

    // The crank sets its reference price: 1 OPENAI = 2 SOL.
    let price: u128 = 2_000_000_000 * 1_000_000;
    let set_price = |signer: Pubkey, p: u128| {
        Instruction::new_with_bytes(
            pid(),
            &[&[tag::SET_ASSET_PRICE][..], &p.to_le_bytes()].concat(),
            vec![AccountMeta::new_readonly(signer, true), AccountMeta::new(rec, false)],
        )
    };
    assert_eq!(c.process_instruction(&set_price(stranger, price)).program_result, custom(E::NotCrank));
    let crank = pk(&consts::CRANK);
    put(&c, crank, sol_account(SOL));
    ok(&c.process_instruction(&set_price(crank, price)), "crank sets the reference price");

    // A launch against it: the start price must be 30 SOL of market cap in OPENAI (within 5%).
    let want = start_for(price, 6);
    let (k, r) = launch(&c, b"Pre", b"PRE", b"");
    ok(&r, "launch");
    let (pool, a_vault) = fake_pool_q(&c, &k, &k.coin, consts::SUPPLY, &pre, want * 110 / 100);
    assert_eq!(c.process_instruction(&register_ix_q(&k, &pool, &a_vault, &pre)).program_result, custom(E::BadLaunchTerms), "start price 21% off");
    let (pool, a_vault) = fake_pool_q(&c, &k, &k.coin, consts::SUPPLY, &pre, want * 1001 / 1000);
    assert_eq!(c.process_instruction(&register_ix_q(&k, &pool, &a_vault, &wsol())).program_result, custom(E::InvalidPoolAsset), "the record must be the pool's quote");
    ok(&c.process_instruction(&register_ix_q(&k, &pool, &a_vault, &pre)), "register against OPENAI");
    let coin = get(&c, &k.coin).data;
    assert_eq!(&coin[state::coin::QUOTE], pre.as_ref());
    assert_eq!(coin[state::coin::QUOTE_MOVABLE], 0, "no Pyth feed: launch only");

    // Its pool can't be voted away (no oracle to price the move), and nothing can be moved INTO it.
    let (a, a_tok) = holder(&c, &k, 60_000_000);
    let (ix, _) = repool_propose_ix(&k, &a, &a_tok, 1, 0, &wsol());
    assert_eq!(c.process_instruction(&ix).program_result, custom(E::InvalidPoolAsset));
    let (k2, r) = launch(&c, b"Sol", b"SOLC", b"");
    ok(&r, "launch against SOL");
    let (pool2, v2) = fake_pool(&c, &k2, &k2.coin, consts::SUPPLY);
    ok(&c.process_instruction(&register_ix(&k2, &pool2, &v2)), "register against SOL");
    assert_eq!(get(&c, &k2.coin).data[state::coin::QUOTE_MOVABLE], 1);
    let (b, b_tok) = holder(&c, &k2, 60_000_000);
    let (ix, _) = repool_propose_ix(&k2, &b, &b_tok, 1, 0, &pre);
    assert_eq!(c.process_instruction(&ix).program_result, custom(E::InvalidPoolAsset));

    // A stale reference price stops new launches against it; a disabled asset too.
    warp(&mut c, consts::MAX_REF_PRICE_AGE_SECS + 1);
    let (k3, r) = launch(&c, b"Late", b"LATE", b"");
    ok(&r, "launch");
    let (pool3, v3) = fake_pool_q(&c, &k3, &k3.coin, consts::SUPPLY, &pre, want);
    assert_eq!(c.process_instruction(&register_ix_q(&k3, &pool3, &v3, &pre)).program_result, custom(E::BadPrice), "stale reference price");
    ok(&c.process_instruction(&set_price(crank, price)), "fresh price");
    let disable = Instruction::new_with_bytes(
        pid(),
        &[&[tag::SET_ASSET, 0][..], &[0u8; 32][..]].concat(),
        vec![AccountMeta::new_readonly(admin, true), AccountMeta::new(rec, false)],
    );
    ok(&c.process_instruction(&disable), "admin disables OPENAI");
    assert_eq!(c.process_instruction(&register_ix_q(&k3, &pool3, &v3, &pre)).program_result, custom(E::InvalidPoolAsset), "disabled");
}

/// A moved pool keeps the old pool's shape: its lower bound sits in the same proportion to its price, so the same
/// amounts open at the same value (a full-range pool would take them at a far lower price).
#[test]
fn moved_pool_keeps_the_old_pool_shape() {
    use mutare_program::instructions::repool_create::new_lower_bound;
    // a launch pool: lower bound at the launch price, price 4x higher after buys (sqrt 2x)
    let old_min = consts::START_SQRT_PRICE;
    let old_price = consts::START_SQRT_PRICE * 2;
    // the new asset is worth 1/70 of the old per base unit: new sqrt price ~ old / sqrt(70)
    let new_price = (old_price as f64 / 70f64.sqrt()) as u128;
    let b = new_lower_bound(new_price, old_min as f64 / old_price as f64);
    let ratio = b as f64 / new_price as f64;
    assert!((ratio - 0.5).abs() < 1e-12, "same min/price ratio, got {ratio}");
    // and never below DAMM's minimum
    assert_eq!(new_lower_bound(consts::MIN_SQRT_PRICE * 2, 1e-6), consts::MIN_SQRT_PRICE);
    // a full-range old pool stays (effectively) full range
    assert!(new_lower_bound(old_price, consts::MIN_SQRT_PRICE as f64 / old_price as f64) <= consts::MIN_SQRT_PRICE * 2);
}

// ---- Stocks priced by their reference Raydium pool (no Pyth feed) ----

/// A Raydium CLMM pool of (mint0, mint1) and its observation account holding `records` (timestamp, tick_cumulative)
/// in ring order, `newest` the index of the latest one.
fn put_raydium(c: &Ctx, pool: Pubkey, obs: Pubkey, mint0: &Pubkey, mint1: &Pubkey, records: &[(u32, i64)], newest: u16) {
    let mut p = vec![0u8; 1544];
    p[..8].copy_from_slice(&consts::RAYDIUM_POOL_DISCRIMINATOR);
    p[73..105].copy_from_slice(mint0.as_ref());
    p[105..137].copy_from_slice(mint1.as_ref());
    p[201..233].copy_from_slice(obs.as_ref());
    put(c, pool, Account { lamports: SOL, data: p, owner: pk(&consts::RAYDIUM_CLMM), executable: false, rent_epoch: 0 });
    let mut o = vec![0u8; 4483];
    o[..8].copy_from_slice(&consts::RAYDIUM_OBSERVATION_DISCRIMINATOR);
    o[8] = 1;
    o[17..19].copy_from_slice(&newest.to_le_bytes());
    o[19..51].copy_from_slice(pool.as_ref());
    for (i, (t, cum)) in records.iter().enumerate() {
        let at = 51 + 44 * i;
        o[at..at + 4].copy_from_slice(&t.to_le_bytes());
        o[at + 4..at + 12].copy_from_slice(&cum.to_le_bytes());
    }
    put(c, obs, Account { lamports: SOL, data: o, owner: pk(&consts::RAYDIUM_CLMM), executable: false, rent_epoch: 0 });
}

/// 100 records 15 s apart at a constant `tick`, the newest `age` seconds ago, stored as a ring whose newest is at `newest`.
fn history(now: i64, age: i64, tick: i64, newest: usize) -> Vec<(u32, i64)> {
    let mut ring = vec![(0u32, 0i64); 100];
    for k in 0..100usize {
        let t = (now - age - 15 * (99 - k) as i64) as u32; // k = 99 is the newest
        ring[(newest + 1 + k) % 100] = (t, tick * 15 * k as i64);
    }
    ring
}

fn set_asset_ix(admin: &Pubkey, mint: &Pubkey, enabled: u8, feed: [u8; 32], kind: Option<u8>, pool: Option<Pubkey>) -> Instruction {
    let mut data = vec![tag::SET_ASSET, enabled];
    data.extend(feed);
    data.extend(kind);
    let mut accounts = vec![AccountMeta::new(*admin, true), AccountMeta::new(asset_pda(mint), false)];
    accounts.extend(pool.map(|p| AccountMeta::new_readonly(p, false)));
    Instruction::new_with_bytes(pid(), &data, accounts)
}

#[test]
fn a_stock_without_pyth_is_priced_by_its_raydium_pools_average() {
    use mutare_program::error::MutareError as E;
    let c = ctx();
    put_wsol_mint(&c);
    let stock = stock();
    let mut sm = vec![0u8; 82];
    sm[44] = 6;
    sm[45] = 1;
    put(&c, stock, Account { lamports: SOL, data: sm, owner: token_program(), executable: false, rent_epoch: 0 });
    let usdc = pk(&consts::USDC);
    let now = c.mollusk.sysvars.clock.unix_timestamp;
    // The stock trades at $2.00 in its reference pool (tick 6932: 1.0001^6932 = 2.00004 USDC per stock, both 6 decimals).
    let (pool, obs) = (Pubkey::new_unique(), Pubkey::new_unique());
    put_raydium(&c, pool, obs, &stock, &usdc, &history(now, 30, 6932, 37), 37);
    let admin = pk(&consts::ADMIN);
    put(&c, admin, sol_account(SOL));
    ok(&c.process_instruction(&set_asset_ix(&admin, &stock, 1, pool.to_bytes(), Some(state::PRICE_RAYDIUM), Some(pool))), "set the reference pool");
    assert_eq!(get(&c, &asset_pda(&stock)).data[state::asset::PRICE_KIND], state::PRICE_RAYDIUM);

    let (k, r) = launch(&c, b"Trump", b"TRUMP", b"");
    ok(&r, "launch");
    let (cpool, a_vault) = fake_pool(&c, &k, &k.coin, consts::SUPPLY);
    ok(&c.process_instruction(&register_ix(&k, &cpool, &a_vault)), "register_pool");
    let mut coin = get(&c, &k.coin);
    coin.data[state::coin::MOVE_STAGE] = state::MOVE_WITHDRAWN;
    coin.data[state::coin::MOVE_TO].copy_from_slice(stock.as_ref());
    put(&c, k.coin, coin);
    let agent = Pubkey::find_program_address(&[state::AGENT_SEED, k.mint.as_ref()], &pid()).0;
    let crank = pk(&consts::CRANK);
    put(&c, crank, sol_account(10 * SOL));
    put(&c, ata(&agent, &wsol()), token_account(&wsol(), &agent, 2 * SOL, true));
    put(&c, ata(&crank, &wsol()), token_account(&wsol(), &crank, 0, true));
    put(&c, ata(&crank, &stock), token_account(&stock, &crank, 1_000_000_000, false));
    put(&c, ata(&agent, &stock), token_account(&stock, &agent, 0, false));
    let (sol_feed, usdc_feed) = (Pubkey::new_unique(), Pubkey::new_unique());
    put_price(&c, sol_feed, SOL_FEED, 6_860_000_000, -8, now); // SOL $68.60
    put_price(&c, usdc_feed, consts::USDC_USD_FEED, 100_000_000, -8, now); // USDC $1.00
    let swap = |amount: u64, new_price: Pubkey, o: Pubkey, quote_price: Pubkey| {
        Instruction::new_with_bytes(
            pid(),
            &[&[tag::REPOOL_SWAP][..], &amount.to_le_bytes()].concat(),
            vec![
                AccountMeta::new(crank, true),
                AccountMeta::new(k.coin, false),
                AccountMeta::new_readonly(agent, false),
                AccountMeta::new(ata(&agent, &wsol()), false),
                AccountMeta::new(ata(&crank, &wsol()), false),
                AccountMeta::new_readonly(wsol(), false),
                AccountMeta::new_readonly(token_program(), false),
                AccountMeta::new(ata(&crank, &stock), false),
                AccountMeta::new(ata(&agent, &stock), false),
                AccountMeta::new_readonly(stock, false),
                AccountMeta::new_readonly(token_program(), false),
                AccountMeta::new_readonly(sol_feed, false),
                AccountMeta::new_readonly(new_price, false),
                AccountMeta::new_readonly(asset_pda(&wsol()), false),
                AccountMeta::new_readonly(asset_pda(&stock), false),
                AccountMeta::new_readonly(o, false),
                AccountMeta::new_readonly(quote_price, false),
            ],
        )
    };
    // 2 SOL = $137.20 = 68.6 stock at $2.00.
    // The price account must be the asset's reference pool, with that pool's own history and the USDC/USD price.
    let (other, other_obs) = (Pubkey::new_unique(), Pubkey::new_unique());
    put_raydium(&c, other, other_obs, &stock, &usdc, &history(now, 30, 9000, 0), 0);
    assert_eq!(c.process_instruction(&swap(68_000_000, other, other_obs, usdc_feed)).program_result, custom(E::BadPrice));
    assert_eq!(c.process_instruction(&swap(68_000_000, pool, other_obs, usdc_feed)).program_result, custom(E::BadPrice));
    assert_eq!(c.process_instruction(&swap(68_000_000, pool, obs, sol_feed)).program_result, custom(E::BadPrice));
    // A stale pool (newest record over MAX_TWAP_AGE_SECS old) and a history shorter than the window are refused.
    put_raydium(&c, pool, obs, &stock, &usdc, &history(now, consts::MAX_TWAP_AGE_SECS + 1, 6932, 37), 37);
    assert_eq!(c.process_instruction(&swap(68_000_000, pool, obs, usdc_feed)).program_result, custom(E::BadPrice));
    let mut short = vec![(0u32, 0i64); 100];
    short[0] = ((now - 40) as u32, 0);
    short[1] = ((now - 10) as u32, 6932 * 30);
    put_raydium(&c, pool, obs, &stock, &usdc, &short, 1);
    assert_eq!(c.process_instruction(&swap(68_000_000, pool, obs, usdc_feed)).program_result, custom(E::BadPrice));
    // The price is the AVERAGE: a pool pushed to $4 for the last 15 s of the 60 s window averages to ~$2.38 - not $4 -
    // and the price pushed inside the transaction (the pool's current tick) is never read at all.
    let mut spiked = history(now, 30, 6932, 37);
    let (t, cum) = spiked[37];
    spiked[37] = (t, cum - 6932 * 15 + 13863 * 15); // the last segment held tick 13863 (= $4.00)
    put_raydium(&c, pool, obs, &stock, &usdc, &spiked, 37);
    let snapshot = (get(&c, &k.coin), get(&c, &ata(&agent, &wsol())), get(&c, &ata(&crank, &wsol())));
    ok(&c.process_instruction(&swap(0, pool, obs, usdc_feed)), "swap at the spiked average");
    let owed = coin_field_u64(&c, &k, state::coin::MOVE_OWED) as f64 / 1e6;
    assert!((owed - 137.2 / 2.378 * 0.98).abs() < 0.2, "owed {owed}: priced at the ~$2.38 average, not $4 ({:.1})", 137.2 / 4.0 * 0.98);
    // Back to the clean history; this time the crank pays 68 stock up front (counted toward what is owed).
    put(&c, k.coin, snapshot.0);
    put(&c, ata(&agent, &wsol()), snapshot.1);
    put(&c, ata(&crank, &wsol()), snapshot.2);
    put_raydium(&c, pool, obs, &stock, &usdc, &history(now, 30, 6932, 37), 37);
    ok(&c.process_instruction(&swap(68_000_000, pool, obs, usdc_feed)), "swap priced by the pool's average, paid up front");
    assert_eq!(get(&c, &k.coin).data[state::coin::MOVE_STAGE], state::MOVE_SWAPPED);
    assert_eq!(amount_of(&c, &ata(&agent, &stock)), 68_000_000);
    let owed = coin_field_u64(&c, &k, state::coin::MOVE_OWED) as f64 / 1e6;
    assert!((owed - 68.6 * 0.98).abs() < 0.05, "owed {owed}: 98% of 68.6 stock"); // 68 held >= 67.2 owed
}

#[test]
fn set_asset_checks_the_reference_pool_and_remove_asset_returns_the_rent() {
    use mutare_program::error::MutareError as E;
    let c = ctx();
    let stock = stock();
    let usdc = pk(&consts::USDC);
    let now = c.mollusk.sysvars.clock.unix_timestamp;
    let admin = pk(&consts::ADMIN);
    put(&c, admin, sol_account(SOL));
    let (pool, obs) = (Pubkey::new_unique(), Pubkey::new_unique());
    put_raydium(&c, pool, obs, &usdc, &stock, &history(now, 30, -6932, 5), 5); // the stock as mint_1
    // Not the admin; a pool of another token; a pool not owned by Raydium; a feed that is not the pool: refused.
    let someone = Pubkey::new_unique();
    put(&c, someone, sol_account(SOL));
    assert_eq!(c.process_instruction(&set_asset_ix(&someone, &stock, 1, pool.to_bytes(), Some(1), Some(pool))).program_result, custom(E::NotAdmin));
    let (wrong, wrong_obs) = (Pubkey::new_unique(), Pubkey::new_unique());
    put_raydium(&c, wrong, wrong_obs, &usdc, &Pubkey::new_unique(), &history(now, 30, 1, 0), 0);
    assert_eq!(c.process_instruction(&set_asset_ix(&admin, &stock, 1, wrong.to_bytes(), Some(1), Some(wrong))).program_result, custom(E::BadPrice));
    let mut fake = get(&c, &pool);
    fake.owner = Pubkey::new_unique();
    let fake_pool = Pubkey::new_unique();
    put(&c, fake_pool, fake);
    assert_eq!(c.process_instruction(&set_asset_ix(&admin, &stock, 1, fake_pool.to_bytes(), Some(1), Some(fake_pool))).program_result, custom(E::BadPrice));
    assert_eq!(c.process_instruction(&set_asset_ix(&admin, &stock, 1, [7u8; 32], Some(1), Some(pool))).program_result, custom(E::BadPrice));
    ok(&c.process_instruction(&set_asset_ix(&admin, &stock, 1, pool.to_bytes(), Some(1), Some(pool))), "reference pool set");
    // The old two-field form still sets a Pyth feed (kind back to Pyth).
    ok(&c.process_instruction(&set_asset_ix(&admin, &stock, 1, STOCK_FEED, None, None)), "pyth feed");
    assert_eq!(get(&c, &asset_pda(&stock)).data[state::asset::PRICE_KIND], state::PRICE_PYTH);

    // remove_asset: admin only, and only a disabled asset; the rent goes to the admin.
    let remove = |who: &Pubkey| Instruction::new_with_bytes(pid(), &[tag::REMOVE_ASSET], vec![AccountMeta::new(*who, true), AccountMeta::new(asset_pda(&stock), false)]);
    assert_eq!(c.process_instruction(&remove(&admin)).program_result, custom(E::InvalidPoolAsset));
    ok(&c.process_instruction(&set_asset_ix(&admin, &stock, 0, [0u8; 32], None, None)), "disable");
    assert_eq!(c.process_instruction(&remove(&someone)).program_result, custom(E::NotAdmin));
    let (before, rent) = (get(&c, &admin).lamports, get(&c, &asset_pda(&stock)).lamports);
    ok(&c.process_instruction(&remove(&admin)), "remove");
    assert_eq!(get(&c, &asset_pda(&stock)).lamports, 0, "record closed");
    assert_eq!(get(&c, &admin).lamports, before + rent, "its rent back to the admin");
}

#[test]
fn a_coin_on_a_pair_that_gained_a_price_can_vote_to_move() {
    use mutare_program::error::MutareError as E;
    let c = ctx();
    put_wsol_mint(&c);
    let stock = stock();
    let (k, r) = launch(&c, b"Trump", b"TRUMP", b"");
    ok(&r, "launch");
    let (pool, a_vault) = fake_pool(&c, &k, &k.coin, consts::SUPPLY);
    ok(&c.process_instruction(&register_ix(&k, &pool, &a_vault)), "register_pool");
    // The coin sits on the stock, launched while the stock had no price (pair not movable).
    let mut coin = get(&c, &k.coin);
    coin.data[state::coin::QUOTE].copy_from_slice(stock.as_ref());
    coin.data[state::coin::QUOTE_MOVABLE] = 0;
    put(&c, k.coin, coin);
    let (a, a_tok) = holder(&c, &k, 60_000_000);
    let (ix, _) = repool_propose_ix(&k, &a, &a_tok, 1, 0, &wsol());
    assert_eq!(c.process_instruction(&ix).program_result, custom(E::InvalidPoolAsset), "pair not movable yet");
    // A record of another asset doesn't count.
    let (mut ix, _) = repool_propose_ix(&k, &a, &a_tok, 1, 0, &wsol());
    ix.accounts.push(AccountMeta::new_readonly(asset_pda(&wsol()), false));
    assert_eq!(c.process_instruction(&ix).program_result, custom(E::InvalidPoolAsset));
    // The stock has a price source now (its record shows it): the move can be proposed and the coin is marked movable.
    let (mut ix, _) = repool_propose_ix(&k, &a, &a_tok, 1, 0, &wsol());
    ix.accounts.push(AccountMeta::new_readonly(asset_pda(&stock), false));
    ok(&c.process_instruction(&ix), "propose the move off the now-priced pair");
    assert_eq!(get(&c, &k.coin).data[state::coin::QUOTE_MOVABLE], 1);
}

#[test]
fn the_new_pool_opens_only_once_the_agent_holds_what_the_coin_is_owed() {
    use mutare_program::error::MutareError as E;
    let c = ctx();
    put_wsol_mint(&c);
    let stock = stock();
    let mut sm = vec![0u8; 82];
    sm[44] = 6;
    sm[45] = 1;
    put(&c, stock, Account { lamports: SOL, data: sm, owner: token_program(), executable: false, rent_epoch: 0 });
    let (k, r) = launch(&c, b"Trump", b"TRUMP", b"");
    ok(&r, "launch");
    let (old_pool, a_vault) = fake_pool(&c, &k, &k.coin, consts::SUPPLY);
    ok(&c.process_instruction(&register_ix(&k, &old_pool, &a_vault)), "register_pool");
    // Swapped: the coin is owed 1,000 stock units, its old pool's shape saved (r = 0.5).
    let mut coin = get(&c, &k.coin);
    coin.data[state::coin::MOVE_STAGE] = state::MOVE_SWAPPED;
    coin.data[state::coin::MOVE_TO].copy_from_slice(stock.as_ref());
    state::write_u32(&mut coin.data, state::coin::MOVE_SHAPE, 1 << 31);
    state::write_u64(&mut coin.data, state::coin::MOVE_OWED, 1_000);
    put(&c, k.coin, coin);
    let agent = Pubkey::find_program_address(&[state::AGENT_SEED, k.mint.as_ref()], &pid()).0;
    let crank = pk(&consts::CRANK);
    put(&c, crank, sol_account(10 * SOL));
    put(&c, ata(&agent, &k.mint), token_account(&k.mint, &agent, 1_000_000, false));
    let create = |sqrt_price: u128| {
        let mut data = vec![tag::REPOOL_CREATE];
        data.extend(sqrt_price.to_le_bytes());
        data.extend(1_000u128.to_le_bytes());
        data.push(0);
        let u = Pubkey::new_unique;
        Instruction::new_with_bytes(pid(), &data, vec![
            AccountMeta::new(crank, true), AccountMeta::new(k.coin, false), AccountMeta::new(agent, false),
            AccountMeta::new(u(), true), AccountMeta::new(u(), false), AccountMeta::new_readonly(pk(&consts::DAMM_POOL_AUTHORITY), false),
            AccountMeta::new(u(), false), AccountMeta::new(u(), false), AccountMeta::new(k.mint, false),
            AccountMeta::new_readonly(stock, false), AccountMeta::new(u(), false), AccountMeta::new(u(), false),
            AccountMeta::new(ata(&agent, &k.mint), false), AccountMeta::new(ata(&agent, &stock), false),
            AccountMeta::new_readonly(token_program(), false), AccountMeta::new_readonly(token_program(), false),
            AccountMeta::new_readonly(pk(&consts::TOKEN_2022_PROGRAM), false), AccountMeta::new_readonly(pk(&consts::SYSTEM_PROGRAM), false),
            AccountMeta::new_readonly(pk(&consts::DAMM_EVENT_AUTHORITY), false), AccountMeta::new_readonly(pk(&consts::DAMM_V2), false),
            AccountMeta::new_readonly(pk(&consts::MEMO_PROGRAM), false), AccountMeta::new_readonly(old_pool, false),
        ])
    };
    let sp = consts::START_SQRT_PRICE;
    // One unit short of what is owed: refused before anything else happens (the whole move transaction fails).
    put(&c, ata(&agent, &stock), token_account(&stock, &agent, 999, false));
    assert_eq!(c.process_instruction(&create(sp)).program_result, custom(E::UnfairSwap));
    // What is owed is there: the owed check passes (this stand-in then stops at the opening-price check).
    put(&c, ata(&agent, &stock), token_account(&stock, &agent, 1_000, false));
    let r = c.process_instruction(&create(sp)).program_result;
    assert_ne!(r, custom(E::UnfairSwap), "the agent holds what it is owed");
    assert_eq!(r, custom(E::BadNewPool));
}
