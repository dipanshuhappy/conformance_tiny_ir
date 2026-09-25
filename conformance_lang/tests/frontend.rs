//! A frontend writes data. The kernel scores the Schema it builds.

use conformance_lang::{
    eval_schema, pred_eq, refine, BuildError, FieldData, InvData, Locator, Predicate, Refines,
    RewriteData, SchemaData, ValueCtx,
};

fn field(name: &str, invariants: Vec<InvData>) -> FieldData {
    FieldData {
        name: name.into(),
        locator: Locator::Path(name.into()),
        invariants,
        wire: None,
    }
}

/// The toy, written as data instead of as a Rust struct.
fn msg_data() -> SchemaData {
    SchemaData {
        name: "Msg".into(),
        width: None,
        fields: vec![
            field(
                "kind",
                vec![InvData::OneOf(vec!["hi".into(), "bye".into()])],
            ),
            field(
                "name",
                vec![InvData::When {
                    pred: pred_eq("kind", "hi"),
                    then: Box::new(InvData::Defined),
                }],
            ),
        ],
        rewrites: vec![],
    }
}

/// Two ascii digits — a consumer's domain rule, not a kernel arm.
fn eci() -> conformance_lang::Refine<str> {
    refine(|s| s.chars().count() == 2 && s.chars().all(|c| c.is_ascii_digit()))
}

fn eci_data() -> SchemaData {
    SchemaData {
        name: "Auth".into(),
        width: None,
        fields: vec![field("eci", vec![InvData::Refine("eci".into())])],
        rewrites: vec![],
    }
}

#[test]
fn data_only_frontend_needs_no_refines() {
    let schema = msg_data().build(&Refines::new()).expect("data builds");

    let illegal = ValueCtx::default().lit("kind", "hi").absent("name");
    let report = eval_schema(&schema, &illegal, None);
    assert!(!report.ok());
    assert!(report.fails().any(|f| f.message.contains("`name`")));

    let legal = ValueCtx::default().lit("kind", "hi").lit("name", "Ada");
    assert!(eval_schema(&schema, &legal, None).ok());
}

#[test]
fn unobserved_stays_undecidable_through_a_built_schema() {
    let schema = msg_data().build(&Refines::new()).unwrap();
    let only_kind = ValueCtx::default().lit("kind", "hi");
    let report = eval_schema(&schema, &only_kind, None);
    assert!(!report.fails().any(|f| f.message.contains("`name`")));
}

#[test]
fn named_refine_resolves_and_fails_on_known_illegal() {
    let refines = Refines::new().with("eci", eci());
    let schema = eci_data().build(&refines).expect("name resolves");

    let report = eval_schema(&schema, &ValueCtx::default().lit("eci", "7"), None);
    assert!(!report.ok());
    assert!(report
        .fails()
        .any(|f| f.message.contains("Invariant refine failed") && f.message.contains("`eci`")));

    assert!(eval_schema(&schema, &ValueCtx::default().lit("eci", "05"), None).ok());
}

#[test]
fn unknown_refine_name_is_a_build_error_not_a_green_schema() {
    let err = eci_data()
        .build(&Refines::new())
        .expect_err("an unresolved name must not build");
    match err {
        BuildError::UnknownRefine {
            ref schema,
            ref field,
            ref name,
        } => {
            assert_eq!(
                (schema.as_str(), field.as_str(), name.as_str()),
                ("Auth", "eci", "eci")
            );
        }
        other => panic!("wrong error: {other}"),
    }
}

#[test]
fn unknown_refine_inside_a_rewrite_is_a_build_error_too() {
    let data = SchemaData {
        name: "Auth".into(),
        width: None,
        fields: vec![field("cancel", vec![])],
        rewrites: vec![RewriteData {
            field: "cancel".into(),
            pred: pred_eq("message_version", "2.2"),
            then: InvData::Refine("cancel_code".into()),
        }],
    };
    let err = data
        .build(&Refines::new())
        .expect_err("rewrite must resolve too");
    assert!(matches!(err, BuildError::UnknownRefine { ref field, .. } if field == "cancel"));
}

#[test]
fn unknown_refine_inside_nested_is_a_build_error_too() {
    let data = SchemaData {
        name: "RReq".into(),
        width: None,
        fields: vec![field(
            "report",
            vec![InvData::Nested(SchemaData {
                name: "Report".into(),
                width: None,
                fields: vec![field("code", vec![InvData::Refine("uuid".into())])],
                rewrites: vec![],
            })],
        )],
        rewrites: vec![],
    };
    let err = data
        .build(&Refines::new())
        .expect_err("nested must resolve too");
    assert!(
        matches!(err, BuildError::UnknownRefine { ref schema, ref name, .. }
        if schema == "Report" && name == "uuid")
    );
}

#[test]
fn matches_is_data_and_stays_full_string() {
    let data = SchemaData {
        name: "Auth".into(),
        width: None,
        fields: vec![field("eci", vec![InvData::Matches(r"\d{2}".into())])],
        rewrites: vec![],
    };
    let schema = data
        .build(&Refines::new())
        .expect("a pattern needs no host");

    assert!(eval_schema(&schema, &ValueCtx::default().lit("eci", "05"), None).ok());
    let report = eval_schema(&schema, &ValueCtx::default().lit("eci", "005"), None);
    assert!(!report.ok(), "substring match would pass 005");
}

#[test]
fn bad_pattern_is_a_build_error_never_a_fail() {
    let data = SchemaData {
        name: "Auth".into(),
        width: None,
        fields: vec![field("eci", vec![InvData::Matches("[".into())])],
        rewrites: vec![],
    };
    let err = data
        .build(&Refines::new())
        .expect_err("an invalid pattern must not build");
    assert!(matches!(err, BuildError::BadPattern { ref field, .. } if field == "eci"));
}

#[test]
fn a_predicate_is_already_data() {
    let _: Predicate = pred_eq("kind", "hi");
}

/// `Refine a = a → Score`. A refine may be Undecidable of its own accord —
/// a host-backed refine whose host is out of reach is that case.
#[test]
fn a_refine_that_cannot_decide_is_undecidable_not_fail() {
    use conformance_lang::{refine_score, undecidable, Invariant};

    let reachable = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let seen = reachable.clone();
    let inv: Invariant = refine_score(move |_s| {
        if seen.load(std::sync::atomic::Ordering::SeqCst) {
            conformance_lang::pass()
        } else {
            undecidable("host out of reach")
        }
    })
    .into();

    let schema = conformance_lang::Schema {
        name: "Auth".into(),
        width: None,
        fields: vec![conformance_lang::Field {
            name: "eci".into(),
            locator: Locator::Path("eci".into()),
            invariants: vec![inv],
            wire: None,
        }],
        rewrites: vec![],
    };

    let photo = ValueCtx::default().lit("eci", "7");
    let report = eval_schema(&schema, &photo, None);
    assert!(report.ok(), "an undecidable refine is not a Fail");
    assert!(report
        .findings
        .iter()
        .any(|f| f.kind == conformance_lang::FindingKind::Undecidable
            && f.message.contains("host out of reach")));

    reachable.store(true, std::sync::atomic::Ordering::SeqCst);
    assert!(eval_schema(&schema, &photo, None).ok());
}
