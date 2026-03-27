#![cfg(test)]

use super::*;
use soroban_sdk::{
    testutils::{Address as _, Ledger, LedgerInfo},
    token::{Client as TokenClient, StellarAssetClient},
    Address, Env, String,
};

// ─────────────────────────────────────────────
// Constants
// ─────────────────────────────────────────────

const T0: u64 = 1_000_000;
const EXPIRY: u64 = T0 + 86_400; // +1 day

// ─────────────────────────────────────────────
// Helpers
// ─────────────────────────────────────────────

fn set_time(env: &Env, ts: u64) {
    env.ledger().set(LedgerInfo {
        timestamp: ts,
        protocol_version: 22,
        sequence_number: env.ledger().sequence(),
        network_id: Default::default(),
        base_reserve: 10,
        min_temp_entry_ttl: 1000,
        min_persistent_entry_ttl: 1000,
        max_entry_ttl: 6_312_000,
    });
}

struct Ctx {
    env: Env,
    admin: Address,
    fee_recipient: Address,
    token: Address,
    client: PeerTutorContractClient<'static>,
}

fn setup() -> Ctx {
    setup_with_fee(250) // 2.5% default fee
}

fn setup_with_fee(fee_bps: u32) -> Ctx {
    let env = Env::default();
    env.mock_all_auths();
    set_time(&env, T0);

    let token_admin = Address::generate(&env);
    let token = env
        .register_stellar_asset_contract_v2(token_admin.clone())
        .address();

    let admin = Address::generate(&env);
    let fee_recipient = Address::generate(&env);

    let contract_id = env.register(PeerTutorContract, ());
    let client = PeerTutorContractClient::new(&env, &contract_id);
    client.initialize(&admin, &fee_recipient, &fee_bps, &2);

    Ctx { env, admin, fee_recipient, token, client }
}

fn mk(env: &Env, v: &str) -> String {
    String::from_str(env, v)
}

fn mint(env: &Env, token: &Address, to: &Address, amount: i128) {
    StellarAssetClient::new(env, token).mint(to, &amount);
}

fn bal(env: &Env, token: &Address, addr: &Address) -> i128 {
    TokenClient::new(env, token).balance(addr)
}

/// Post a default request (1000 bounty, Intermediate).
fn post_request(ctx: &Ctx, student: &Address) -> u64 {
    mint(&ctx.env, &ctx.token, student, 1_000);
    ctx.client.post_request(
        student,
        &mk(&ctx.env, "Rust Ownership"),
        &mk(&ctx.env, "I need help with lifetimes"),
        &SkillLevel::Intermediate,
        &ctx.token,
        &1_000,
        &EXPIRY,
    )
}

/// Post and run through the full happy path up to AwaitingRating.
/// Returns (request_id, tutor).
fn setup_awaiting_rating(ctx: &Ctx) -> (u64, Address, Address) {
    let student = Address::generate(&ctx.env);
    let tutor = Address::generate(&ctx.env);

    let id = post_request(ctx, &student);
    ctx.client.apply(&tutor, &id, &mk(&ctx.env, "I can help"));
    ctx.client.select_tutor(&student, &id, &tutor);
    ctx.client.mark_complete(&tutor, &id);

    (id, student, tutor)
}

/// Add `n` arbitrators and return their addresses.
fn add_arbitrators(ctx: &Ctx, n: usize) -> Vec<Address> {
    let mut arbs = soroban_sdk::Vec::new(&ctx.env);
    for _ in 0..n {
        let a = Address::generate(&ctx.env);
        ctx.client.add_arbitrator(&ctx.admin, &a);
        arbs.push_back(a);
    }
    arbs
}

// ─────────────────────────────────────────────
// Initialization Tests
// ─────────────────────────────────────────────

#[test]
fn test_initialize_stores_config() {
    let ctx = setup();
    let cfg = ctx.client.get_config();
    assert_eq!(cfg.admin, ctx.admin);
    assert_eq!(cfg.fee_recipient, ctx.fee_recipient);
    assert_eq!(cfg.fee_bps, 250);
    assert_eq!(cfg.arbitration_quorum, 2);
}

#[test]
#[should_panic(expected = "already initialized")]
fn test_double_initialize_panics() {
    let ctx = setup();
    let other = Address::generate(&ctx.env);
    ctx.client.initialize(&other, &other, &0, &1);
}

