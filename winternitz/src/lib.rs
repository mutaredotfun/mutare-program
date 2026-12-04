//! Mutare's Winternitz vault: a quantum-resistant lamports vault. Based on Dean Little's Solana Winternitz Vault
//! (MIT), with one fix: a CHECKSUM. Plain Winternitz without it lets anyone who sees a signature forge another for
//! any message whose digest digits are all smaller (each chain can be hashed further), which a GPU can search for.
//!
//! Scheme (WOTS, w = 256): message digest = keccak256(message)[..28] -> 28 digits, then a 2-digit checksum
//! sum(255 - d) (big-endian) -> 30 chains. Chain hash = keccak256(x)[..28] (224 bits). Private key: 30 random 28-byte
//! values; public key: each hashed 256 times; signature chain i = H^(256 - digit_i)(sk_i), so a verifier hashes it
//! digit_i more times to reach the public key. Lowering any digit raises the checksum, which can't be forged.
//! The vault is a program PDA seeded with keccak256(public key, all 30 chains concatenated): spending it once (split
//! or close) reveals the key, so every spend closes the vault and moves the rest to a NEW vault with a new key.
//!
//! Instructions (first byte):
//!   0 open_vault   data: pubkey_hash [32], bump u8           accounts: payer [signer, writable], vault [writable], system
//!   1 split_vault  data: signature [840], amount u64, bump u8 accounts: vault [writable], split [writable], refund [writable]
//!                  signs "mutare-wots/split/v1" || vault || amount || split || refund
//!   2 close_vault  data: signature [840], bump u8             accounts: vault [writable], refund [writable]
//!                  signs "mutare-wots/close/v1" || vault || refund

use pinocchio::{
    cpi::{Seed, Signer},
    error::ProgramError,
    sysvars::{rent::Rent, Sysvar},
    AccountView, Address, ProgramResult,
};

#[cfg(not(feature = "mainnet"))]
pinocchio::address::declare_id!("7ZF73uLen2L4ukXj2AnhTQEJaLKs79EKko5tCrGH7U9j");
#[cfg(feature = "mainnet")]
pinocchio::address::declare_id!("MUTAREJyKTPPXKPvM5fcjc9oH2qnw4r2NPYLuyF7p5H");

pub const HASH_LEN: usize = 28;
pub const DIGEST_DIGITS: usize = 28;
pub const CHAINS: usize = DIGEST_DIGITS + 2;
pub const SIG_LEN: usize = HASH_LEN * CHAINS;
pub const SPLIT_DOMAIN: &[u8] = b"mutare-wots/split/v1";
pub const CLOSE_DOMAIN: &[u8] = b"mutare-wots/close/v1";

#[cfg(all(feature = "bpf-entrypoint", target_os = "solana"))]
mod entrypoint {
    pinocchio::entrypoint!(crate::process_instruction);
}

/// keccak256 of the concatenated parts.
pub fn keccak(parts: &[&[u8]]) -> [u8; 32] {
    let mut out = [0u8; 32];
    #[cfg(target_os = "solana")]
    unsafe {
        pinocchio::syscalls::sol_keccak256(parts.as_ptr() as *const u8, parts.len() as u64, out.as_mut_ptr());
    }
    #[cfg(not(target_os = "solana"))]
    {
        use sha3::{Digest, Keccak256};
        let mut h = Keccak256::new();
        for p in parts {
            h.update(p);
        }
        out.copy_from_slice(&h.finalize());
    }
    out
}

fn step(x: &[u8; HASH_LEN]) -> [u8; HASH_LEN] {
    keccak(&[x])[..HASH_LEN].try_into().unwrap()
}

/// The 30 digits a message is signed with: 28 digest digits, then the checksum (big-endian).
pub fn digits(message: &[u8]) -> [u8; CHAINS] {
    let d = keccak(&[message]);
    let mut out = [0u8; CHAINS];
    out[..DIGEST_DIGITS].copy_from_slice(&d[..DIGEST_DIGITS]);
    let checksum: u16 = d[..DIGEST_DIGITS].iter().map(|&x| 255 - x as u16).sum();
    out[DIGEST_DIGITS] = (checksum >> 8) as u8;
    out[DIGEST_DIGITS + 1] = checksum as u8;
    out
}

