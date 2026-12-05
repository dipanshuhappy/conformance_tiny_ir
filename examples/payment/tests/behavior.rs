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
/// The same rules run on it in one line, and this smoke test is the wiring.
#[test]
fn a_value_that_arrives_at_runtime_is_checked_by_the_same_rules() {
    use conformance_lang::{eval_schema, ValueCtx};
    let schema = Payment::conformance_schema();

    let arrived = ValueCtx::default()
        .lit("method", "card")
        .lit("card_number", "4111")
        .absent("vpa");
    let report = eval_schema(&schema, &arrived, None);
    assert!(!report.ok());
    assert!(
        report.fails().any(|f| f.field == "card_number"),
        "{:?}",
        report.findings
    );

    let good = ValueCtx::default()
        .lit("method", "card")
        .lit("card_number", "4111111111111111")
        .absent("vpa");
    assert!(eval_schema(&schema, &good, None).ok());
}