#[test]
#[should_panic(expected = "fee cannot exceed 20%")]
fn test_initialize_excessive_fee_panics() {
    let env = Env::default();
    env.mock_all_auths();
    set_time(&env, T0);
    let token_admin = Address::generate(&env);
    let token = env.register_stellar_asset_contract_v2(token_admin).address();
    let _ = token;
    let admin = Address::generate(&env);
    let fee_r = Address::generate(&env);
    let contract_id = env.register(PeerTutorContract, ());
    let client = PeerTutorContractClient::new(&env, &contract_id);
    client.initialize(&admin, &fee_r, &2_001, &1);
}

#[test]
#[should_panic(expected = "arbitration quorum must be at least 1")]
fn test_initialize_zero_quorum_panics() {
    let env = Env::default();
    env.mock_all_auths();
    set_time(&env, T0);
    let token_admin = Address::generate(&env);
    let token = env.register_stellar_asset_contract_v2(token_admin).address();
    let _ = token;
    let admin = Address::generate(&env);
    let fee_r = Address::generate(&env);
    let contract_id = env.register(PeerTutorContract, ());
    let client = PeerTutorContractClient::new(&env, &contract_id);
    client.initialize(&admin, &fee_r, &0, &0);
}

// ─────────────────────────────────────────────
// Arbitrator Management Tests
// ─────────────────────────────────────────────

#[test]
fn test_add_arbitrator_registers() {
    let ctx = setup();
    let arb = Address::generate(&ctx.env);
    ctx.client.add_arbitrator(&ctx.admin, &arb);

    assert!(ctx.client.is_arbitrator(&arb));
    assert_eq!(ctx.client.get_arbitrators().len(), 1);
}

#[test]
fn test_remove_arbitrator_deletes() {
    let ctx = setup();
    let arb = Address::generate(&ctx.env);
    ctx.client.add_arbitrator(&ctx.admin, &arb);
    ctx.client.remove_arbitrator(&ctx.admin, &arb);

    assert!(!ctx.client.is_arbitrator(&arb));
    assert_eq!(ctx.client.get_arbitrators().len(), 0);
}

#[test]
#[should_panic(expected = "already an arbitrator")]
fn test_add_duplicate_arbitrator_panics() {
    let ctx = setup();
    let arb = Address::generate(&ctx.env);
    ctx.client.add_arbitrator(&ctx.admin, &arb);
    ctx.client.add_arbitrator(&ctx.admin, &arb);
}

#[test]
#[should_panic(expected = "not an arbitrator")]
fn test_remove_nonexistent_arbitrator_panics() {
    let ctx = setup();
    let arb = Address::generate(&ctx.env);
    ctx.client.remove_arbitrator(&ctx.admin, &arb);
}

#[test]
#[should_panic(expected = "caller is not the admin")]
fn test_non_admin_cannot_add_arbitrator() {
    let ctx = setup();
    let impostor = Address::generate(&ctx.env);
    let arb = Address::generate(&ctx.env);
    ctx.client.add_arbitrator(&impostor, &arb);
}

#[test]
fn test_set_fee_updates_config() {
    let ctx = setup();
    let new_r = Address::generate(&ctx.env);
    ctx.client.set_fee(&ctx.admin, &500, &new_r);
    let cfg = ctx.client.get_config();
    assert_eq!(cfg.fee_bps, 500);
    assert_eq!(cfg.fee_recipient, new_r);
}

#[test]
#[should_panic(expected = "fee cannot exceed 20%")]
fn test_set_fee_above_max_panics() {
    let ctx = setup();
    let r = Address::generate(&ctx.env);
    ctx.client.set_fee(&ctx.admin, &2_001, &r);
}

// ─────────────────────────────────────────────
// Post Request Tests
// ─────────────────────────────────────────────

#[test]
fn test_post_request_stores_record() {
    let ctx = setup();
    let student = Address::generate(&ctx.env);
    let id = post_request(&ctx, &student);

    let req = ctx.client.get_request(&id);
    assert_eq!(req.student, student);
    assert_eq!(req.bounty, 1_000);
    assert_eq!(req.status, RequestStatus::Open);
    assert_eq!(req.rating, 0);
    assert_eq!(req.tutor_payout, 0);
    assert!(req.selected_tutor.is_none());
}

#[test]
fn test_post_request_locks_bounty_in_escrow() {
    let ctx = setup();
    let student = Address::generate(&ctx.env);
    post_request(&ctx, &student);

    assert_eq!(bal(&ctx.env, &ctx.token, &student), 0);
}

