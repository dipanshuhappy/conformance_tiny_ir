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
        rest: None,
        defs: Default::default(),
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
        rest: None,
        defs: Default::default(),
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
        rest: None,
        defs: Default::default(),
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
        name: "Doc".into(),
        width: None,
        fields: vec![field(
            "report",
            vec![InvData::Nested(SchemaData {
                name: "Report".into(),
                width: None,
                fields: vec![field("code", vec![InvData::Refine("uuid".into())])],
                rest: None,
                defs: Default::default(),
                rewrites: vec![],
            })],
        )],
        rest: None,
        defs: Default::default(),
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
        rest: None,
        defs: Default::default(),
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
        rest: None,
        defs: Default::default(),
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
        rest: None,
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

// ---- data words

fn built(json: &str) -> Result<conformance_lang::Schema, String> {
    let data: SchemaData = serde_json::from_str(json).map_err(|e| format!("not SchemaData: {e}"))?;
    data.build(&Refines::new()).map_err(|e| e.to_string())
}

fn user(rule: &str) -> String {
    format!(r#"{{"name":"User","fields":[{{"name":"x","locator":{{"path":"x"}},"invariants":[{rule}]}}]}}"#)
}

fn answer(rule: &str, photo: conformance_lang::AbsVal) -> &'static str {
    let schema = built(&user(rule)).unwrap();
    let report = eval_schema(&schema, &ValueCtx::default().seen("x", photo), None);
    if report.fails().next().is_some() {
        "fail"
    } else if report.findings.is_empty() {
        "pass"
    } else {
        "cannot tell"
    }
}

