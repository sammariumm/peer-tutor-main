#![no_std]

//! # soroban-peer-tutor
//!
//! A peer-tutoring marketplace on Stellar.
//!
//! ## Flow
//!
//! 1. **Post** — a student posts a tutoring request, locking the bounty
//!    amount in escrow.  The post describes the topic, required skill
//!    level, and an expiry timestamp.
//!
//! 2. **Apply** — tutors submit an application with a short proposal.
//!    Any address may apply; the student sees all proposals.
//!
//! 3. **Select** — the student picks one tutor.  The request moves to
//!    `InProgress`.  Other applications are closed.
//!
//! 4. **Mark complete** — the tutor signals that the session is done.
//!
//! 5. **Rate** — the student rates the session 1–5.
//!    - Rating ≥ 3 → payment released to tutor (platform fee deducted).
//!    - Rating < 3 → request enters `Disputed` state.
//!
//! 6. **Arbitration** — admin registers a panel of arbitrators.  Each
//!    panel member votes `Release` (pay tutor) or `Refund` (return to
//!    student).  The first side to reach quorum wins.
//!
//! 7. **Expire / Cancel** — if no tutor is selected before the expiry
//!    timestamp, anyone may call `expire_request` and the student gets
//!    their bounty back.  The student may also cancel before a tutor
//!    is selected.
//!
//! ## Fee Model
//!
//! ```text
//! platform_fee = bounty × fee_bps / 10_000
//! tutor_payout = bounty − platform_fee
//! ```
//!
//! Platform fees are forwarded to `fee_recipient` on every successful
//! payment.  Disputed sessions that resolve in the tutor's favour also
//! apply the fee.

use soroban_sdk::{
    contract, contractimpl, contracttype, symbol_short, token, Address, Env, String, Symbol, Vec,
};

// ─────────────────────────────────────────────
// Constants
// ─────────────────────────────────────────────

const INITIALIZED: Symbol = symbol_short!("INIT");
const BPS_DENOM: i128 = 10_000;

// ─────────────────────────────────────────────
// Composite Keys
// ─────────────────────────────────────────────

/// Key for a single tutor's application to a request.
#[contracttype]
#[derive(Clone)]
pub struct ApplicationKey {
    pub request_id: u64,
    pub tutor: Address,
}

/// Key for a single arbitrator's vote on a dispute.
#[contracttype]
#[derive(Clone)]
pub struct ArbitrationVoteKey {
    pub request_id: u64,
    pub arbitrator: Address,
}

// ─────────────────────────────────────────────
// Storage Keys
// ─────────────────────────────────────────────

#[contracttype]
#[derive(Clone)]
pub enum DataKey {
    /// Global contract configuration.
    Config,
    /// Monotonically-incrementing next request ID.
    NextRequestId,
    /// Full tutoring request record.
    Request(u64),
    /// A tutor's application on a request.
    Application(ApplicationKey),
    /// All tutor addresses that applied to a request.
    RequestApplicants(u64),
    /// All request IDs posted by a student.
    StudentRequests(Address),
    /// All request IDs a tutor applied to.
    TutorApplications(Address),
    /// Whether an address is an arbitrator.
    Arbitrator(Address),
    /// Ordered list of all arbitrator addresses.
    ArbitratorIndex,
    /// Vote cast by an arbitrator on a disputed request.
    ArbitrationVote(ArbitrationVoteKey),
    /// Running release-vote count for a disputed request.
    ReleaseVotes(u64),
    /// Running refund-vote count for a disputed request.
    RefundVotes(u64),
}

// ─────────────────────────────────────────────
// Types
// ─────────────────────────────────────────────

/// Minimum passing rating for automatic payment release (inclusive).
pub const PASS_RATING: u32 = 3;

/// Global contract configuration.
#[contracttype]
#[derive(Clone, Debug)]
pub struct Config {
    pub admin: Address,
    /// Receives platform fees on every successful payout.
    pub fee_recipient: Address,
    /// Platform fee in basis points (e.g. 250 = 2.5%).
    pub fee_bps: u32,
    /// Minimum arbitrators needed to resolve a dispute.
    pub arbitration_quorum: u32,
}