#[test]
fn test_request_ids_increment() {
    let ctx = setup();
    let s1 = Address::generate(&ctx.env);
    let s2 = Address::generate(&ctx.env);
    let id1 = post_request(&ctx, &s1);
    let id2 = post_request(&ctx, &s2);
    assert_eq!(id2, id1 + 1);
}

#[test]
fn test_request_appears_in_student_index() {
    let ctx = setup();
    let student = Address::generate(&ctx.env);
    let id = post_request(&ctx, &student);

    let list = ctx.client.get_student_requests(&student);
    assert_eq!(list.len(), 1);
    assert_eq!(list.get(0).unwrap(), id);
}

#[test]
#[should_panic(expected = "bounty must be positive")]
fn test_post_zero_bounty_panics() {
    let ctx = setup();
    let student = Address::generate(&ctx.env);
    ctx.client.post_request(
        &student,
        &mk(&ctx.env, "Topic"),
        &mk(&ctx.env, "desc"),
        &SkillLevel::Beginner,
        &ctx.token,
        &0,
        &EXPIRY,
    );
}

#[test]
#[should_panic(expected = "topic cannot be empty")]
fn test_post_empty_topic_panics() {
    let ctx = setup();
    let student = Address::generate(&ctx.env);
    mint(&ctx.env, &ctx.token, &student, 100);
    ctx.client.post_request(
        &student,
        &mk(&ctx.env, ""),
        &mk(&ctx.env, "desc"),
        &SkillLevel::Beginner,
        &ctx.token,
        &100,
        &EXPIRY,
    );
}

#[test]
#[should_panic(expected = "expiry must be in the future")]
fn test_post_past_expiry_panics() {
    let ctx = setup();
    let student = Address::generate(&ctx.env);
    mint(&ctx.env, &ctx.token, &student, 100);
    ctx.client.post_request(
        &student,
        &mk(&ctx.env, "Topic"),
        &mk(&ctx.env, "desc"),
        &SkillLevel::Beginner,
        &ctx.token,
        &100,
        &(T0 - 1),
    );
}

// ─────────────────────────────────────────────
// Cancel / Expire Tests
// ─────────────────────────────────────────────

#[test]
fn test_cancel_open_request_returns_bounty() {
    let ctx = setup();
    let student = Address::generate(&ctx.env);
    let id = post_request(&ctx, &student);

    ctx.client.cancel_request(&student, &id);

    assert_eq!(ctx.client.get_request(&id).status, RequestStatus::Refunded);
    assert_eq!(bal(&ctx.env, &ctx.token, &student), 1_000);
}

#[test]
#[should_panic(expected = "only Open requests can be cancelled")]
fn test_cancel_inprogress_request_panics() {
    let ctx = setup();
    let student = Address::generate(&ctx.env);
    let tutor = Address::generate(&ctx.env);
    let id = post_request(&ctx, &student);

    ctx.client.apply(&tutor, &id, &mk(&ctx.env, "proposal"));
    ctx.client.select_tutor(&student, &id, &tutor);
    ctx.client.cancel_request(&student, &id);
}

#[test]
fn test_expire_request_after_expiry() {
    let ctx = setup();
    let student = Address::generate(&ctx.env);
    let id = post_request(&ctx, &student);

    set_time(&ctx.env, EXPIRY + 1);
    ctx.client.expire_request(&id);

    assert_eq!(ctx.client.get_request(&id).status, RequestStatus::Refunded);
    assert_eq!(bal(&ctx.env, &ctx.token, &student), 1_000);
}

#[test]
fn test_expire_is_permissionless() {
    let ctx = setup();
    let student = Address::generate(&ctx.env);
    let id = post_request(&ctx, &student);
    let stranger = Address::generate(&ctx.env);

    set_time(&ctx.env, EXPIRY + 1);
    ctx.client.expire_request(&id); // stranger triggers — bounty still goes to student
    let _ = stranger;

    assert_eq!(bal(&ctx.env, &ctx.token, &student), 1_000);
}

#[test]
#[should_panic(expected = "request has not expired yet")]
fn test_expire_before_expiry_panics() {
    let ctx = setup();
    let student = Address::generate(&ctx.env);
    let id = post_request(&ctx, &student);

    set_time(&ctx.env, EXPIRY - 1);
    ctx.client.expire_request(&id);
}

// ─────────────────────────────────────────────
// Application Tests
// ─────────────────────────────────────────────

