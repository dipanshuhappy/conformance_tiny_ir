//! What stays after the validity tests are gone: behavior, and the runtime
//! boundary. A schema says what is *legal*; only a test says what is *right*.

use payment_demo::Payment;

#[test]
fn a_card_payment_costs_150_bps() {
    assert_eq!(Payment::card("4111111111111111").fee_bps(), 150);
}

#[test]
fn cash_and_upi_are_free() {
    assert_eq!(Payment::cash().fee_bps(), 0);
    assert_eq!(Payment::upi("someone@upi").fee_bps(), 0);
}

/// The runtime boundary. A value that arrives while the program runs — JSON,
/// a form — did not exist at build time, so no build can have checked it.
/// The same rules run on it: one line for a live value, two for JSON.
#[test]
fn a_value_that_arrives_at_runtime_is_checked_by_the_same_rules() {
    use conformance_lang::{eval_schema, ValueCtx};

    // a live value, one line
    assert!(Payment::cash().conformance_check().ok());

    // a JSON body, as it arrived
    let body = r#"{ "value": { "method": "card", "card_number": "4111" } }"#;
    let arrived = ValueCtx::from_json(body).unwrap();
    let report = eval_schema(&Payment::conformance_schema(), &arrived, None);
    assert!(
        report.fails().any(|f| f.field == "card_number"),
        "{:?}",
        report.findings
    );
}