/// The public-key hash a signature over `message` leads to (equals the vault's seed when the signature is genuine).
pub fn recover(signature: &[u8], message: &[u8]) -> [u8; 32] {
    let ds = digits(message);
    let mut leaves = [0u8; SIG_LEN];
    for (i, &n) in ds.iter().enumerate() {
        let mut x: [u8; HASH_LEN] = signature[i * HASH_LEN..(i + 1) * HASH_LEN].try_into().unwrap();
        for _ in 0..n {
            x = step(&x);
        }
        leaves[i * HASH_LEN..(i + 1) * HASH_LEN].copy_from_slice(&x);
    }
    keccak(&[&leaves])
}

fn vault_address(hash: &[u8; 32], bump: u8) -> Result<Address, ProgramError> {
    Address::create_program_address(&[hash, &[bump]], &crate::ID).map_err(|_| ProgramError::InvalidSeeds)
}

pub fn process_instruction(program_id: &Address, accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
    if program_id != &crate::ID {
        return Err(ProgramError::IncorrectProgramId);
    }
    let (tag, data) = data.split_first().ok_or(ProgramError::InvalidInstructionData)?;
    match *tag {
        0 => open(accounts, data),
        1 => split(accounts, data),
        2 => close(accounts, data),
        _ => Err(ProgramError::InvalidInstructionData),
    }
}

fn open(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
    let [payer, vault, _system, ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    if data.len() != 33 {
        return Err(ProgramError::InvalidInstructionData);
    }
    let hash: [u8; 32] = data[..32].try_into().unwrap();
    let bump = [data[32]];
    if vault_address(&hash, bump[0])? != *vault.address() {
        return Err(ProgramError::InvalidSeeds);
    }
    let seeds = [Seed::from(&hash[..]), Seed::from(&bump[..])];
    pinocchio_system::instructions::CreateAccount {
        from: payer,
        to: vault,
        lamports: Rent::get()?.try_minimum_balance(0)?,
        space: 0,
        owner: &crate::ID,
    }
    .invoke_signed(&[Signer::from(&seeds)])
}

/// Checks the signature opens `vault` (its PDA seed is the recovered key hash).
fn check(vault: &AccountView, signature: &[u8], message: &[u8], bump: u8) -> ProgramResult {
    let opens = vault_address(&recover(signature, message), bump).map(|a| a == *vault.address()).unwrap_or(false);
    if !vault.owned_by(&crate::ID) || !opens {
        return Err(ProgramError::MissingRequiredSignature);
    }
    Ok(())
}

fn split(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
    let [vault, to, refund, ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    if data.len() != SIG_LEN + 9 {
        return Err(ProgramError::InvalidInstructionData);
    }
    let amount = u64::from_le_bytes(data[SIG_LEN..SIG_LEN + 8].try_into().unwrap());
    let mut message = [0u8; 20 + 32 + 8 + 32 + 32];
    message[..20].copy_from_slice(SPLIT_DOMAIN);
    message[20..52].copy_from_slice(vault.address().as_ref());
    message[52..60].copy_from_slice(&amount.to_le_bytes());
    message[60..92].copy_from_slice(to.address().as_ref());
    message[92..].copy_from_slice(refund.address().as_ref());
    check(vault, &data[..SIG_LEN], &message, data[SIG_LEN + 8])?;
    let held = vault.lamports();
    if amount > held {
        return Err(ProgramError::InsufficientFunds);
    }
    to.set_lamports(to.lamports().checked_add(amount).ok_or(ProgramError::ArithmeticOverflow)?);
    refund.set_lamports(refund.lamports().checked_add(held - amount).ok_or(ProgramError::ArithmeticOverflow)?);
    vault.set_lamports(0);
    vault.close()
}

fn close(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
    let [vault, refund, ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    if data.len() != SIG_LEN + 1 {
        return Err(ProgramError::InvalidInstructionData);
    }
    let mut message = [0u8; 20 + 32 + 32];
    message[..20].copy_from_slice(CLOSE_DOMAIN);
    message[20..52].copy_from_slice(vault.address().as_ref());
    message[52..].copy_from_slice(refund.address().as_ref());
    check(vault, &data[..SIG_LEN], &message, data[SIG_LEN])?;
    refund.set_lamports(refund.lamports().checked_add(vault.lamports()).ok_or(ProgramError::ArithmeticOverflow)?);
    vault.set_lamports(0);
    vault.close()
}