#[test]
fn test_apply_stores_application() {
    let ctx = setup();
    let student = Address::generate(&ctx.env);
    let tutor = Address::generate(&ctx.env);
    let id = post_request(&ctx, &student);

    ctx.client.apply(&tutor, &id, &mk(&ctx.env, "I specialise in Rust"));

    let app = ctx.client.get_application(&id, &tutor);
    assert_eq!(app.tutor, tutor);
    assert_eq!(app.request_id, id);
    assert!(!app.selected);
}

#[test]
fn test_apply_appears_in_applicant_index() {
    let ctx = setup();
    let student = Address::generate(&ctx.env);
    let tutor = Address::generate(&ctx.env);
    let id = post_request(&ctx, &student);

    ctx.client.apply(&tutor, &id, &mk(&ctx.env, "proposal"));

    let applicants = ctx.client.get_applicants(&id);
    assert_eq!(applicants.len(), 1);
    assert_eq!(applicants.get(0).unwrap(), tutor);
}

#[test]
fn test_apply_appears_in_tutor_index() {
    let ctx = setup();
    let student = Address::generate(&ctx.env);
    let tutor = Address::generate(&ctx.env);
    let id = post_request(&ctx, &student);

    ctx.client.apply(&tutor, &id, &mk(&ctx.env, "proposal"));

    let list = ctx.client.get_tutor_applications(&tutor);
    assert_eq!(list.len(), 1);
    assert_eq!(list.get(0).unwrap(), id);
}

#[test]
fn test_multiple_tutors_can_apply() {
    let ctx = setup();
    let student = Address::generate(&ctx.env);
    let id = post_request(&ctx, &student);

    for _ in 0..3 {
        let tutor = Address::generate(&ctx.env);
        ctx.client.apply(&tutor, &id, &mk(&ctx.env, "proposal"));
    }

    assert_eq!(ctx.client.get_applicants(&id).len(), 3);
}

#[test]
#[should_panic(expected = "already applied to this request")]
fn test_double_apply_panics() {
    let ctx = setup();
    let student = Address::generate(&ctx.env);
    let tutor = Address::generate(&ctx.env);
    let id = post_request(&ctx, &student);

    ctx.client.apply(&tutor, &id, &mk(&ctx.env, "proposal"));
    ctx.client.apply(&tutor, &id, &mk(&ctx.env, "again"));
}

#[test]
#[should_panic(expected = "student cannot apply to their own request")]
fn test_student_cannot_apply_own_request() {
    let ctx = setup();
    let student = Address::generate(&ctx.env);
    let id = post_request(&ctx, &student);
    ctx.client.apply(&student, &id, &mk(&ctx.env, "self-apply"));
}

#[test]
#[should_panic(expected = "proposal cannot be empty")]
fn test_empty_proposal_panics() {
    let ctx = setup();
    let student = Address::generate(&ctx.env);
    let tutor = Address::generate(&ctx.env);
    let id = post_request(&ctx, &student);
    ctx.client.apply(&tutor, &id, &mk(&ctx.env, ""));
}

#[test]
#[should_panic(expected = "request is not open for applications")]
fn test_apply_to_inprogress_request_panics() {
    let ctx = setup();
    let student = Address::generate(&ctx.env);
    let tutor1 = Address::generate(&ctx.env);
    let tutor2 = Address::generate(&ctx.env);
    let id = post_request(&ctx, &student);

    ctx.client.apply(&tutor1, &id, &mk(&ctx.env, "first"));
    ctx.client.select_tutor(&student, &id, &tutor1);
    ctx.client.apply(&tutor2, &id, &mk(&ctx.env, "late"));
}

// ─────────────────────────────────────────────
// Select Tutor Tests
// ─────────────────────────────────────────────

#[test]
fn test_select_tutor_transitions_to_inprogress() {
    let ctx = setup();
    let student = Address::generate(&ctx.env);
    let tutor = Address::generate(&ctx.env);
    let id = post_request(&ctx, &student);

    ctx.client.apply(&tutor, &id, &mk(&ctx.env, "proposal"));
    ctx.client.select_tutor(&student, &id, &tutor);

    let req = ctx.client.get_request(&id);
    assert_eq!(req.status, RequestStatus::InProgress);
    assert_eq!(req.selected_tutor, Some(tutor.clone()));
    assert!(ctx.client.get_application(&id, &tutor).selected);
}

#[test]
#[should_panic(expected = "tutor has not applied to this request")]
fn test_select_unapplied_tutor_panics() {
    let ctx = setup();
    let student = Address::generate(&ctx.env);
    let tutor = Address::generate(&ctx.env);
    let id = post_request(&ctx, &student);

    ctx.client.select_tutor(&student, &id, &tutor); // tutor never applied
}