/// Lifecycle state of a tutoring request.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub enum RequestStatus {
    /// Posted; accepting tutor applications.
    Open,
    /// Tutor selected; session underway.
    InProgress,
    /// Tutor marked session complete; awaiting student rating.
    AwaitingRating,
    /// Student rated < 3; arbitration panel deciding.
    Disputed,
    /// Payment released to tutor.
    Settled,
    /// Bounty returned to student (cancel, expire, or arbitration refund).
    Refunded,
}

/// Required skill level for the session.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub enum SkillLevel {
    Beginner,
    Intermediate,
    Advanced,
}

/// A student's tutoring request.
#[contracttype]
#[derive(Clone, Debug)]
pub struct TutoringRequest {
    pub id: u64,
    pub student: Address,
    pub topic: String,
    pub description: String,
    pub skill_level: SkillLevel,
    pub token: Address,
    /// Bounty held in escrow.
    pub bounty: i128,
    /// Unix timestamp after which the request auto-expires (no tutor selected).
    pub expiry: u64,
    pub status: RequestStatus,
    pub created_at: u64,
    /// Set when a tutor is selected.
    pub selected_tutor: Option<Address>,
    /// Student's rating of the session (1–5); 0 = not yet rated.
    pub rating: u32,
    /// Actual amount paid to tutor (set on settlement).
    pub tutor_payout: i128,
}

/// A tutor's application on a specific request.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct TutorApplication {
    pub tutor: Address,
    pub request_id: u64,
    pub proposal: String,
    pub applied_at: u64,
    pub selected: bool,
}

/// Arbitrator's vote direction.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub enum ArbitrationVote {
    /// Release bounty to tutor.
    Release,
    /// Refund bounty to student.
    Refund,
}

// ─────────────────────────────────────────────
// Contract
// ─────────────────────────────────────────────

#[contract]
pub struct PeerTutorContract;

#[contractimpl]
impl PeerTutorContract {
    // ── Initialisation ───────────────────────

    /// Deploy the peer-tutor contract.
    ///
    /// - `fee_bps`              – platform fee in basis points (max 2 000 = 20%)
    /// - `arbitration_quorum`   – votes needed to resolve a dispute (min 1)
    pub fn initialize(
        env: Env,
        admin: Address,
        fee_recipient: Address,
        fee_bps: u32,
        arbitration_quorum: u32,
    ) {
        if env.storage().instance().has(&INITIALIZED) {
            panic!("already initialized");
        }
        assert!(fee_bps <= 2_000, "fee cannot exceed 20%");
        assert!(arbitration_quorum > 0, "arbitration quorum must be at least 1");

        env.storage().instance().set(&INITIALIZED, &true);
        env.storage().instance().set(
            &DataKey::Config,
            &Config { admin, fee_recipient, fee_bps, arbitration_quorum },
        );
        env.storage().instance().set(&DataKey::NextRequestId, &1u64);
        env.storage()
            .instance()
            .set(&DataKey::ArbitratorIndex, &Vec::<Address>::new(&env));
    }

    // ── Admin ────────────────────────────────

    /// Register an arbitrator.  Admin only.
    pub fn add_arbitrator(env: Env, admin: Address, arbitrator: Address) {
        admin.require_auth();
        let config: Config = env.storage().instance().get(&DataKey::Config).unwrap();
        assert!(config.admin == admin, "caller is not the admin");
        assert!(
            !env.storage()
                .persistent()
                .has(&DataKey::Arbitrator(arbitrator.clone())),
            "already an arbitrator"
        );

        env.storage()
            .persistent()
            .set(&DataKey::Arbitrator(arbitrator.clone()), &true);

        let mut index: Vec<Address> = env
            .storage()
            .instance()
            .get(&DataKey::ArbitratorIndex)
            .unwrap_or(Vec::new(&env));
        index.push_back(arbitrator);
        env.storage()
            .instance()
            .set(&DataKey::ArbitratorIndex, &index);
    }

