//! A live value is seen whole. `#[derive(Schema)]` generates
//! `conformance_photo(&self)` — Observe of a value in hand — and
//! `conformance_check(&self)`, the runtime half in one line.

use conformance_lang::{FindingKind, Others, Partial, Slot};
use conformance_macros::Schema;

#[derive(Schema)]
struct Order {
    #[enum_("card", "upi", "cash")]
    method: String,
    #[required_if(method = "card")]
    #[matches("[0-9]{16}")]
    card_number: Option<String>,
    /// A closure refine runs at runtime — the photo hands it a real value.
    #[refine(|s| s.contains('@'))]
    contact: Option<String>,
    #[refine(|n: &f64| *n > 0.0)]
    amount: f64,
    paid: bool,
    tags: Vec<String>,
    /// A type the derive cannot read. It is there — so Unknown, never skipped.
    #[leaf]
    #[allow(dead_code)]
    opened: std::time::Duration,
}

fn order() -> Order {
    Order {
        method: "card".into(),
        card_number: Some("4111111111111111".into()),
        contact: Some("a@b".into()),
        amount: 12.5,
        paid: true,
        tags: vec!["a".into(), "b".into()],
        opened: std::time::Duration::from_secs(1),
    }
}

#[test]
fn a_legal_value_checks_in_one_line() {
    let report = order().conformance_check();
    assert!(report.ok(), "{:?}", report.findings);
    assert!(
        !report.findings.iter().any(|f| f.kind == FindingKind::Undecidable && f.field != "opened"),
        "everything readable is decided: {:?}",
        report.findings
    );
}

#[test]
fn the_photo_is_whole_and_each_field_has_its_kind() {
    let photo = order().conformance_photo();
    assert!(photo.is_whole(), "a live value is in hand: nothing is unobserved");
    assert_eq!(photo.root.fields.get("method"), Some(&Slot::known("card")));
    assert_eq!(photo.root.fields.get("amount"), Some(&Slot::num(12.5)));
    assert_eq!(photo.root.fields.get("paid"), Some(&Slot::bool(true)));
    assert_eq!(
        photo.root.fields.get("tags"),
        Some(&Slot::list(vec![Slot::known("a"), Slot::known("b")]))
    );
    assert_eq!(photo.root.fields.get("opened"), Some(&Slot::unknown()), "there, not readable");
}

#[test]
fn each_rule_fails_on_its_own_illegal_value() {
    let mut o = order();
    o.method = "crypto".into();
    o.card_number = None;
    o.contact = Some("nobody".into());
    o.amount = -1.0;
    let report = o.conformance_check();
    let mut fails: Vec<&str> = report.fails().map(|f| f.field.as_str()).collect();
    fails.sort();
    fails.dedup();
    assert_eq!(fails, ["amount", "contact", "method"], "{:?}", report.findings);

    // and the required-if: a card with no number
    let mut o = order();
    o.card_number = None;
    assert!(o.conformance_check().fails().any(|f| f.field == "card_number"));
}

#[test]
fn an_absent_option_is_absent_not_skipped() {
    let mut o = order();
    o.method = "cash".into();
    o.card_number = None;
    o.contact = None;
    let report = o.conformance_check();
    assert!(report.ok(), "{:?}", report.findings);
    assert_eq!(o.conformance_photo().root.fields.get("card_number"), Some(&Slot::Absent));
}

#[derive(Schema)]
struct Receipt {
    #[enum_("05", "06")]
    code: String,
}

#[derive(Schema)]
struct Doc {
    #[enum_("hi", "bye")]
    kind: String,
    receipt: Receipt,
    maybe: Option<Receipt>,
}

#[test]
fn a_nested_schema_struct_is_photographed_whole() {
    let doc = Doc {
        kind: "hi".into(),
        receipt: Receipt { code: "99".into() },
        maybe: None,
    };
    let photo = doc.conformance_photo();
    assert!(matches!(
        photo.root.fields.get("receipt"),
        Some(Slot::Present(Partial::Object(o))) if o.others == Others::Absent
    ));
    assert_eq!(photo.root.fields.get("maybe"), Some(&Slot::Absent));
    let report = doc.conformance_check();
    let fails: Vec<&str> = report.fails().map(|f| f.field.as_str()).collect();
    assert_eq!(fails, ["receipt.code"], "{:?}", report.findings);

    let ok = Doc {
        kind: "hi".into(),
        receipt: Receipt { code: "05".into() },
        maybe: Some(Receipt { code: "06".into() }),
    };
    assert!(ok.conformance_check().ok());
}

#[derive(Schema)]
struct Checkout {
    #[enum_("card", "upi", "wallet")]
    #[unique]
    methods: Vec<String>,
    #[unique]
    backups: Option<Vec<String>>,
}

#[test]
fn unique_fails_a_known_duplicate_and_nothing_else() {
    let ok = Checkout { methods: vec!["card".into(), "upi".into()], backups: None };
    let report = ok.conformance_check();
    assert!(report.ok(), "a missing optional list is not a duplicate: {:?}", report.findings);

    let dup = Checkout {
        methods: vec!["card".into(), "upi".into(), "card".into()],
        backups: Some(vec!["upi".into(), "upi".into()]),
    };
    let report = dup.conformance_check();
    let mut fails: Vec<&str> = report.fails().map(|f| f.field.as_str()).collect();
    fails.sort();
    assert_eq!(fails, ["backups", "methods"], "{:?}", report.findings);
    assert!(
        report.fails().all(|f| f.message.contains("unique") && f.message.contains("duplicates")),
        "failed for the named reason: {:?}",
        report.findings
    );

    // an item that is there but not read might be the duplicate: undecided, not failed
    let photo = ok
        .conformance_photo()
        .seen("methods", Slot::list(vec![Slot::known("card"), Slot::unknown()]));
    let report = conformance_lang::eval_schema(&Checkout::conformance_schema(), &photo, None);
    assert_eq!(report.fails().count(), 0, "{:?}", report.findings);
    assert!(report.findings.iter().any(|f| f.kind == FindingKind::Undecidable && f.field == "methods"));
}

#[test]
fn integers_are_numbers_too() {
    #[derive(Schema)]
    struct Count {
        n: u32,
        big: i64,
    }
    let photo = Count { n: 3, big: -7 }.conformance_photo();
    assert_eq!(photo.root.fields.get("n"), Some(&Slot::num(3.0)));
    assert_eq!(photo.root.fields.get("big"), Some(&Slot::num(-7.0)));
}