#[test]
#[should_panic(expected = "not the request owner")]
fn test_non_student_cannot_select_tutor() {
    let ctx = setup();
    let student = Address::generate(&ctx.env);
    let tutor = Address::generate(&ctx.env);
    let impostor = Address::generate(&ctx.env);
    let id = post_request(&ctx, &student);

    ctx.client.apply(&tutor, &id, &mk(&ctx.env, "proposal"));
    ctx.client.select_tutor(&impostor, &id, &tutor);
}

// ─────────────────────────────────────────────
// Mark Complete Tests
// ─────────────────────────────────────────────

#[test]
fn test_mark_complete_transitions_to_awaiting_rating() {
    let ctx = setup();
    let student = Address::generate(&ctx.env);
    let tutor = Address::generate(&ctx.env);
    let id = post_request(&ctx, &student);

    ctx.client.apply(&tutor, &id, &mk(&ctx.env, "proposal"));
    ctx.client.select_tutor(&student, &id, &tutor);
    ctx.client.mark_complete(&tutor, &id);

    assert_eq!(
        ctx.client.get_request(&id).status,
        RequestStatus::AwaitingRating
    );
}

#[test]
#[should_panic(expected = "caller is not the selected tutor")]
fn test_wrong_tutor_cannot_mark_complete() {
    let ctx = setup();
    let student = Address::generate(&ctx.env);
    let tutor = Address::generate(&ctx.env);
    let other_tutor = Address::generate(&ctx.env);
    let id = post_request(&ctx, &student);

    ctx.client.apply(&tutor, &id, &mk(&ctx.env, "proposal"));
    ctx.client.select_tutor(&student, &id, &tutor);
    ctx.client.mark_complete(&other_tutor, &id);
}

#[test]
#[should_panic(expected = "request is not in progress")]
fn test_mark_complete_on_open_request_panics() {
    let ctx = setup();
    let student = Address::generate(&ctx.env);
    let tutor = Address::generate(&ctx.env);
    let id = post_request(&ctx, &student);

    ctx.client.apply(&tutor, &id, &mk(&ctx.env, "proposal"));
    ctx.client.mark_complete(&tutor, &id); // not yet selected
}

// ─────────────────────────────────────────────
// Rating and Payment Tests
// ─────────────────────────────────────────────

#[test]
fn test_rating_3_releases_payment_to_tutor() {
    let ctx = setup_with_fee(0); // 0% fee for clean arithmetic
    let (id, _student, tutor) = setup_awaiting_rating(&ctx);

    ctx.client.rate_session(&_student, &id, &3);

    assert_eq!(ctx.client.get_request(&id).status, RequestStatus::Settled);
    assert_eq!(bal(&ctx.env, &ctx.token, &tutor), 1_000);
}

#[test]
fn test_rating_5_releases_payment_to_tutor() {
    let ctx = setup_with_fee(0);
    let (id, student, tutor) = setup_awaiting_rating(&ctx);

    ctx.client.rate_session(&student, &id, &5);

    assert_eq!(bal(&ctx.env, &ctx.token, &tutor), 1_000);
}

#[test]
fn test_rating_2_enters_dispute() {
    let ctx = setup();
    let (id, student, _tutor) = setup_awaiting_rating(&ctx);

    ctx.client.rate_session(&student, &id, &2);

    assert_eq!(ctx.client.get_request(&id).status, RequestStatus::Disputed);
}

#[test]
fn test_rating_1_enters_dispute() {
    let ctx = setup();
    let (id, student, _tutor) = setup_awaiting_rating(&ctx);
    ctx.client.rate_session(&student, &id, &1);
    assert_eq!(ctx.client.get_request(&id).status, RequestStatus::Disputed);
}

#[test]
fn test_rating_stored_on_record() {
    let ctx = setup_with_fee(0);
    let (id, student, _tutor) = setup_awaiting_rating(&ctx);
    ctx.client.rate_session(&student, &id, &4);
    assert_eq!(ctx.client.get_request(&id).rating, 4);
}

#[test]
fn test_platform_fee_deducted_on_settlement() {
    // fee = 250 bps = 2.5% of 1000 = 25 tokens fee; tutor gets 975
    let ctx = setup_with_fee(250);
    let (id, student, tutor) = setup_awaiting_rating(&ctx);

    ctx.client.rate_session(&student, &id, &5);

    assert_eq!(bal(&ctx.env, &ctx.token, &tutor), 975);
    assert_eq!(bal(&ctx.env, &ctx.token, &ctx.fee_recipient), 25);
    assert_eq!(ctx.client.get_request(&id).tutor_payout, 975);
}