    /// Remove an arbitrator.  Admin only.
    pub fn remove_arbitrator(env: Env, admin: Address, arbitrator: Address) {
        admin.require_auth();
        let config: Config = env.storage().instance().get(&DataKey::Config).unwrap();
        assert!(config.admin == admin, "caller is not the admin");
        assert!(
            env.storage()
                .persistent()
                .has(&DataKey::Arbitrator(arbitrator.clone())),
            "not an arbitrator"
        );

        env.storage()
            .persistent()
            .remove(&DataKey::Arbitrator(arbitrator.clone()));

        let index: Vec<Address> = env
            .storage()
            .instance()
            .get(&DataKey::ArbitratorIndex)
            .unwrap_or(Vec::new(&env));
        let mut new_index: Vec<Address> = Vec::new(&env);
        for i in 0..index.len() {
            let a = index.get(i).unwrap();
            if a != arbitrator {
                new_index.push_back(a);
            }
        }
        env.storage()
            .instance()
            .set(&DataKey::ArbitratorIndex, &new_index);
    }

    /// Update platform fee and fee recipient.  Admin only.
    pub fn set_fee(env: Env, admin: Address, new_fee_bps: u32, new_recipient: Address) {
        admin.require_auth();
        let mut config: Config = env.storage().instance().get(&DataKey::Config).unwrap();
        assert!(config.admin == admin, "caller is not the admin");
        assert!(new_fee_bps <= 2_000, "fee cannot exceed 20%");
        config.fee_bps = new_fee_bps;
        config.fee_recipient = new_recipient;
        env.storage().instance().set(&DataKey::Config, &config);
    }

    /// Update arbitration quorum.  Admin only.
    pub fn set_arbitration_quorum(env: Env, admin: Address, new_quorum: u32) {
        admin.require_auth();
        let mut config: Config = env.storage().instance().get(&DataKey::Config).unwrap();
        assert!(config.admin == admin, "caller is not the admin");
        assert!(new_quorum > 0, "quorum must be at least 1");
        config.arbitration_quorum = new_quorum;
        env.storage().instance().set(&DataKey::Config, &config);
    }

    // ── Student: Post Request ─────────────────

    /// Post a tutoring request and lock the bounty in escrow.
    ///
    /// Returns the request ID.
    pub fn post_request(
        env: Env,
        student: Address,
        topic: String,
        description: String,
        skill_level: SkillLevel,
        token: Address,
        bounty: i128,
        expiry: u64,
    ) -> u64 {
        student.require_auth();

        assert!(bounty > 0, "bounty must be positive");
        assert!(!topic.is_empty(), "topic cannot be empty");
        assert!(
            expiry > env.ledger().timestamp(),
            "expiry must be in the future"
        );

        // Lock bounty in escrow
        token::Client::new(&env, &token).transfer(
            &student,
            &env.current_contract_address(),
            &bounty,
        );

        let id: u64 = env
            .storage()
            .instance()
            .get(&DataKey::NextRequestId)
            .unwrap();
        env.storage()
            .instance()
            .set(&DataKey::NextRequestId, &(id + 1));

        let now = env.ledger().timestamp();
        let request = TutoringRequest {
            id,
            student: student.clone(),
            topic,
            description,
            skill_level,
            token,
            bounty,
            expiry,
            status: RequestStatus::Open,
            created_at: now,
            selected_tutor: None,
            rating: 0,
            tutor_payout: 0,
        };

        env.storage()
            .persistent()
            .set(&DataKey::Request(id), &request);
        env.storage()
            .instance()
            .set(&DataKey::RequestApplicants(id), &Vec::<Address>::new(&env));

        // Update student index
        let mut list: Vec<u64> = env
            .storage()
            .persistent()
            .get(&DataKey::StudentRequests(student.clone()))
            .unwrap_or(Vec::new(&env));
        list.push_back(id);
        env.storage()
            .persistent()
            .set(&DataKey::StudentRequests(student), &list);

        id
    }

    /// Cancel an Open request and return bounty to the student.
    pub fn cancel_request(env: Env, student: Address, request_id: u64) {
        student.require_auth();

        let mut request: TutoringRequest = env
            .storage()
            .persistent()
            .get(&DataKey::Request(request_id))
            .expect("request not found");

        assert!(request.student == student, "not the request owner");
        assert!(
            request.status == RequestStatus::Open,
            "only Open requests can be cancelled"
        );

        request.status = RequestStatus::Refunded;
        env.storage()
            .persistent()
            .set(&DataKey::Request(request_id), &request);

        token::Client::new(&env, &request.token).transfer(
            &env.current_contract_address(),
            &student,
            &request.bounty,
        );
    }