/// Each of these is written as data and needs no host: the frontend builds the
/// refine, as it does for `matches`.
#[test]
fn data_words_are_written_as_json_and_built_here() {
    use conformance_lang::AbsVal as V;
    assert_eq!(answer(r#"{"is":"number"}"#, V::num(5.0)), "pass");
    assert_eq!(answer(r#"{"is":"number"}"#, V::known("5")), "fail");
    assert_eq!(answer(r#"{"is":"integer"}"#, V::num(5.5)), "fail");
    assert_eq!(answer(r#"{"is":"null"}"#, V::Known(conformance_lang::Atom::Null)), "pass");
    assert_eq!(answer(r#"{"in":[5,"a",true,null]}"#, V::bool(true)), "pass");
    assert_eq!(answer(r#"{"in":[5,"a",true,null]}"#, V::known("5")), "fail");
    assert_eq!(answer(r#"{"range":{"ge":18,"lt":100}}"#, V::num(18.0)), "pass");
    assert_eq!(answer(r#"{"range":{"ge":18,"lt":100}}"#, V::num(100.0)), "fail");
    assert_eq!(answer(r#"{"multipleOf":5}"#, V::num(15.0)), "pass");
    assert_eq!(answer(r#"{"length":{"min":2}}"#, V::known("a")), "fail");
    assert_eq!(answer(r#"{"length":{"max":2}}"#, V::known("ab")), "pass");
    assert_eq!(answer(r#"{"each":{"is":"string"}}"#, V::Array(vec![V::known("a"), V::num(1.0)])), "fail");
    assert_eq!(answer(r#"{"any":[{"is":"string"},{"is":"null"}]}"#, V::Known(conformance_lang::Atom::Null)), "pass");
    assert_eq!(answer(r#"{"each":{"is":"string"}}"#, V::Unknown), "cannot tell");
    let price = r#"{"all":[{"item":[0,{"is":"string"}]},{"item":[1,{"is":"number"}]}]}"#;
    assert_eq!(answer(price, V::Array(vec![V::known("INR"), V::num(100.0)])), "pass");
    assert_eq!(answer(price, V::Array(vec![V::num(100.0), V::known("INR")])), "fail");
}

/// `rest` is written on the schema, beside its fields.
#[test]
fn rest_is_written_on_the_schema() {
    let strict = r#"{"name":"User","fields":[{"name":"name","locator":{"path":"name"},"invariants":[{"is":"string"}]}],"rest":["absent"]}"#;
    let schema = built(strict).unwrap();
    let whole = |members: &[(&str, conformance_lang::AbsVal)]| ValueCtx {
        values: members.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
        whole: true,
        ..ValueCtx::default()
    };
    let ada = ("name", conformance_lang::AbsVal::known("Ada"));
    assert!(eval_schema(&schema, &whole(std::slice::from_ref(&ada)), None).findings.is_empty());
    let report = eval_schema(&schema, &whole(&[ada, ("age", conformance_lang::AbsVal::num(5.0))]), None);
    assert_eq!(report.fails().map(|f| f.field.as_str()).collect::<Vec<_>>(), ["age"]);
    // a schema written before `rest` existed still reads: no `rest` is "other names are free"
    assert!(built(&user(r#"{"is":"string"}"#)).unwrap().rest.is_none());
}

/// A rule that cannot mean what it says is refused when the Schema is built —
/// the same class as a bad pattern. It is never built into a rule that guesses.
#[test]
fn a_data_word_that_cannot_be_built_is_a_build_error() {
    for (rule, why) in [
        (r#"{"multipleOf":0.1}"#, "whole"),
        (r#"{"multipleOf":0}"#, "whole"),
        (r#"{"each":{"multipleOf":0.5}}"#, "whole"),
        (r#"{"is":"date"}"#, "not SchemaData"),
        (r#"{"length":{"min":"two"}}"#, "not SchemaData"),
    ] {
        let err = built(&user(rule)).expect_err(rule);
        assert!(err.contains(why), "{rule}: {err}");
    }
}

/// `defs` gives a rule a name; `use` is that rule, by name — also inside itself.
#[test]
fn a_rule_is_named_in_defs_and_used_by_name() {
    let tree = r#"{
      "name": "Doc",
      "defs": { "Tree": [ {"shape":"record"},
                          {"nested": {"name":"Tree","fields":[
                             {"name":"v","locator":{"path":"v"},"invariants":[{"is":"number"}]},
                             {"name":"kids","locator":{"path":"kids"},"invariants":[{"each":{"use":"Tree"}}]} ]}} ] },
      "fields": [ {"name":"x","locator":{"path":"x"},"invariants":[{"use":"Tree"}]} ]
    }"#;
    let schema = built(tree).unwrap();
    let tree_of = |json: &str| -> conformance_lang::AbsVal {
        fn abs(v: serde_json::Value) -> conformance_lang::AbsVal {
            use conformance_lang::AbsVal as V;
            match v {
                serde_json::Value::Number(n) => V::num(n.as_f64().unwrap()),
                serde_json::Value::String(s) => V::known(s),
                serde_json::Value::Array(xs) => V::Array(xs.into_iter().map(abs).collect()),
                serde_json::Value::Object(m) => V::Whole(m.into_iter().map(|(k, v)| (k, abs(v))).collect()),
                other => panic!("not in this test: {other}"),
            }
        }
        abs(serde_json::from_str(json).unwrap())
    };
    let fails = |json: &str| eval_schema(&schema, &ValueCtx::default().seen("x", tree_of(json)), None).fails().count();
    assert_eq!(fails(r#"{"v":1,"kids":[{"v":2,"kids":[]},{"v":3,"kids":[{"v":4,"kids":[]}]}]}"#), 0);
    assert_eq!(fails(r#"{"v":1,"kids":[{"v":2,"kids":[{"v":"x","kids":[]}]}]}"#), 1);

    // a name nobody defined is a build error, like a refine nobody supplied
    let err = built(&user(r#"{"use":"Nope"}"#)).unwrap_err();
    assert!(err.contains("no rule named `Nope`"), "{err}");
}

#[test]
fn one_and_each_from_are_written_as_json() {
    use conformance_lang::AbsVal as V;
    let one = r#"{"one":[{"is":"string"},{"in":["a",5]}]}"#;
    assert_eq!(answer(one, V::known("b")), "pass");
    assert_eq!(answer(one, V::known("a")), "fail");
    assert_eq!(answer(one, V::bool(true)), "fail");
    let eq = r#"{"eqField":"kind"}"#;
    let pair = |x: conformance_lang::AbsVal, k: conformance_lang::AbsVal| {
        let schema = built(&format!(
            r#"{{"name":"User","fields":[{{"name":"x","locator":{{"path":"x"}},"invariants":[{eq}]}},{{"name":"kind","locator":{{"path":"kind"}},"invariants":[]}}]}}"#
        ))
        .unwrap();
        let ctx = ValueCtx::default().seen("x", x).seen("kind", k);
        let report = eval_schema(&schema, &ctx, None);
        if report.fails().next().is_some() { "fail" } else if report.findings.is_empty() { "pass" } else { "cannot tell" }
    };
    assert_eq!(pair(V::known("a"), V::known("a")), "pass");
    assert_eq!(pair(V::known("a"), V::known("b")), "fail");
    assert_eq!(pair(V::known("a"), V::Unknown), "cannot tell");
    let le = r#"{"leField":"kind"}"#;
    let ordered = |x: conformance_lang::AbsVal, k: conformance_lang::AbsVal| {
        let schema = built(&format!(
            r#"{{"name":"User","fields":[{{"name":"x","locator":{{"path":"x"}},"invariants":[{le}]}},{{"name":"kind","locator":{{"path":"kind"}},"invariants":[]}}]}}"#
        ))
        .unwrap();
        let ctx = ValueCtx::default().seen("x", x).seen("kind", k);
        let report = eval_schema(&schema, &ctx, None);
        if report.fails().next().is_some() { "fail" } else if report.findings.is_empty() { "pass" } else { "cannot tell" }
    };
    assert_eq!(ordered(V::num(2.0), V::num(3.0)), "pass");
    assert_eq!(ordered(V::num(4.0), V::num(3.0)), "fail");
    let tail = r#"{"eachFrom":[1,{"is":"number"}]}"#;
    assert_eq!(answer(tail, V::Array(vec![V::known("a"), V::num(1.0)])), "pass");
    assert_eq!(answer(tail, V::Array(vec![V::known("a"), V::known("b")])), "fail");
}

/// One alias, one body. The same body twice is the same rule (harmless); two
/// bodies under one alias is the dropped-invariant hazard, and it is loud —
/// whether the clash is inside one `defs` or across nesting.
#[test]
fn two_bodies_under_one_alias_is_a_loud_error() {
    // Across nesting: inner `defs` re-declares `T` with a different body.
    let clash = r#"{
      "name": "Doc",
      "defs": { "T": [ {"is":"number"} ] },
      "fields": [ {"name":"x","locator":{"path":"x"},"invariants":[
        {"nested": {"name":"Inner",
          "defs": { "T": [ {"is":"string"} ] },
          "fields": [ {"name":"y","locator":{"path":"y"},"invariants":[{"use":"T"}]} ]}} ]} ]
    }"#;
    let err = built(clash).unwrap_err();
    assert!(err.contains("`T`") && err.contains("twice"), "{err}");

    // The same body again is the same rule: no clash.
    let same = r#"{
      "name": "Doc",
      "defs": { "T": [ {"is":"number"} ] },
      "fields": [ {"name":"x","locator":{"path":"x"},"invariants":[
        {"nested": {"name":"Inner",
          "defs": { "T": [ {"is":"number"} ] },
          "fields": [ {"name":"y","locator":{"path":"y"},"invariants":[{"use":"T"}]} ]}} ]} ]
    }"#;
    built(same).expect("same alias, same body: the same rule");

    // Inside one object: JSON would silently keep one of the two bodies.
    // Keeping either is a dropped invariant, so the parse itself is loud.
    let dup = r#"{
      "name": "Doc",
      "defs": { "T": [ {"is":"number"} ], "T": [ {"is":"string"} ] },
      "fields": [ {"name":"x","locator":{"path":"x"},"invariants":[{"use":"T"}]} ]
    }"#;
    assert!(built(dup).is_err(), "duplicate alias in one defs object");
}

/// A schema's true name is the hash of its content: stable across parses,
/// changed by any rule change — so a report can cite the law it ran under.
#[test]
fn a_schema_has_a_content_id() {
    let doc = r#"{
      "name": "Doc",
      "fields": [ {"name":"x","locator":{"path":"x"},"invariants":[{"is":"number"}]} ]
    }"#;
    let a: conformance_lang::SchemaData = serde_json::from_str(doc).unwrap();
    let b: conformance_lang::SchemaData = serde_json::from_str(doc).unwrap();
    assert_eq!(a.content_id(), b.content_id());
    assert!(a.content_id().starts_with("sha256:"), "{}", a.content_id());
    let changed: conformance_lang::SchemaData = serde_json::from_str(
        &doc.replace("number", "string"),
    )
    .unwrap();
    assert_ne!(a.content_id(), changed.content_id());
}