#[test]
fn test_zero_fee_no_transfer_to_recipient() {
    let ctx = setup_with_fee(0);
    let (id, student, tutor) = setup_awaiting_rating(&ctx);

    ctx.client.rate_session(&student, &id, &5);

    assert_eq!(bal(&ctx.env, &ctx.token, &tutor), 1_000);
    assert_eq!(bal(&ctx.env, &ctx.token, &ctx.fee_recipient), 0);
}

#[test]
#[should_panic(expected = "rating must be between 1 and 5")]
fn test_rate_zero_panics() {
    let ctx = setup();
    let (id, student, _) = setup_awaiting_rating(&ctx);
    ctx.client.rate_session(&student, &id, &0);
}

#[test]
#[should_panic(expected = "rating must be between 1 and 5")]
fn test_rate_six_panics() {
    let ctx = setup();
    let (id, student, _) = setup_awaiting_rating(&ctx);
    ctx.client.rate_session(&student, &id, &6);
}

#[test]
#[should_panic(expected = "request is not awaiting rating")]
fn test_rate_inprogress_request_panics() {
    let ctx = setup();
    let student = Address::generate(&ctx.env);
    let tutor = Address::generate(&ctx.env);
    let id = post_request(&ctx, &student);

    ctx.client.apply(&tutor, &id, &mk(&ctx.env, "proposal"));
    ctx.client.select_tutor(&student, &id, &tutor);
    ctx.client.rate_session(&student, &id, &5); // not yet AwaitingRating
}

#[test]
#[should_panic(expected = "not the request owner")]
fn test_non_student_cannot_rate() {
    let ctx = setup();
    let (id, _student, tutor) = setup_awaiting_rating(&ctx);
    ctx.client.rate_session(&tutor, &id, &5); // tutor tries to self-rate
}

// ─────────────────────────────────────────────
// Arbitration Tests
// ─────────────────────────────────────────────

#[test]
fn test_release_quorum_pays_tutor() {
    let ctx = setup_with_fee(0);
    let arbs = add_arbitrators(&ctx, 2);
    let (id, student, tutor) = setup_awaiting_rating(&ctx);

    ctx.client.rate_session(&student, &id, &1); // dispute

    ctx.client.arbitrate(&arbs.get(0).unwrap(), &id, &ArbitrationVote::Release);
    ctx.client.arbitrate(&arbs.get(1).unwrap(), &id, &ArbitrationVote::Release);

    assert_eq!(ctx.client.get_request(&id).status, RequestStatus::Settled);
    assert_eq!(bal(&ctx.env, &ctx.token, &tutor), 1_000);
}

#[test]
fn test_refund_quorum_returns_bounty_to_student() {
    let ctx = setup_with_fee(0);
    let arbs = add_arbitrators(&ctx, 2);
    let (id, student, _tutor) = setup_awaiting_rating(&ctx);

    ctx.client.rate_session(&student, &id, &1); // dispute

    ctx.client.arbitrate(&arbs.get(0).unwrap(), &id, &ArbitrationVote::Refund);
    ctx.client.arbitrate(&arbs.get(1).unwrap(), &id, &ArbitrationVote::Refund);

    assert_eq!(ctx.client.get_request(&id).status, RequestStatus::Refunded);
    assert_eq!(bal(&ctx.env, &ctx.token, &student), 1_000);
}

#[test]
fn test_arbitration_fee_applied_on_release() {
    let ctx = setup_with_fee(250); // 2.5%
    let arbs = add_arbitrators(&ctx, 2);
    let (id, student, tutor) = setup_awaiting_rating(&ctx);

    ctx.client.rate_session(&student, &id, &2); // dispute

    ctx.client.arbitrate(&arbs.get(0).unwrap(), &id, &ArbitrationVote::Release);
    ctx.client.arbitrate(&arbs.get(1).unwrap(), &id, &ArbitrationVote::Release);

    assert_eq!(bal(&ctx.env, &ctx.token, &tutor), 975);
    assert_eq!(bal(&ctx.env, &ctx.token, &ctx.fee_recipient), 25);
}