    /// Expire an Open request after its expiry timestamp.
    ///
    /// Permissionless — anyone may trigger.  Bounty returns to student.
    pub fn expire_request(env: Env, request_id: u64) {
        let mut request: TutoringRequest = env
            .storage()
            .persistent()
            .get(&DataKey::Request(request_id))
            .expect("request not found");

        assert!(
            request.status == RequestStatus::Open,
            "only Open requests can be expired"
        );
        assert!(
            env.ledger().timestamp() > request.expiry,
            "request has not expired yet"
        );

        request.status = RequestStatus::Refunded;
        env.storage()
            .persistent()
            .set(&DataKey::Request(request_id), &request);

        token::Client::new(&env, &request.token).transfer(
            &env.current_contract_address(),
            &request.student,
            &request.bounty,
        );
    }

    // ── Tutor: Apply ─────────────────────────

    /// Apply to a tutoring request with a short proposal.
    ///
    /// Any address may apply as long as the request is Open.
    /// A tutor may not apply to their own student's request.
    pub fn apply(
        env: Env,
        tutor: Address,
        request_id: u64,
        proposal: String,
    ) {
        tutor.require_auth();

        let request: TutoringRequest = env
            .storage()
            .persistent()
            .get(&DataKey::Request(request_id))
            .expect("request not found");

        assert!(
            request.status == RequestStatus::Open,
            "request is not open for applications"
        );
        assert!(
            env.ledger().timestamp() <= request.expiry,
            "request has expired"
        );
        assert!(request.student != tutor, "student cannot apply to their own request");
        assert!(!proposal.is_empty(), "proposal cannot be empty");

        let app_key = DataKey::Application(ApplicationKey {
            request_id,
            tutor: tutor.clone(),
        });
        assert!(
            !env.storage().persistent().has(&app_key),
            "already applied to this request"
        );

        let app = TutorApplication {
            tutor: tutor.clone(),
            request_id,
            proposal,
            applied_at: env.ledger().timestamp(),
            selected: false,
        };
        env.storage().persistent().set(&app_key, &app);

        // Register in request applicant index
        let mut applicants: Vec<Address> = env
            .storage()
            .instance()
            .get(&DataKey::RequestApplicants(request_id))
            .unwrap_or(Vec::new(&env));
        applicants.push_back(tutor.clone());
        env.storage()
            .instance()
            .set(&DataKey::RequestApplicants(request_id), &applicants);

        // Register in tutor index
        let mut tutor_list: Vec<u64> = env
            .storage()
            .persistent()
            .get(&DataKey::TutorApplications(tutor.clone()))
            .unwrap_or(Vec::new(&env));
        tutor_list.push_back(request_id);
        env.storage()
            .persistent()
            .set(&DataKey::TutorApplications(tutor), &tutor_list);
    }

    // ── Student: Select Tutor ─────────────────

    /// Select a tutor from the applicants.  Transitions to `InProgress`.
    pub fn select_tutor(env: Env, student: Address, request_id: u64, tutor: Address) {
        student.require_auth();

        let mut request: TutoringRequest = env
            .storage()
            .persistent()
            .get(&DataKey::Request(request_id))
            .expect("request not found");

        assert!(request.student == student, "not the request owner");
        assert!(
            request.status == RequestStatus::Open,
            "request is not open"
        );
        assert!(
            env.ledger().timestamp() <= request.expiry,
            "request has expired"
        );

        let app_key = DataKey::Application(ApplicationKey {
            request_id,
            tutor: tutor.clone(),
        });
        assert!(
            env.storage().persistent().has(&app_key),
            "tutor has not applied to this request"
        );

        // Mark the application as selected
        let mut app: TutorApplication =
            env.storage().persistent().get(&app_key).unwrap();
        app.selected = true;
        env.storage().persistent().set(&app_key, &app);

        request.status = RequestStatus::InProgress;
        request.selected_tutor = Some(tutor);
        env.storage()
            .persistent()
            .set(&DataKey::Request(request_id), &request);
    }

    // ── Tutor: Mark Complete ──────────────────

