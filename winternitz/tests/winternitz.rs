//! Runs target/deploy-devnet/mutare_winternitz.so under Mollusk: open a vault, split it with a real Winternitz
//! signature, and refuse forged / altered / replayed signatures - including the no-checksum forgery (raising every
//! signature chain), which the checksum stops.

use mollusk_svm::{program::keyed_account_for_system_program, result::ProgramResult as PR, Mollusk};
use mutare_winternitz::{digits, keccak, CHAINS, HASH_LEN, SIG_LEN, SPLIT_DOMAIN};
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_program_error::ProgramError;
use solana_pubkey::Pubkey;

const SOL: u64 = 1_000_000_000;

fn pid() -> Pubkey {
    Pubkey::new_from_array(*mutare_winternitz::ID.as_array())
}
fn step(x: &[u8]) -> Vec<u8> {
    keccak(&[x])[..HASH_LEN].to_vec()
}
fn chain(x: &[u8], n: usize) -> Vec<u8> {
    (0..n).fold(x.to_vec(), |acc, _| step(&acc))
}

struct Key {
    sk: Vec<Vec<u8>>,
}
impl Key {
    fn new() -> Self {
        Key { sk: (0..CHAINS).map(|_| (0..HASH_LEN).map(|_| rand::random::<u8>()).collect()).collect() }
    }
    fn pubkey_hash(&self) -> [u8; 32] {
        let leaves: Vec<u8> = self.sk.iter().flat_map(|s| chain(s, 256)).collect();
        keccak(&[&leaves])
    }
    fn sign(&self, message: &[u8]) -> Vec<u8> {
        digits(message).iter().zip(&self.sk).flat_map(|(&d, s)| chain(s, 256 - d as usize)).collect()
    }
}

fn split_message(vault: &Pubkey, amount: u64, to: &Pubkey, refund: &Pubkey) -> Vec<u8> {
    [SPLIT_DOMAIN, vault.as_ref(), &amount.to_le_bytes(), to.as_ref(), refund.as_ref()].concat()
}

fn split_ix(vault: Pubkey, bump: u8, sig: &[u8], amount: u64, to: Pubkey, refund: Pubkey) -> Instruction {
    let mut data = vec![1u8];
    data.extend_from_slice(sig);
    data.extend_from_slice(&amount.to_le_bytes());
    data.push(bump);
    Instruction::new_with_bytes(pid(), &data, vec![AccountMeta::new(vault, false), AccountMeta::new(to, false), AccountMeta::new(refund, false)])
}

#[test]
fn open_split_and_refuse_forgeries() {
    let mollusk = Mollusk::new(&pid(), "mutare_winternitz");
    let key = Key::new();
    let hash = key.pubkey_hash();
    let (vault, bump) = Pubkey::find_program_address(&[&hash], &pid());
    let payer = Pubkey::new_unique();

    // open
    let mut data = vec![0u8];
    data.extend_from_slice(&hash);
    data.push(bump);
    let open = Instruction::new_with_bytes(pid(), &data, vec![
        AccountMeta::new(payer, true), AccountMeta::new(vault, false), AccountMeta::new_readonly(keyed_account_for_system_program().0, false)]);
    let r = mollusk.process_instruction(&open, &[
        (payer, Account::new(10 * SOL, 0, &solana_sdk_ids::system_program::id())), (vault, Account::default()), keyed_account_for_system_program()]);
    assert_eq!(r.program_result, PR::Success, "open");
    let mut vault_acc = r.resulting_accounts[1].1.clone();
    vault_acc.lamports += 5 * SOL; // the owner deposits

    let (to, refund) = (Pubkey::new_unique(), Pubkey::new_unique());
    let accounts = |v: &Account| vec![(vault, v.clone()), (to, Account::default()), (refund, Account::default())];
    let amount = 2 * SOL;
    let sig = key.sign(&split_message(&vault, amount, &to, &refund));
    assert_eq!(sig.len(), SIG_LEN);

    // a different amount / recipient than signed: refused
    let r = mollusk.process_instruction(&split_ix(vault, bump, &sig, 3 * SOL, to, refund), &accounts(&vault_acc));
    assert_eq!(r.program_result, PR::Failure(ProgramError::MissingRequiredSignature), "altered amount");
    let other = Pubkey::new_unique();
    let r = mollusk.process_instruction(&split_ix(vault, bump, &sig, amount, other, refund), &[(vault, vault_acc.clone()), (other, Account::default()), (refund, Account::default())]);
    assert_eq!(r.program_result, PR::Failure(ProgramError::MissingRequiredSignature), "altered recipient");

    // the classic no-checksum forgery: hash every chain one step further (lowers each digit by one). Without the
    // checksum this verifies for a message whose digits are all one lower; with it, the checksum chains can't follow.
    let forged: Vec<u8> = sig.chunks(HASH_LEN).flat_map(|c| step(c)).collect();
    let r = mollusk.process_instruction(&split_ix(vault, bump, &forged, amount, to, refund), &accounts(&vault_acc));
    assert_eq!(r.program_result, PR::Failure(ProgramError::MissingRequiredSignature), "raised chains");

    // the genuine signature: 2 SOL to `to`, the rest to `refund`, the vault closed
    let r = mollusk.process_instruction(&split_ix(vault, bump, &sig, amount, to, refund), &accounts(&vault_acc));
    assert_eq!(r.program_result, PR::Success, "split");
    println!("split compute units: {}", r.compute_units_consumed);
    assert_eq!(r.resulting_accounts[1].1.lamports, amount);
    assert_eq!(r.resulting_accounts[2].1.lamports, vault_acc.lamports - amount);
    assert_eq!(r.resulting_accounts[0].1.lamports, 0, "the vault is closed after one spend");
}
