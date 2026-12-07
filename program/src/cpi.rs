//! Calls into SPL Token, the Associated Token Account program and Metaplex Token Metadata, encoded by hand.

use pinocchio::{
    cpi::{invoke, invoke_signed, Signer},
    instruction::{InstructionAccount, InstructionView},
    AccountView, ProgramResult,
};

use crate::consts::{self, METADATA_PROGRAM, TOKEN_PROGRAM};

/// SPL Token `Transfer` (3) of `amount` from `from` to `to`, authority `auth` (a signer, or a PDA in `signer`).
pub fn token_transfer(token: &AccountView, from: &AccountView, to: &AccountView, auth: &AccountView, amount: u64, signer: &[Signer]) -> ProgramResult {
    let mut d = [0u8; 9];
    d[0] = 3;
    d[1..].copy_from_slice(&amount.to_le_bytes());
    let m = [
        InstructionAccount::writable(from.address()),
        InstructionAccount::writable(to.address()),
        InstructionAccount::readonly_signer(auth.address()),
    ];
    invoke_signed(&InstructionView { program_id: token.address(), accounts: &m, data: &d }, &[from, to, auth], signer)
}

/// SPL Token / Token-2022 `TransferChecked` (12): works for every mint, including Token-2022 ones (tokenized stocks).
pub fn transfer_checked(program: &AccountView, from: &AccountView, mint: &AccountView, to: &AccountView, auth: &AccountView, amount: u64, decimals: u8, signer: &[Signer]) -> ProgramResult {
    let mut d = [0u8; 10];
    d[0] = 12;
    d[1..9].copy_from_slice(&amount.to_le_bytes());
    d[9] = decimals;
    let m = [
        InstructionAccount::writable(from.address()),
        InstructionAccount::readonly(mint.address()),
        InstructionAccount::writable(to.address()),
        InstructionAccount::readonly_signer(auth.address()),
    ];
    invoke_signed(&InstructionView { program_id: program.address(), accounts: &m, data: &d }, &[from, mint, to, auth], signer)
}

/// SPL Token `CloseAccount` (9): closes an empty token account, its rent to `to`, authority `auth`.
pub fn close_account(token: &AccountView, account: &AccountView, to: &AccountView, auth: &AccountView, signer: &[Signer]) -> ProgramResult {
    let d = [9u8];
    let m = [
        InstructionAccount::writable(account.address()),
        InstructionAccount::writable(to.address()),
        InstructionAccount::readonly_signer(auth.address()),
    ];
    invoke_signed(&InstructionView { program_id: token.address(), accounts: &m, data: &d }, &[account, to, auth], signer)
}

/// SPL Token `Burn` (8) of `amount` from `account`, authority `auth`.
pub fn token_burn(token: &AccountView, account: &AccountView, mint: &AccountView, auth: &AccountView, amount: u64, signer: &[Signer]) -> ProgramResult {
    let mut d = [0u8; 9];
    d[0] = 8;
    d[1..].copy_from_slice(&amount.to_le_bytes());
    let m = [
        InstructionAccount::writable(account.address()),
        InstructionAccount::writable(mint.address()),
        InstructionAccount::readonly_signer(auth.address()),
    ];
    invoke_signed(&InstructionView { program_id: token.address(), accounts: &m, data: &d }, &[account, mint, auth], signer)
}

/// SPL Token `MintTo` (7).
pub fn token_mint_to(token: &AccountView, mint: &AccountView, to: &AccountView, auth: &AccountView, amount: u64, signer: &[Signer]) -> ProgramResult {
    let mut d = [0u8; 9];
    d[0] = 7;
    d[1..].copy_from_slice(&amount.to_le_bytes());
    let m = [
        InstructionAccount::writable(mint.address()),
        InstructionAccount::writable(to.address()),
        InstructionAccount::readonly_signer(auth.address()),
    ];
    invoke_signed(&InstructionView { program_id: token.address(), accounts: &m, data: &d }, &[mint, to, auth], signer)
}

/// SPL Token `SetAuthority` (6) for the mint authority (type 0) to None: no more tokens, ever.
pub fn revoke_mint_authority(token: &AccountView, mint: &AccountView, auth: &AccountView, signer: &[Signer]) -> ProgramResult {
    let d = [6u8, 0, 0];
    let m = [InstructionAccount::writable(mint.address()), InstructionAccount::readonly_signer(auth.address())];
    invoke_signed(&InstructionView { program_id: token.address(), accounts: &m, data: &d }, &[mint, auth], signer)
}