    /// Signal that the tutoring session is finished.
    ///
    /// Tutor only.  Transitions to `AwaitingRating`.
    pub fn mark_complete(env: Env, tutor: Address, request_id: u64) {
        tutor.require_auth();

        let mut request: TutoringRequest = env
            .storage()
            .persistent()
            .get(&DataKey::Request(request_id))
            .expect("request not found");

        assert!(
            request.status == RequestStatus::InProgress,
            "request is not in progress"
        );
        assert!(
            request.selected_tutor == Some(tutor),
            "caller is not the selected tutor"
        );

        request.status = RequestStatus::AwaitingRating;
        env.storage()
            .persistent()
            .set(&DataKey::Request(request_id), &request);
    }

    // ── Student: Rate Session ─────────────────

    /// Rate the session 1–5.
    ///
    /// - Rating ≥ 3 → payment released; fee forwarded to platform.
    /// - Rating < 3 → request enters `Disputed` for arbitration.
    pub fn rate_session(env: Env, student: Address, request_id: u64, rating: u32) {
        student.require_auth();

        let mut request: TutoringRequest = env
            .storage()
            .persistent()
            .get(&DataKey::Request(request_id))
            .expect("request not found");

        assert!(request.student == student, "not the request owner");
        assert!(
            request.status == RequestStatus::AwaitingRating,
            "request is not awaiting rating"
        );
        assert!(rating >= 1 && rating <= 5, "rating must be between 1 and 5");

        request.rating = rating;

        if rating >= PASS_RATING {
            let config: Config = env.storage().instance().get(&DataKey::Config).unwrap();
            let tutor = request.selected_tutor.clone().unwrap();
            let (tutor_payout, fee) = Self::compute_payout(&config, request.bounty);

            request.status = RequestStatus::Settled;
            request.tutor_payout = tutor_payout;
            env.storage()
                .persistent()
                .set(&DataKey::Request(request_id), &request);

            Self::disburse(&env, &request.token, &tutor, tutor_payout, &config.fee_recipient, fee);
        } else {
            // Enters arbitration
            request.status = RequestStatus::Disputed;
            env.storage()
                .persistent()
                .set(&DataKey::Request(request_id), &request);

            env.storage()
                .instance()
                .set(&DataKey::ReleaseVotes(request_id), &0u32);
            env.storage()
                .instance()
                .set(&DataKey::RefundVotes(request_id), &0u32);
        }
    }

    // ── Arbitration ───────────────────────────

    /// Cast a vote on a disputed session.
    ///
    /// Each arbitrator may vote exactly once.
    /// When `Release` votes reach quorum → pay tutor.
    /// When `Refund` votes reach quorum → return bounty to student.
    pub fn arbitrate(
        env: Env,
        arbitrator: Address,
        request_id: u64,
        vote: ArbitrationVote,
    ) {
        arbitrator.require_auth();

        assert!(
            env.storage()
                .persistent()
                .has(&DataKey::Arbitrator(arbitrator.clone())),
            "caller is not an arbitrator"
        );

        let mut request: TutoringRequest = env
            .storage()
            .persistent()
            .get(&DataKey::Request(request_id))
            .expect("request not found");

        assert!(
            request.status == RequestStatus::Disputed,
            "request is not in dispute"
        );

        let vote_key = DataKey::ArbitrationVote(ArbitrationVoteKey {
            request_id,
            arbitrator: arbitrator.clone(),
        });
        assert!(
            !env.storage().persistent().has(&vote_key),
            "already voted on this dispute"
        );

        env.storage().persistent().set(&vote_key, &vote.clone());

        let config: Config = env.storage().instance().get(&DataKey::Config).unwrap();

        match vote {
            ArbitrationVote::Release => {
                let votes: u32 = env
                    .storage()
                    .instance()
                    .get(&DataKey::ReleaseVotes(request_id))
                    .unwrap_or(0);
                let new_votes = votes + 1;
                env.storage()
                    .instance()
                    .set(&DataKey::ReleaseVotes(request_id), &new_votes);

                if new_votes >= config.arbitration_quorum {
                    let tutor = request.selected_tutor.clone().unwrap();
                    let (tutor_payout, fee) =
                        Self::compute_payout(&config, request.bounty);

                    request.status = RequestStatus::Settled;
                    request.tutor_payout = tutor_payout;
                    env.storage()
                        .persistent()
                        .set(&DataKey::Request(request_id), &request);

                    Self::disburse(
                        &env,
                        &request.token,
                        &tutor,
                        tutor_payout,
                        &config.fee_recipient,
                        fee,
                    );
                }
            }
            ArbitrationVote::Refund => {
                let votes: u32 = env
                    .storage()
                    .instance()
                    .get(&DataKey::RefundVotes(request_id))
                    .unwrap_or(0);
                let new_votes = votes + 1;
                env.storage()
                    .instance()
                    .set(&DataKey::RefundVotes(request_id), &new_votes);

                if new_votes >= config.arbitration_quorum {
                    request.status = RequestStatus::Refunded;
                    env.storage()
                        .persistent()
                        .set(&DataKey::Request(request_id), &request);

                    token::Client::new(&env, &request.token).transfer(
                        &env.current_contract_address(),
                        &request.student,
                        &request.bounty,
                    );
                }
            }
        }
    }