#[test]
fn test_partial_arbitration_votes_no_resolution() {
    let ctx = setup();
    let arbs = add_arbitrators(&ctx, 2);
    let (id, student, _tutor) = setup_awaiting_rating(&ctx);

    ctx.client.rate_session(&student, &id, &1); // dispute

    // Only one vote — quorum is 2, no resolution yet
    ctx.client.arbitrate(&arbs.get(0).unwrap(), &id, &ArbitrationVote::Release);

    assert_eq!(ctx.client.get_request(&id).status, RequestStatus::Disputed);
    assert_eq!(ctx.client.get_release_votes(&id), 1);
    assert_eq!(ctx.client.get_refund_votes(&id), 0);
}

#[test]
fn test_split_vote_no_resolution() {
    let ctx = setup();
    let arbs = add_arbitrators(&ctx, 2);
    let (id, student, _tutor) = setup_awaiting_rating(&ctx);
    ctx.client.rate_session(&student, &id, &1);

    // One for, one against — neither side reaches quorum alone
    // Quorum is 2 for both sides
    ctx.client.arbitrate(&arbs.get(0).unwrap(), &id, &ArbitrationVote::Release);
    ctx.client.arbitrate(&arbs.get(1).unwrap(), &id, &ArbitrationVote::Refund);

    // Still disputed — no side has 2 votes
    assert_eq!(ctx.client.get_request(&id).status, RequestStatus::Disputed);
}

#[test]
#[should_panic(expected = "already voted on this dispute")]
fn test_arbitrator_cannot_vote_twice() {
    let ctx = setup();
    let arbs = add_arbitrators(&ctx, 2);
    let (id, student, _tutor) = setup_awaiting_rating(&ctx);
    ctx.client.rate_session(&student, &id, &1);

    let arb = arbs.get(0).unwrap();
    ctx.client.arbitrate(&arb, &id, &ArbitrationVote::Release);
    ctx.client.arbitrate(&arb, &id, &ArbitrationVote::Release);
}

#[test]
#[should_panic(expected = "caller is not an arbitrator")]
fn test_non_arbitrator_cannot_vote() {
    let ctx = setup();
    let (id, student, _tutor) = setup_awaiting_rating(&ctx);
    ctx.client.rate_session(&student, &id, &1);

    let outsider = Address::generate(&ctx.env);
    ctx.client.arbitrate(&outsider, &id, &ArbitrationVote::Release);
}

#[test]
#[should_panic(expected = "request is not in dispute")]
fn test_arbitrate_non_disputed_request_panics() {
    let ctx = setup_with_fee(0);
    let arbs = add_arbitrators(&ctx, 2);
    let (id, student, _tutor) = setup_awaiting_rating(&ctx);

    ctx.client.rate_session(&student, &id, &5); // settled, not disputed

    ctx.client.arbitrate(&arbs.get(0).unwrap(), &id, &ArbitrationVote::Release);
}

#[test]
fn test_vote_counts_tracked_correctly() {
    let ctx = setup();
    add_arbitrators(&ctx, 2);
    let arbs = ctx.client.get_arbitrators();
    let (id, student, _tutor) = setup_awaiting_rating(&ctx);
    ctx.client.rate_session(&student, &id, &2);

    ctx.client.arbitrate(&arbs.get(0).unwrap(), &id, &ArbitrationVote::Refund);

    assert_eq!(ctx.client.get_release_votes(&id), 0);
    assert_eq!(ctx.client.get_refund_votes(&id), 1);
}

// ─────────────────────────────────────────────
// End-to-End Flow Tests
// ─────────────────────────────────────────────

#[test]
fn test_full_happy_path_rating_5() {
    let ctx = setup_with_fee(500); // 5% fee
    let student = Address::generate(&ctx.env);
    let tutor = Address::generate(&ctx.env);

    // 1. Student posts bounty
    let id = post_request(&ctx, &student);
    assert_eq!(ctx.client.get_request(&id).status, RequestStatus::Open);

    // 2. Tutor applies
    ctx.client.apply(&tutor, &id, &mk(&ctx.env, "I can help with Rust lifetimes"));
    assert_eq!(ctx.client.get_applicants(&id).len(), 1);

    // 3. Student selects tutor
    ctx.client.select_tutor(&student, &id, &tutor);
    assert_eq!(ctx.client.get_request(&id).status, RequestStatus::InProgress);

    // 4. Tutor marks complete
    ctx.client.mark_complete(&tutor, &id);
    assert_eq!(ctx.client.get_request(&id).status, RequestStatus::AwaitingRating);

    // 5. Student rates 5 — payment released
    // fee = 1000 × 500 / 10000 = 50; tutor gets 950
    ctx.client.rate_session(&student, &id, &5);

    assert_eq!(ctx.client.get_request(&id).status, RequestStatus::Settled);
    assert_eq!(ctx.client.get_request(&id).rating, 5);
    assert_eq!(bal(&ctx.env, &ctx.token, &tutor), 950);
    assert_eq!(bal(&ctx.env, &ctx.token, &ctx.fee_recipient), 50);
    assert_eq!(bal(&ctx.env, &ctx.token, &student), 0);
}

