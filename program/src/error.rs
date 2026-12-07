use solana_program_error::ProgramError;

/// Custom error codes (`ProgramError::Custom`). Codes are stable: clients map them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[repr(u32)]
pub enum MutareError {
    #[error("instruction data is malformed")]
    InvalidInstructionData = 6000,
    #[error("an account is not the one this instruction requires")]
    InvalidAccount = 6001,
    #[error("a PDA bump does not derive the expected address")]
    InvalidBump = 6002,
    #[error("name, ticker or metadata URI is empty or too long")]
    InvalidMetadata = 6003,
    #[error("the pool is not this coin's Mutare pool")]
    InvalidPool = 6004,
    #[error("the pool did not receive the coin's supply")]
    PoolUnderfunded = 6005,
    #[error("the coin's pool is already registered")]
    AlreadyRegistered = 6006,
    #[error("the coin has no registered pool yet")]
    NotRegistered = 6007,
    #[error("the coin was renamed too recently")]
    Cooldown = 6008,
    #[error("the round has ended; settle it first")]
    RoundEnded = 6009,
    #[error("the round is still running")]
    RoundRunning = 6010,
    #[error("no round is open")]
    NoRound = 6011,
    #[error("this round already holds the most proposals allowed")]
    TooManyProposals = 6012,
    #[error("only a wallet holding at least 0.1% of the supply (1,000,000 tokens) can propose or vote")]
    NotHolder = 6013,
    #[error("the proposal is not open for votes")]
    ProposalClosed = 6014,
    #[error("the amount must be more than zero")]
    ZeroAmount = 6015,
    #[error("the proposal is not the round's leader")]
    NotLeader = 6016,
    #[error("these tokens can't be returned yet, or the proposal won")]
    NotRefundable = 6017,
    #[error("only the voters of a proposal that won share its reward")]
    NotWinner = 6018,
    #[error("nothing to collect")]
    NothingToDo = 6019,
    #[error("only the launchpad's crank may run a pool move")]
    NotCrank = 6020,
    #[error("that asset is not one a pool can be paired against, or it is the current one")]
    InvalidPoolAsset = 6021,
    #[error("a pool move is in progress")]
    MoveInProgress = 6022,
    #[error("the pool move is not at this step")]
    WrongMoveStage = 6023,
    #[error("the new pool did not take the withdrawn liquidity: its price does not match")]
    BadNewPool = 6024,
    #[error("the price feed is not the asset's verified, recent Pyth price")]
    BadPrice = 6025,
    #[error("the swap pays less than the oracle value of what it takes")]
    UnfairSwap = 6026,
    #[error("the pool was not opened on Mutare's launch terms (start price, range, launch tax, fee mode)")]
    BadLaunchTerms = 6027,
    #[error("only the coin's dev can claim its dev tokens, once")]
    NotDev = 6028,
    #[error("this wallet already voted for another proposal this round")]
    AlreadyVoted = 6029,
    #[error("votes are still being checked against the wallets")]
    Checking = 6030,
    #[error("the proposals given are not all of this round's proposals, in order")]
    MissingProposals = 6031,
    #[error("not a fee direction (dev, buyback and burn, all holders), or it is the current one")]
    InvalidFeeDirection = 6032,
    #[error("directed fees are still waiting to be spent")]
    FeesPending = 6033,
    #[error("more than the directed fees waiting")]
    OverPot = 6034,
    #[error("this wallet already has a proposal in this round")]
    AlreadyProposed = 6035,
    #[error("the coin still owes fees in 4 other assets; claim or spend them first")]
    BooksFull = 6036,
    #[error("only the admin may change the asset list")]
    NotAdmin = 6037,
    #[error("this coin was paired with that asset before: a pool move can only go to a new pair")]
    PairUsedBefore = 6038,
    #[error("the pool's liquidity is not all in the coin's own position")]
    PoolNotCoins = 6039,
    #[error("not every vote was re-checked against its wallet in this slot: recount them in the settle's slot")]
    NotRechecked = 6040,
    #[error("a pool move's withdraw, swap and new pool must be in one transaction")]
    MoveNotAtomic = 6041,
    #[error("this round holds the most votes allowed: a vote now takes the place of one whose wallet holds less")]
    RoundFull = 6042,
}

impl From<MutareError> for ProgramError {
    fn from(e: MutareError) -> Self {
        ProgramError::Custom(e as u32)
    }
}
