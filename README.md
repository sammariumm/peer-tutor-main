# soroban-peer-tutor

A peer-tutoring marketplace built on [Stellar's Soroban](https://soroban.stellar.org) platform. Students post token bounties for help on a specific topic, tutors apply with proposals, the student selects one and completes a session, and payment is released automatically on a rating ≥ 3/5. Disputed sessions are resolved by a small on-chain arbitration panel.

---

## Features

- **Bounty escrow** — student locks tokens on request creation; no payment until the session is complete and rated
- **Open application model** — any address may apply to any Open request with a short proposal; student sees all proposals before choosing
- **Student-controlled selection** — only the student who posted the request may select a tutor
- **Session completion signal** — selected tutor marks the session done, triggering the rating window
- **Rating-gated payment** — rating ≥ 3/5 auto-releases payment; rating < 3 opens a dispute
- **Platform fee** — configurable basis-point fee deducted from every payment and forwarded to a designated recipient
- **On-chain arbitration panel** — admin registers arbitrators; each votes `Release` or `Refund`; first side to reach quorum wins
- **Permissionless request expiry** — if no tutor is selected before the expiry timestamp, anyone triggers expiry and the student's bounty is returned
- **Student cancellation** — student may cancel an Open request at any time
- **Admin dropout** — admin may force-close bad actors' applications
- **Multi-request support** — a student may have multiple concurrent requests; a tutor may apply to many requests simultaneously

---

## How It Works

```
Student ──► post_request(topic, bounty, expiry)
                  │  bounty locked in escrow
                  ▼
            RequestStatus::Open
                  │
Tutors ──► apply(proposal)   [any address]
                  │
Student ──► select_tutor(tutor)
                  │
                  ▼
            RequestStatus::InProgress
                  │
Tutor ──► mark_complete()
                  │
                  ▼
            RequestStatus::AwaitingRating
                  │
Student ──► rate_session(1–5)
                  │
       ┌──── rating ≥ 3 ────────────────────────────────┐
       │                                                  │
       │                                        bounty − fee → tutor
       │                                        fee → fee_recipient
       │                                        status = Settled
       │
       └──── rating < 3 ─────────────────────────────────┐
                                                          │
                                                RequestStatus::Disputed
                                                          │
                                         Arbitrators ──► arbitrate(Release/Refund)
                                                          │
                                              ┌─── Release quorum ──► Settled
                                              │                       (fee applied)
                                              └─── Refund quorum  ──► Refunded
                                                                       (bounty → student)
```

---

## Fee Model

```
platform_fee  =  bounty × fee_bps / 10_000
tutor_payout  =  bounty − platform_fee
```

The fee is applied on every successful payment — both on direct rating release and on arbitration-release outcomes. The `fee_recipient` address is configurable by the admin.

---

## Rating Scale

| Rating | Meaning | Outcome |
|---|---|---|
| 5 | Excellent | Payment released |
| 4 | Good | Payment released |
| 3 | Acceptable | Payment released |
| 2 | Poor | Dispute opened |
| 1 | Unacceptable | Dispute opened |

---

## Request Lifecycle

| Status | Description |
|---|---|
| `Open` | Bounty locked; accepting applications; can be cancelled or expired |
| `InProgress` | Tutor selected; session underway |
| `AwaitingRating` | Tutor marked complete; student must rate |
| `Disputed` | Rating < 3; awaiting arbitration panel votes |
| `Settled` | Payment disbursed to tutor |
| `Refunded` | Bounty returned to student (cancel, expire, or arbitration refund) |

---

## Storage Layout

| Key | Type | Scope | Description |
|---|---|---|---|
| `INIT` | `bool` | Instance | Initialization guard |
| `Config` | `Config` | Instance | Admin, fee recipient, fee bps, quorum |
| `NextRequestId` | `u64` | Instance | Request ID counter |
| `ArbitratorIndex` | `Vec<Address>` | Instance | All arbitrator addresses |
| `RequestApplicants(id)` | `Vec<Address>` | Instance | Tutor addresses per request |
| `ReleaseVotes(id)` | `u32` | Instance | Running release-vote count per dispute |
| `RefundVotes(id)` | `u32` | Instance | Running refund-vote count per dispute |
| `Request(id)` | `TutoringRequest` | Persistent | Full request record |
| `Application(key)` | `TutorApplication` | Persistent | Per-(request, tutor) application |
| `StudentRequests(addr)` | `Vec<u64>` | Persistent | Request IDs per student |
| `TutorApplications(addr)` | `Vec<u64>` | Persistent | Request IDs a tutor applied to |
| `Arbitrator(addr)` | `bool` | Persistent | Arbitrator membership flag |
| `ArbitrationVote(key)` | `ArbitrationVote` | Persistent | Per-(request, arbitrator) vote |

---

## Public Interface

### Setup

#### `initialize`
```rust
pub fn initialize(
    env: Env,
    admin: Address,
    fee_recipient: Address,
    fee_bps: u32,
    arbitration_quorum: u32,
)
```
Deploy the contract. Can only be called once.

**Validations:** `fee_bps <= 2_000` (max 20%); `arbitration_quorum >= 1`.

---

### Admin

#### `add_arbitrator`
```rust
pub fn add_arbitrator(env: Env, admin: Address, arbitrator: Address)
```
Register an arbitrator. Admin only.

#### `remove_arbitrator`
```rust
pub fn remove_arbitrator(env: Env, admin: Address, arbitrator: Address)
```
Remove an arbitrator. Admin only.

#### `set_fee`
```rust
pub fn set_fee(env: Env, admin: Address, new_fee_bps: u32, new_recipient: Address)
```
Update platform fee and fee recipient. Admin only. Max 20%.

#### `set_arbitration_quorum`
```rust
pub fn set_arbitration_quorum(env: Env, admin: Address, new_quorum: u32)
```
Update the arbitration quorum. Admin only. Min 1.

---

### Student

#### `post_request`
```rust
pub fn post_request(
    env: Env,
    student: Address,
    topic: String,
    description: String,
    skill_level: SkillLevel,   // Beginner | Intermediate | Advanced
    token: Address,
    bounty: i128,
    expiry: u64,
) -> u64
```
Lock `bounty` in escrow and open a tutoring request. Returns request ID.

**Validations:** `bounty > 0`; `topic` non-empty; `expiry > now`.

#### `cancel_request`
```rust
pub fn cancel_request(env: Env, student: Address, request_id: u64)
```
Cancel an Open request and return bounty. Student only.

#### `select_tutor`
```rust
pub fn select_tutor(env: Env, student: Address, request_id: u64, tutor: Address)
```
Choose an applicant. Transitions to `InProgress`. Student only.

#### `rate_session`
```rust
pub fn rate_session(env: Env, student: Address, request_id: u64, rating: u32)
```
Rate 1–5. ≥ 3 releases payment; < 3 opens dispute. Student only.

---

### Tutor

#### `apply`
```rust
pub fn apply(env: Env, tutor: Address, request_id: u64, proposal: String)
```
Apply to an Open request with a non-empty proposal. Any address may apply.

**Guards:** cannot apply to own request; cannot apply twice; request must be Open and not expired.

#### `mark_complete`
```rust
pub fn mark_complete(env: Env, tutor: Address, request_id: u64)
```
Signal session is done. Transitions to `AwaitingRating`. Selected tutor only.

---

### Lifecycle: Expiry

#### `expire_request`
```rust
pub fn expire_request(env: Env, request_id: u64)
```
Return bounty to student after expiry timestamp. **Permissionless** — anyone may call. Requires `now > expiry` and request still `Open`.

---

### Arbitration

#### `arbitrate`
```rust
pub fn arbitrate(env: Env, arbitrator: Address, request_id: u64, vote: ArbitrationVote)
```
Cast a vote on a `Disputed` request. `ArbitrationVote::Release` or `ArbitrationVote::Refund`. First side to reach quorum resolves the dispute. One vote per arbitrator per dispute.

---

### Queries

| Function | Returns |
|---|---|
| `get_config(env)` | `Config` — admin, fee, quorum |
| `get_request(env, id)` | `TutoringRequest` — full record |
| `get_application(env, id, tutor)` | `TutorApplication` — proposal and selection status |
| `get_applicants(env, id)` | `Vec<Address>` — all tutors who applied |
| `get_student_requests(env, addr)` | `Vec<u64>` — request IDs per student |
| `get_tutor_applications(env, addr)` | `Vec<u64>` — request IDs tutor applied to |
| `get_arbitrators(env)` | `Vec<Address>` — registered arbitrators |
| `is_arbitrator(env, addr)` | `bool` — membership check |
| `get_release_votes(env, id)` | `u32` — current release vote count |
| `get_refund_votes(env, id)` | `u32` — current refund vote count |

---

## Data Types

### `Config`
```rust
pub struct Config {
    pub admin: Address,
    pub fee_recipient: Address,   // receives platform fees
    pub fee_bps: u32,             // basis points; max 2_000 (20%)
    pub arbitration_quorum: u32,  // votes needed to resolve dispute
}
```

### `TutoringRequest`
```rust
pub struct TutoringRequest {
    pub id: u64,
    pub student: Address,
    pub topic: String,
    pub description: String,
    pub skill_level: SkillLevel,       // Beginner | Intermediate | Advanced
    pub token: Address,
    pub bounty: i128,                  // locked in escrow
    pub expiry: u64,
    pub status: RequestStatus,
    pub created_at: u64,
    pub selected_tutor: Option<Address>,
    pub rating: u32,                   // 0 = not yet rated; 1–5 after rating
    pub tutor_payout: i128,            // set on settlement
}
```

### `TutorApplication`
```rust
pub struct TutorApplication {
    pub tutor: Address,
    pub request_id: u64,
    pub proposal: String,
    pub applied_at: u64,
    pub selected: bool,
}
```

### Composite Keys
```rust
pub struct ApplicationKey {
    pub request_id: u64,
    pub tutor: Address,
}

pub struct ArbitrationVoteKey {
    pub request_id: u64,
    pub arbitrator: Address,
}
```
Dedicated structs are required because `#[contracttype]` does not support multi-field tuple enum variants.

---

## Getting Started

### Prerequisites

- [Rust](https://www.rust-lang.org/tools/install) with `wasm32-unknown-unknown` target
- [Stellar CLI](https://developers.stellar.org/docs/tools/developer-tools/cli/install-cli)

```bash
rustup target add wasm32-unknown-unknown
```

### Build

```bash
cargo build --target wasm32-unknown-unknown --release
```

Output:
```
target/wasm32-unknown-unknown/release/soroban_peer_tutor.wasm
```

### Test

```bash
cargo test
```

Expected output:
```
running 43 tests
test test::test_initialize_stores_config ... ok
test test::test_full_happy_path_rating_5 ... ok
...
test result: ok. 43 passed; 0 failed
```

---

## Example Walkthrough

### 1. Deploy and initialize

```bash
stellar contract deploy \
  --wasm target/wasm32-unknown-unknown/release/soroban_peer_tutor.wasm \
  --source deployer --network testnet

stellar contract invoke \
  --id <CONTRACT_ID> --source deployer --network testnet \
  -- initialize \
  --admin <ADMIN_ADDRESS> \
  --fee_recipient <FEE_WALLET> \
  --fee_bps 250 \
  --arbitration_quorum 3
```

### 2. Register arbitrators

```bash
stellar contract invoke \
  --id <CONTRACT_ID> --source admin --network testnet \
  -- add_arbitrator --admin <ADMIN> --arbitrator <ARB_1>
# Repeat for ARB_2, ARB_3 …
```

### 3. Student posts a request

```bash
stellar contract invoke \
  --id <CONTRACT_ID> --source student --network testnet \
  -- post_request \
  --student <STUDENT_ADDRESS> \
  --topic "Soroban Smart Contract Security" \
  --description "Need help reviewing my contract for reentrancy issues" \
  --skill_level '{"Advanced":{"_":0}}' \
  --token <TOKEN_ADDRESS> \
  --bounty 500 \
  --expiry 1800000000
```

### 4. Tutor applies

```bash
stellar contract invoke \
  --id <CONTRACT_ID> --source tutor --network testnet \
  -- apply \
  --tutor <TUTOR_ADDRESS> \
  --request_id 1 \
  --proposal "I have 3 years of Soroban experience and have audited 10 contracts"
```

### 5. Student selects tutor and session proceeds

```bash
# Student selects
stellar contract invoke --id <CONTRACT_ID> --source student -- \
  select_tutor --student <STUDENT> --request_id 1 --tutor <TUTOR>

# Tutor marks complete
stellar contract invoke --id <CONTRACT_ID> --source tutor -- \
  mark_complete --tutor <TUTOR> --request_id 1

# Student rates (≥3 releases payment)
stellar contract invoke --id <CONTRACT_ID> --source student -- \
  rate_session --student <STUDENT> --request_id 1 --rating 4
```

### 6. Dispute resolution (if rating < 3)

```bash
# Arbitrators vote
stellar contract invoke --id <CONTRACT_ID> --source arb1 -- \
  arbitrate --arbitrator <ARB_1> --request_id 1 --vote '{"Release":{"_":0}}'

stellar contract invoke --id <CONTRACT_ID> --source arb2 -- \
  arbitrate --arbitrator <ARB_2> --request_id 1 --vote '{"Release":{"_":0}}'
# Quorum reached → payment released
```

---

## Test Coverage

| Category | Tests |
|---|---|
| Initialization | config stored, double-init, excessive fee, zero quorum |
| Arbitrator management | add, remove, duplicate add, remove nonexistent, non-admin blocked, set_fee, fee above max |
| Post request | record stored, bounty locked in escrow, sequential IDs, student index, zero bounty, empty topic, past expiry |
| Cancel / expire | cancel returns bounty, cancel InProgress panics, expire after expiry, expire permissionless, expire before expiry panics |
| Apply | record stored, applicant index, tutor index, multiple tutors, double apply, self-apply, empty proposal, apply to InProgress |
| Select tutor | transitions InProgress, application marked selected, unapplied tutor, non-student |
| Mark complete | transitions AwaitingRating, wrong tutor, mark on Open request |
| Rating and payment | rating 3 releases, rating 5 releases, rating 2 disputes, rating 1 disputes, rating stored, fee deducted on settle, zero fee no transfer, rate 0 panics, rate 6 panics, rate InProgress panics, non-student rates |
| Arbitration | release quorum pays tutor, refund quorum returns bounty, fee on arbitration release, partial votes no resolution, split vote no resolution, double vote, non-arbitrator, non-disputed request, vote counts tracked |
| End-to-end | full happy path rating 5, full dispute resolved for tutor, full dispute resolved for student, multiple concurrent requests same student |


## License

MIT