#[test]
fn test_full_dispute_resolved_for_tutor() {
    let ctx = setup_with_fee(0);
    let arbs = add_arbitrators(&ctx, 2);
    let student = Address::generate(&ctx.env);
    let tutor = Address::generate(&ctx.env);

    let id = post_request(&ctx, &student);
    ctx.client.apply(&tutor, &id, &mk(&ctx.env, "I can help"));
    ctx.client.select_tutor(&student, &id, &tutor);
    ctx.client.mark_complete(&tutor, &id);

    // Bad rating triggers dispute
    ctx.client.rate_session(&student, &id, &2);
    assert_eq!(ctx.client.get_request(&id).status, RequestStatus::Disputed);

    // Arbitrators vote to release
    ctx.client.arbitrate(&arbs.get(0).unwrap(), &id, &ArbitrationVote::Release);
    ctx.client.arbitrate(&arbs.get(1).unwrap(), &id, &ArbitrationVote::Release);

    assert_eq!(ctx.client.get_request(&id).status, RequestStatus::Settled);
    assert_eq!(bal(&ctx.env, &ctx.token, &tutor), 1_000);
    assert_eq!(bal(&ctx.env, &ctx.token, &student), 0);
}

#[test]
fn test_full_dispute_resolved_for_student() {
    let ctx = setup_with_fee(0);
    let arbs = add_arbitrators(&ctx, 2);
    let student = Address::generate(&ctx.env);
    let tutor = Address::generate(&ctx.env);

    let id = post_request(&ctx, &student);
    ctx.client.apply(&tutor, &id, &mk(&ctx.env, "I can help"));
    ctx.client.select_tutor(&student, &id, &tutor);
    ctx.client.mark_complete(&tutor, &id);
    ctx.client.rate_session(&student, &id, &1);

    ctx.client.arbitrate(&arbs.get(0).unwrap(), &id, &ArbitrationVote::Refund);
    ctx.client.arbitrate(&arbs.get(1).unwrap(), &id, &ArbitrationVote::Refund);

    assert_eq!(ctx.client.get_request(&id).status, RequestStatus::Refunded);
    assert_eq!(bal(&ctx.env, &ctx.token, &student), 1_000);
    assert_eq!(bal(&ctx.env, &ctx.token, &tutor), 0);
}

#[test]
fn test_multiple_requests_same_student_different_tutors() {
    let ctx = setup_with_fee(0);
    let student = Address::generate(&ctx.env);

    // Post two separate requests
    mint(&ctx.env, &ctx.token, &student, 2_000);
    let id1 = ctx.client.post_request(
        &student,
        &mk(&ctx.env, "Rust"),
        &mk(&ctx.env, "desc"),
        &SkillLevel::Beginner,
        &ctx.token,
        &1_000,
        &EXPIRY,
    );
    let id2 = ctx.client.post_request(
        &student,
        &mk(&ctx.env, "Soroban"),
        &mk(&ctx.env, "desc"),
        &SkillLevel::Advanced,
        &ctx.token,
        &1_000,
        &EXPIRY,
    );

    let t1 = Address::generate(&ctx.env);
    let t2 = Address::generate(&ctx.env);

    ctx.client.apply(&t1, &id1, &mk(&ctx.env, "p1"));
    ctx.client.apply(&t2, &id2, &mk(&ctx.env, "p2"));
    ctx.client.select_tutor(&student, &id1, &t1);
    ctx.client.select_tutor(&student, &id2, &t2);
    ctx.client.mark_complete(&t1, &id1);
    ctx.client.mark_complete(&t2, &id2);
    ctx.client.rate_session(&student, &id1, &5);
    ctx.client.rate_session(&student, &id2, &4);

    assert_eq!(bal(&ctx.env, &ctx.token, &t1), 1_000);
    assert_eq!(bal(&ctx.env, &ctx.token, &t2), 1_000);
    assert_eq!(ctx.client.get_student_requests(&student).len(), 2);
}