/// SPL Token `InitializeMint2` (20): `decimals`, mint authority `authority`, no freeze authority.
pub fn initialize_mint(token: &AccountView, mint: &AccountView, authority: &[u8; 32], decimals: u8) -> ProgramResult {
    let mut d = [0u8; 35];
    d[0] = 20;
    d[1] = decimals;
    d[2..34].copy_from_slice(authority);
    d[34] = 0;
    let m = [InstructionAccount::writable(mint.address())];
    invoke(&InstructionView { program_id: token.address(), accounts: &m, data: &d }, &[mint])
}

/// SPL Token `InitializeAccount3` (18): a token account of `mint` owned by `owner`.
pub fn initialize_account(token: &AccountView, account: &AccountView, mint: &AccountView, owner: &[u8; 32]) -> ProgramResult {
    let mut d = [0u8; 33];
    d[0] = 18;
    d[1..].copy_from_slice(owner);
    let m = [InstructionAccount::writable(account.address()), InstructionAccount::readonly(mint.address())];
    invoke(&InstructionView { program_id: token.address(), accounts: &m, data: &d }, &[account, mint])
}

/// Associated Token Account `CreateIdempotent` (1).
pub fn create_ata(ata_program: &AccountView, payer: &AccountView, ata: &AccountView, owner: &AccountView, mint: &AccountView, system: &AccountView, token: &AccountView) -> ProgramResult {
    let m = [
        InstructionAccount::writable_signer(payer.address()),
        InstructionAccount::writable(ata.address()),
        InstructionAccount::readonly(owner.address()),
        InstructionAccount::readonly(mint.address()),
        InstructionAccount::readonly(system.address()),
        InstructionAccount::readonly(token.address()),
    ];
    invoke(&InstructionView { program_id: ata_program.address(), accounts: &m, data: &[1] }, &[payer, ata, owner, mint, system, token])
}

/// Borsh `DataV2 { name, symbol, uri, seller_fee_basis_points: 0, creators: None, collection: None, uses: None }`.
fn data_v2(out: &mut [u8], off: &mut usize, name: &[u8], symbol: &[u8], uri: &[u8]) {
    for s in [name, symbol, uri] {
        out[*off..*off + 4].copy_from_slice(&(s.len() as u32).to_le_bytes());
        out[*off + 4..*off + 4 + s.len()].copy_from_slice(s);
        *off += 4 + s.len();
    }
    out[*off..*off + 5].copy_from_slice(&[0, 0, 0, 0, 0]); // fee u16 = 0, creators None, collection None, uses None
    *off += 5;
}

const META_BUF: usize = 1 + 12 + consts::MAX_NAME + consts::MAX_SYMBOL + consts::MAX_URI + 5 + 8;

/// Metaplex `CreateMetadataAccountV3` (33), mutable, with `authority` (the coin PDA) as mint and update authority.
pub fn create_metadata(meta: &AccountView, metadata: &AccountView, mint: &AccountView, authority: &AccountView, payer: &AccountView, system: &AccountView, name: &[u8], symbol: &[u8], uri: &[u8], signer: &[Signer]) -> ProgramResult {
    let mut d = [0u8; META_BUF];
    d[0] = 33;
    let mut off = 1;
    data_v2(&mut d, &mut off, name, symbol, uri);
    d[off] = 1; // is_mutable: the program renames it when a vote passes
    d[off + 1] = 0; // collection_details: None
    off += 2;
    let m = [
        InstructionAccount::writable(metadata.address()),
        InstructionAccount::readonly(mint.address()),
        InstructionAccount::readonly_signer(authority.address()),
        InstructionAccount::writable_signer(payer.address()),
        InstructionAccount::readonly_signer(authority.address()),
        InstructionAccount::readonly(system.address()),
    ];
    invoke_signed(
        &InstructionView { program_id: &METADATA_PROGRAM, accounts: &m, data: &d[..off] },
        &[metadata, mint, authority, payer, authority, system, meta],
        signer,
    )
}

/// Metaplex `UpdateMetadataAccountV2` (15): new name, ticker and URI; authority and mutability unchanged.
pub fn update_metadata(meta: &AccountView, metadata: &AccountView, authority: &AccountView, name: &[u8], symbol: &[u8], uri: &[u8], signer: &[Signer]) -> ProgramResult {
    let mut d = [0u8; META_BUF];
    d[0] = 15;
    d[1] = 1; // Some(DataV2)
    let mut off = 2;
    data_v2(&mut d, &mut off, name, symbol, uri);
    d[off..off + 3].copy_from_slice(&[0, 0, 0]); // new_update_authority None, primary_sale None, is_mutable None
    off += 3;
    let m = [InstructionAccount::writable(metadata.address()), InstructionAccount::readonly_signer(authority.address())];
    invoke_signed(&InstructionView { program_id: &METADATA_PROGRAM, accounts: &m, data: &d[..off] }, &[metadata, authority, meta], signer)
}

pub fn is_token_program(a: &AccountView) -> bool {
    a.address() == &TOKEN_PROGRAM
}