    // ── Queries ───────────────────────────────

    /// Return the global configuration.
    pub fn get_config(env: Env) -> Config {
        env.storage().instance().get(&DataKey::Config).unwrap()
    }

    /// Return a tutoring request record.
    pub fn get_request(env: Env, request_id: u64) -> TutoringRequest {
        env.storage()
            .persistent()
            .get(&DataKey::Request(request_id))
            .expect("request not found")
    }

    /// Return a tutor's application on a request.
    pub fn get_application(env: Env, request_id: u64, tutor: Address) -> TutorApplication {
        env.storage()
            .persistent()
            .get(&DataKey::Application(ApplicationKey { request_id, tutor }))
            .expect("application not found")
    }

    /// Return all tutor addresses that applied to a request.
    pub fn get_applicants(env: Env, request_id: u64) -> Vec<Address> {
        env.storage()
            .instance()
            .get(&DataKey::RequestApplicants(request_id))
            .unwrap_or(Vec::new(&env))
    }

    /// Return all request IDs posted by a student.
    pub fn get_student_requests(env: Env, student: Address) -> Vec<u64> {
        env.storage()
            .persistent()
            .get(&DataKey::StudentRequests(student))
            .unwrap_or(Vec::new(&env))
    }

    /// Return all request IDs a tutor has applied to.
    pub fn get_tutor_applications(env: Env, tutor: Address) -> Vec<u64> {
        env.storage()
            .persistent()
            .get(&DataKey::TutorApplications(tutor))
            .unwrap_or(Vec::new(&env))
    }

    /// Return all registered arbitrators.
    pub fn get_arbitrators(env: Env) -> Vec<Address> {
        env.storage()
            .instance()
            .get(&DataKey::ArbitratorIndex)
            .unwrap_or(Vec::new(&env))
    }

    /// Return whether an address is a registered arbitrator.
    pub fn is_arbitrator(env: Env, addr: Address) -> bool {
        env.storage()
            .persistent()
            .has(&DataKey::Arbitrator(addr))
    }

    /// Return the current release-vote count for a disputed request.
    pub fn get_release_votes(env: Env, request_id: u64) -> u32 {
        env.storage()
            .instance()
            .get(&DataKey::ReleaseVotes(request_id))
            .unwrap_or(0)
    }

    /// Return the current refund-vote count for a disputed request.
    pub fn get_refund_votes(env: Env, request_id: u64) -> u32 {
        env.storage()
            .instance()
            .get(&DataKey::RefundVotes(request_id))
            .unwrap_or(0)
    }

    // ── Internal ──────────────────────────────

    /// Compute tutor payout and platform fee from bounty.
    fn compute_payout(config: &Config, bounty: i128) -> (i128, i128) {
        let fee = bounty * config.fee_bps as i128 / BPS_DENOM;
        let payout = bounty - fee;
        (payout, fee)
    }

    /// Transfer payout to tutor and fee to platform recipient.
    fn disburse(
        env: &Env,
        token: &Address,
        tutor: &Address,
        tutor_payout: i128,
        fee_recipient: &Address,
        fee: i128,
    ) {
        let client = token::Client::new(env, token);
        if tutor_payout > 0 {
            client.transfer(&env.current_contract_address(), tutor, &tutor_payout);
        }
        if fee > 0 {
            client.transfer(&env.current_contract_address(), fee_recipient, &fee);
        }
    }
}

#[cfg(test)]
mod test;
