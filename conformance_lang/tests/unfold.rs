use conformance_lang::{
    defined, eval_rewrite, eval_schema, eval_unfold, eval_unfold_named, msg_toy_schema, nested,
    one_of, or_absent, pred_eq, pred_in, pred_not, rewrite, unfold, when, Fact, Field,
    FindingKind, Locator, Predicate, Schema, Slot, ValueCtx,
};

fn reporting_schema() -> Schema {
    Schema {
        name: "R".into(),
        width: None,
        fields: vec![
            Field {
                name: "version".into(),
                locator: Locator::Path("version".into()),
                invariants: vec![],
                wire: None,
            },
            Field {
                name: "cancel".into(),
                locator: Locator::Path("cancel".into()),
                invariants: vec![],
                wire: None,
            },
            Field {
                name: "report".into(),
                locator: Locator::Path("report".into()),
                invariants: vec![when(
                    Predicate::And(vec![
                        pred_eq("version", "2.3.1"),
                        pred_in("cancel", &["09", "10"]),
                    ]),
                    defined(),
                )],
                wire: None,
            },
        ],
        rest: None,
        rewrites: vec![],
    }
}

/// A test that names several values splits the path: one path per value, and
/// every photo holds one value — never "one of these". The hi path is the
/// illegal one, and it is found as itself.
#[test]
fn a_test_with_several_values_is_one_path_per_value() {
    let by_or = r#"
        fn f(mut m: Msg) -> Msg {
            if m.kind == "hi" || m.kind == "bye" {
                m.name = None;
                return m;
            }
            m
        }
    "#;
    let by_match = r#"
        fn f(mut m: Msg) -> Msg {
            match m.kind.as_str() {
                "hi" | "bye" => { m.name = None; }
                _ => {}
            }
            m
        }
    "#;
    for src in [by_or, by_match] {
        let obs = unfold(&msg_toy_schema(), src).unwrap();
        let kinds: Vec<_> = obs
            .iter()
            .filter(|o| o.ctx.root.fields.get("name") == Some(&Slot::Absent))
            .map(|o| o.ctx.root.fields.get("kind").cloned())
            .collect();
        assert!(kinds.contains(&Some(Slot::known("hi"))), "a hi path: {kinds:?}");
        assert!(kinds.contains(&Some(Slot::known("bye"))), "a bye path: {kinds:?}");
        assert_eq!(kinds.len(), 2, "one path per value, no packed photo: {kinds:?}");

        let report = eval_unfold(&msg_toy_schema(), src).unwrap();
        let fails: Vec<_> = report.fails().collect();
        assert_eq!(fails.len(), 1, "only the hi path is illegal: {:?}", report.findings);
        assert_eq!(fails[0].field, "name");
        assert!(fails[0].message.contains("defined"), "{}", fails[0].message);
    }
}

#[test]
fn hi_arm_name_none_fails() {
    let src = r#"
        fn for_kind(mut m: Msg) -> Msg {
            if m.kind == "hi" {
                m.name = None;
                return m;
            }
            m
        }
    "#;
    let report = eval_unfold(&msg_toy_schema(), src).unwrap();
    assert!(
        report.fails().any(|f| f.field == "name"),
        "{:?}",
        report.findings
    );
}

#[test]
fn return_m_on_hi_is_undecidable_not_fail() {
    let src = r#"
        fn for_kind(mut m: Msg) -> Msg {
            if m.kind == "hi" {
                return m;
            }
            m
        }
    "#;
    let report = eval_unfold(&msg_toy_schema(), src).unwrap();
    assert!(report.ok(), "no Fail: {:?}", report.findings);
    assert!(
        report
            .findings
            .iter()
            .any(|f| f.kind == FindingKind::Undecidable),
        "{:?}",
        report.findings
    );
}

#[test]
fn else_do_m_name_none_passes() {
    let src = r#"
        fn for_kind(mut m: Msg) -> Msg {
            if m.kind == "hi" {
                m.name = Some("Ada".into());
                return m;
            }
            do_m(m)
        }
        fn do_m(mut m: Msg) -> Msg {
            m.name = None;
            m
        }
    "#;
    let schema = msg_toy_schema();
    let obs = unfold(&schema, src).unwrap();
    let else_arm = obs
        .iter()
        .find(|o| o.label.contains("else"))
        .expect("else path");
    assert_eq!(else_arm.ctx.root.fields.get("name"), Some(&Slot::Absent));
    assert!(else_arm
        .ctx
        .excluded("kind")
        .map(|s| s.contains("hi"))
        .unwrap_or(false));

    let report = eval_unfold(&schema, src).unwrap();
    assert!(
        report.ok(),
        "else of hi + name None must Pass: {:?}",
        report.findings
    );
}

#[test]
fn follow_do_m_that_writes_hi_and_none_fails() {
    let src = r#"
        fn for_kind(mut m: Msg) -> Msg {
            if m.kind == "hi" {
                m.name = Some("Ada".into());
                return m;
            }
            do_m(m)
        }
        fn do_m(mut m: Msg) -> Msg {
            m.kind = "hi".into();
            m.name = None;
            m
        }
    "#;
    let schema = msg_toy_schema();
    let obs = unfold(&schema, src).unwrap();
    let else_arm = obs
        .iter()
        .find(|o| o.label.contains("else"))
        .expect("else path");
    assert_eq!(
        else_arm.ctx.root.fields.get("kind"),
        Some(&Slot::known("hi"))
    );
    assert_eq!(else_arm.ctx.root.fields.get("name"), Some(&Slot::Absent));
    let report = eval_schema(&schema, &else_arm.ctx, Some(&else_arm.label));
    assert!(
        report.fails().any(|f| f.field == "name"),
        "{:?}",
        report.findings
    );
}

#[test]
fn impl_self_rewrite() {
    let src = r#"
        impl Msg {
            fn for_kind(mut self) -> Self {
                if self.kind == "hi" {
                    self.name = None;
                    return self;
                }
                self
            }
        }
    "#;
    let report = eval_unfold(&msg_toy_schema(), src).unwrap();
    assert!(
        report.fails().any(|f| f.field == "name"),
        "{:?}",
        report.findings
    );
}

#[test]
fn matches_else_excludes() {
    let src = r#"
        fn for_kind(mut m: Msg) -> Msg {
            if matches!(m.kind.as_deref(), Some("hi") | Some("bye")) {
                m.name = Some("Ada".into());
                return m;
            }
            m
        }
    "#;
    let obs = unfold(&msg_toy_schema(), src).unwrap();
    let else_arm = obs.iter().find(|o| o.label.contains("else")).expect("else");
    assert!(else_arm.ctx.excluded("kind").unwrap().contains("hi"));
    assert!(else_arm.ctx.excluded("kind").unwrap().contains("bye"));
}

#[test]
fn eval_unfold_named_skips_other_fns() {
    let src = r#"
        fn for_kind(mut m: Msg) -> Msg {
            if m.kind == "hi" {
                m.name = Some("Ada".into());
                return m;
            }
            m
        }
        fn poison(mut m: Msg) -> Msg {
            m.kind = "hi".into();
            m.name = None;
            m
        }
    "#;
    let schema = msg_toy_schema();
    assert!(eval_unfold_named(&schema, src, "for_kind").unwrap().ok());
    assert!(!eval_unfold_named(&schema, src, "poison").unwrap().ok());
}

#[test]
fn except_mutes_site_not_follow() {
    let src = r#"
        #[except("poison is only reached from the else of hi")]
        fn poison(mut m: Msg) -> Msg {
            m.kind = "hi".into();
            m.name = None;
            m
        }
        fn ok(mut m: Msg) -> Msg {
            m.kind = "bye".into();
            m
        }
    "#;
    let schema = msg_toy_schema();
    let report = eval_unfold(&schema, src).unwrap();
    assert!(report.ok(), "{:?}", report.findings);
    assert_eq!(report.skipped.len(), 1);
    assert_eq!(report.skipped[0].site, "poison");
    assert!(report.skipped[0].reason.contains("else of hi"));

    let src2 = r#"
        #[except("not a site")]
        fn poison(mut m: Msg) -> Msg {
            m.kind = "hi".into();
            m.name = None;
            m
        }
        fn for_kind(mut m: Msg) -> Msg {
            if m.kind == "hi" {
                m.name = Some("Ada".into());
                return m;
            }
            poison(m)
        }
    "#;
    let report = eval_unfold(&schema, src2).unwrap();
    assert!(
        report.fails().any(|f| f.field == "name"),
        "follow still Fails: {:?}",
        report.findings
    );
    assert!(report.skipped.iter().any(|s| s.site == "poison"));
}

#[test]
fn eval_crate_walks_src() {
    use conformance_lang::eval_crate;
    let report = eval_crate(&msg_toy_schema(), env!("CARGO_MANIFEST_DIR")).unwrap();
    assert!(report.ok(), "{:?}", report.findings);
}

#[test]
fn from_new_format_lits_are_known() {
    let schema = msg_toy_schema();
    for src in [
        r#"fn f(mut m: Msg) -> Msg { m.kind = String::from("nope"); m }"#,
        r#"fn f(mut m: Msg) -> Msg { m.kind = String::new(); m }"#,
        r#"fn f(mut m: Msg) -> Msg { m.kind = format!("nope"); m }"#,
        r#"fn f(mut m: Msg) -> Msg { m.kind = format!("{}", "nope"); m }"#,
    ] {
        let report = eval_unfold(&schema, src).unwrap();
        assert!(
            report.fails().any(|f| f.field == "kind"),
            "expected oneOf Fail for {src}: {:?}",
            report.findings
        );
    }
}

#[test]
fn and_if_then_absent_fails() {
    let src = r#"
        fn f(mut r: R) -> R {
            if r.version == "2.3.1" && matches!(r.cancel.as_deref(), Some("09") | Some("10")) {
                r.report = None;
                return r;
            }
            r
        }
    "#;
    let report = eval_unfold(&reporting_schema(), src).unwrap();
    assert!(
        report.fails().any(|f| f.field == "report"),
        "&& then-arm must carry both conjuncts: {:?}",
        report.findings
    );
}

#[test]
fn nested_if_then_absent_fails() {
    let src = r#"
        fn f(mut r: R) -> R {
            if r.version == "2.3.1" {
                if matches!(r.cancel.as_deref(), Some("09") | Some("10")) {
                    r.report = None;
                    return r;
                }
            }
            r
        }
    "#;
    let report = eval_unfold(&reporting_schema(), src).unwrap();
    assert!(
        report.fails().any(|f| f.field == "report"),
        "nested if must accumulate: {:?}",
        report.findings
    );
}

#[test]
fn format_with_unknown_arg_stays_undecidable() {
    let src = r#"
        fn f(mut m: Msg) -> Msg {
            m.kind = format!("{}", x);
            m
        }
    "#;
    let report = eval_unfold(&msg_toy_schema(), src).unwrap();
    assert!(report.ok(), "Unknown ≠ Fail: {:?}", report.findings);
    assert!(
        report
            .findings
            .iter()
            .any(|f| f.kind == FindingKind::Undecidable && f.field == "kind"),
        "{:?}",
        report.findings
    );
}

fn remap_schema() -> Schema {
    Schema {
        name: "R".into(),
        width: None,
        fields: vec![
            Field {
                name: "version".into(),
                locator: Locator::Path("version".into()),
                invariants: vec![],
                wire: None,
            },
            Field {
                name: "cancel".into(),
                locator: Locator::Path("cancel".into()),
                invariants: vec![one_of(&["06", "07", "09", "10"])],
                wire: None,
            },
        ],
        rest: None,
        rewrites: vec![rewrite(
            "cancel",
            Predicate::And(vec![
                pred_not(pred_eq("version", "2.3.1")),
                pred_in("cancel", &["09", "10"]),
            ]),
            one_of(&["06"]),
        )],
    }
}

#[allow(dead_code)]
#[derive(conformance_macros::Schema)]
struct Remap {
    version: String,
    #[enum_("06", "07", "09", "10")]
    #[when(version != "2.3.1" && "09" or "10", rewrite "06")]
    cancel: String,
}

#[test]
fn rewrite_eval_is_pre_and_write() {
    let schema = remap_schema();
    let rw = &schema.rewrites[0];
    for cancel in ["09", "10"] {
        let pre = ValueCtx::default().exclude("version", "2.3.1").lit("cancel", cancel);
        assert!(!eval_rewrite(&schema, rw, &pre, &Fact::Lit("07".into()), Some("remap")).ok());
        assert!(eval_rewrite(&schema, rw, &pre, &Fact::Lit("06".into()), Some("remap")).ok());
        let on_231 = ValueCtx::default().lit("version", "2.3.1").lit("cancel", cancel);
        assert!(eval_rewrite(&schema, rw, &on_231, &Fact::Lit("07".into()), None).ok());
    }
}

/// A rewrite's P reads `pre` the same way a `when` does. Writing a name on
/// the bye path is the illegal write; on the hi path it is not.
#[test]
fn rewrite_not_predicate_reads_pre() {
    let rw = rewrite("name", pred_not(pred_eq("kind", "hi")), conformance_lang::absent());
    let schema = Schema {
        name: "Msg".into(),
        width: None,
        fields: vec![],
        rest: None,
        rewrites: vec![rw.clone()],
    };
    let pre = ValueCtx::default().lit("kind", "bye");
    let report = eval_rewrite(&schema, &rw, &pre, &Fact::Lit("Ada".into()), None);
    let fail = report.fails().next().expect("the bye path writes a name");
    assert!(fail.message.contains("absent"), "{}", fail.message);
    assert!(eval_rewrite(&schema, &rw, &pre, &Fact::Absent, None).ok());
    let only_hi = ValueCtx::default().lit("kind", "hi");
    assert!(eval_rewrite(&schema, &rw, &only_hi, &Fact::Lit("Ada".into()), None)
        .findings
        .is_empty());
}

#[test]
fn assign_07_after_09_on_22_fails_rewrite() {
    let src = r#"
        fn f(mut r: R) -> R {
            if r.version == "2.3.1" {
                return r;
            }
            if matches!(r.cancel.as_deref(), Some("09") | Some("10")) {
                r.cancel = "07".into();
                return r;
            }
            r
        }
    "#;
    let report = eval_unfold(&remap_schema(), src).unwrap();
    assert!(
        report.fails().any(|f| f.field == "cancel"),
        "Eval(rewrite, pre, write) at = : {:?}",
        report.findings
    );
}

#[test]
fn assign_06_after_09_on_22_passes_rewrite() {
    let src = r#"
        fn f(mut r: R) -> R {
            if r.version == "2.3.1" {
                return r;
            }
            if matches!(r.cancel.as_deref(), Some("09") | Some("10")) {
                r.cancel = "06".into();
                return r;
            }
            r
        }
    "#;
    let report = eval_unfold(&remap_schema(), src).unwrap();
    assert!(report.ok(), "{:?}", report.findings);
}

#[test]
fn derive_when_rewrite_matches_hand_ir() {
    let derived = Remap::conformance_schema();
    assert_eq!(derived.rewrites.len(), 1);
    let src = r#"
        fn f(mut r: Remap) -> Remap {
            if r.version == "2.3.1" {
                return r;
            }
            if matches!(r.cancel.as_deref(), Some("09") | Some("10")) {
                r.cancel = "07".into();
                return r;
            }
            r
        }
    "#;
    let report = eval_unfold(&derived, src).unwrap();
    assert!(
        report.fails().any(|f| f.field == "cancel"),
        "{:?}",
        report.findings
    );
}

#[allow(dead_code)]
#[derive(conformance_macros::Schema)]
struct Drop231 {
    version: String,
    #[when(version != "2.3.1", rewrite None)]
    report: Option<String>,
    #[when(version != "2.3.1" && "12", rewrite "09")]
    method: Option<String>,
}

#[test]
fn assign_some_report_on_22_fails_rewrite_none() {
    let src = r#"
        fn f(mut r: Drop231) -> Drop231 {
            if r.version == "2.3.1" {
                return r;
            }
            r.report = Some("x".into());
            r
        }
    "#;
    let report = eval_unfold(&Drop231::conformance_schema(), src).unwrap();
    assert!(
        report.fails().any(|f| f.field == "report"),
        "{:?}",
        report.findings
    );
}

#[test]
fn assign_none_report_on_22_passes_rewrite_none() {
    let src = r#"
        fn f(mut r: Drop231) -> Drop231 {
            if r.version == "2.3.1" {
                return r;
            }
            r.report = None;
            r
        }
    "#;
    let report = eval_unfold(&Drop231::conformance_schema(), src).unwrap();
    assert!(report.ok(), "{:?}", report.findings);
}

#[test]
fn assign_09_after_single_12_on_22_passes() {
    let src = r#"
        fn f(mut r: Drop231) -> Drop231 {
            if r.version == "2.3.1" {
                return r;
            }
            if matches!(r.method, Some(Single(ref s)) if s == "12") {
                r.method = Some(Single("09".into()));
                return r;
            }
            r
        }
    "#;
    let report = eval_unfold(&Drop231::conformance_schema(), src).unwrap();
    assert!(report.ok(), "{:?}", report.findings);
}

/// Table A.4 auth remap: slot follow + arg bind + match split.
fn auth_remap_schema() -> Schema {
    Schema {
        name: "Req".into(),
        width: None,
        fields: vec![
            Field {
                name: "message_version".into(),
                locator: Locator::Path("message_version".into()),
                invariants: vec![],
                wire: None,
            },
            Field {
                name: "authentication_method".into(),
                locator: Locator::Path("authentication_method".into()),
                invariants: vec![],
                wire: None,
            },
            Field {
                name: "challenge_error_reporting".into(),
                locator: Locator::Path("challenge_error_reporting".into()),
                invariants: vec![],
                wire: None,
            },
        ],
        rest: None,
        rewrites: vec![
            rewrite(
                "authentication_method",
                Predicate::And(vec![
                    pred_not(pred_eq("message_version", "2.3.1")),
                    pred_in("authentication_method", &["12"]),
                ]),
                one_of(&["09"]),
            ),
            rewrite(
                "authentication_method",
                Predicate::And(vec![
                    pred_not(pred_eq("message_version", "2.3.1")),
                    pred_in("authentication_method", &["14"]),
                ]),
                one_of(&["02"]),
            ),
            rewrite(
                "challenge_error_reporting",
                pred_not(pred_eq("message_version", "2.3.1")),
                conformance_lang::absent(),
            ),
        ],
    }
}

fn for_protocol_src(remap_12: &str) -> String {
    format!(
        r#"
        fn for_protocol(mut r: Req) -> Req {{
            if r.message_version == "2.3.1" {{
                return r;
            }}
            r.authentication_method = r
                .authentication_method
                .take()
                .map(|method| method.for_protocol(&r.message_version));
            r.challenge_error_reporting = None;
            r
        }}

        impl Auth {{
            fn for_protocol(self, message_version: &str) -> Self {{
                if message_version == "2.3.1" {{
                    return self;
                }}
                match self {{
                    Self::Single(method) => Self::Single(remap_2_2_0_authentication_method(&method)),
                    Self::Multiple(methods) => Self::Multiple(methods),
                }}
            }}
        }}

        fn remap_2_2_0_authentication_method(method: &str) -> String {{
            match method {{
                "12" => String::from("{remap_12}"),
                "14" => String::from("02"),
                other => other.to_owned(),
            }}
        }}
        "#
    )
}

#[test]
fn field_follow_map_for_protocol_passes() {
    let report = eval_unfold(&auth_remap_schema(), &for_protocol_src("09")).unwrap();
    assert!(
        report.ok(),
        "take().map(for_protocol) + None must be readable: {:?}",
        report.findings
    );
}

#[test]
fn field_follow_map_for_protocol_wrong_lit_fails() {
    let report = eval_unfold(&auth_remap_schema(), &for_protocol_src("07")).unwrap();
    assert!(
        report.fails().any(|f| f.field == "authentication_method"),
        "12 → 07 must Fail rewrite: {:?}",
        report.findings
    );
}

fn auth_codes_schema() -> Schema {
    Schema {
        name: "R".into(),
        width: None,
        fields: vec![Field {
            name: "method".into(),
            locator: Locator::Path("method".into()),
            invariants: vec![one_of(&["01", "02", "09"])],
            wire: None,
        }],
        rest: None,
        rewrites: vec![],
    }
}

#[test]
fn unfold_single_is_one_string() {
    let src = r#"
        fn f(mut r: R) -> R {
            r.method = Single("01".into());
            r
        }
    "#;
    let report = eval_unfold(&auth_codes_schema(), src).unwrap();
    assert!(report.ok(), "{:?}", report.findings);
}

#[test]
fn unfold_multiple_one_of_each() {
    let ok = r#"
        fn f(mut r: R) -> R {
            r.method = Multiple(vec!["01".into(), "09".into()]);
            r
        }
    "#;
    let report = eval_unfold(&auth_codes_schema(), ok).unwrap();
    assert!(report.ok(), "{:?}", report.findings);

    let bad = r#"
        fn f(mut r: R) -> R {
            r.method = Multiple(vec!["01".into(), "77".into()]);
            r
        }
    "#;
    let report = eval_unfold(&auth_codes_schema(), bad).unwrap();
    assert!(
        report.fails().any(|f| f.field == "method"),
        "each of Multiple: {:?}",
        report.findings
    );
}

fn nested_report_schema() -> Schema {
    Schema {
        name: "R".into(),
        width: None,
        fields: vec![Field {
            name: "report".into(),
            locator: Locator::Path("report".into()),
            invariants: vec![or_absent(nested(Schema {
                name: "Erro".into(),
                width: None,
                fields: vec![Field {
                    name: "code".into(),
                    locator: Locator::Path("code".into()),
                    invariants: vec![one_of(&["01", "02"])],
                    wire: None,
                }],
                rest: None,
                rewrites: vec![],
            }))],
            wire: None,
        }],
        rest: None,
        rewrites: vec![],
    }
}

#[test]
fn unfold_nested_struct_literal() {
    let ok = r#"
        fn f(mut r: R) -> R {
            r.report = Erro { code: "01".into() };
            r
        }
    "#;
    let report = eval_unfold(&nested_report_schema(), ok).unwrap();
    assert!(report.ok(), "{:?}", report.findings);

    let bad = r#"
        fn f(mut r: R) -> R {
            r.report = Erro { code: "99".into() };
            r
        }
    "#;
    let report = eval_unfold(&nested_report_schema(), bad).unwrap();
    assert!(
        report.fails().any(|f| f.field.contains("code")),
        "nested walk: {:?}",
        report.findings
    );
}

// ---- loops, and blocks that are not the end of the fn
//
// The rule throughout is the toy `Msg`: kind is hi|bye, and a hi has a name.

/// `(kind, field)` of each finding, for one fn body that builds a `Msg`.
fn built(body: &str) -> Vec<(FindingKind, String)> {
    built_under(&msg_toy_schema(), body)
}

fn built_under(schema: &Schema, body: &str) -> Vec<(FindingKind, String)> {
    let src = format!("fn build(mut m: Msg) -> Msg {{ {body} }}");
    let report = eval_unfold(schema, &src).unwrap();
    let mut found: Vec<_> = report
        .findings
        .into_iter()
        .map(|f| (f.kind, f.field))
        .collect();
    found.sort_by(|a, b| a.1.cmp(&b.1));
    found.dedup();
    found
}

fn fail(field: &str) -> (FindingKind, String) {
    (FindingKind::Fail, field.into())
}

const HI_ADA: &str = r#"m.kind = "hi".into(); m.name = Some("Ada".into());"#;

/// Only the last line of the *fn* is its return. The last line of an `if`
/// block in the middle of the fn is not — with or without its semicolon.
#[test]
fn a_block_tail_in_the_middle_of_a_fn_is_not_a_return() {
    for then in ["{ m.name = None; }", "{ m.name = None }"] {
        let body = format!(r#"m.kind = "hi".into(); if go() {then} m.name = Some("Ada".into()); m"#);
        assert_eq!(built(&body), [], "both paths go on to write the name: {then}");
    }
    // An unread `if go()` with one legal and one illegal arm is May → CannotTell, not a false Fail.
    let body = r#"m.kind = "hi".into(); m.name = Some("Ada".into()); if go() { m.name = None } m"#;
    assert_eq!(built(body), [cannot_tell("name")]);
    // When the condition reads a Schema field (Must), the illegal arm Fails.
    let body = r#"m.name = Some("Ada".into()); if m.kind == "hi" { m.name = None } else { m.kind = "bye".into(); } m"#;
    assert_eq!(built(body), [fail("name")]);
}

#[test]
fn a_write_in_a_loop_body_is_a_write() {
    // `while go()` is May: 0 trips is legal, 1+ trips is illegal → CannotTell (never a false Pass or false Fail).
    assert_eq!(built(&format!("{HI_ADA} while go() {{ m.name = None; }} m")), [cannot_tell("name")]);
    assert_eq!(built(&format!(r#"{HI_ADA} while go() {{ m.kind = "nope".into(); }} m"#)), [cannot_tell("kind")]);
    // `for _ in 0..3` enters at least once: proven Fail!
    assert_eq!(built(&format!(r#"{HI_ADA} for _ in 0..3 {{ m.kind = "nope".into() }} m"#)), [fail("kind")]);
    // `while go()` where BOTH 0-trip and 1-trip are illegal: proven Fail!
    assert!(built(r#"m.kind = "hi".into(); m.name = None; while go() { m.kind = "nope".into(); } m"#)
        .iter()
        .any(|(k, _)| *k == FindingKind::Fail));
}

/// `loop` has no "zero trips" path: its body always runs. So the name this one
/// writes is always there, and nothing is illegal.
#[test]
fn a_loop_that_always_fixes_the_photo_does_not_fail() {
    let body = r#"m.kind = "hi".into(); m.name = None; loop { m.name = Some("Ada".into()); break; } m"#;
    assert_eq!(built(body), []);
}

/// The illegal value only appears on the second trip: hi → bye → nope. One
/// trip round the body would call this legal. Under `while go()` (May), seeing
/// the second-trip bug prevents a false Pass (CannotTell); under a guaranteed
/// two-trip `loop` it Fails.
#[test]
fn a_loop_is_followed_until_no_new_photo_appears() {
    let body = format!(
        r#"{HI_ADA} while go() {{ if m.kind == "hi" {{ m.kind = "bye".into(); }} else {{ m.kind = "nope".into(); }} }} m"#
    );
    assert_eq!(built(&body), [cannot_tell("kind")]);
    let guaranteed = format!(
        r#"{HI_ADA} loop {{ if m.kind == "hi" {{ m.kind = "bye".into(); }} else {{ m.kind = "nope".into(); break; }} }} m"#
    );
    assert_eq!(built(&guaranteed), [fail("kind")]);
}

/// hi → bye → hi → … never settles on one value, and never needs to: after two
/// trips there is no photo that was not seen before.
#[test]
fn a_loop_that_cycles_stops_and_reports_only_what_it_reached() {
    let body = format!(
        r#"{HI_ADA} while go() {{ if m.kind == "hi" {{ m.kind = "bye".into(); }} else {{ m.kind = "hi".into(); }} }} m"#
    );
    assert_eq!(built(&body), []);
}

#[test]
fn break_and_continue_leave_the_rest_of_the_body_unrun() {
    // after `break`, the line that clears the name is dead
    let body = format!("{HI_ADA} loop {{ break; m.name = None; }} m");
    assert_eq!(built(&body), []);
    // after `continue`, likewise — on every trip
    let body = format!("{HI_ADA} for _ in xs {{ continue; m.name = None; }} m");
    assert_eq!(built(&body), []);
    // under unread `if go()` (May), breaking on trip 1 is legal while continuing fails → CannotTell
    let body = format!(r#"{HI_ADA} loop {{ if go() {{ break; }} m.kind = "nope".into(); }} m"#);
    assert_eq!(built(&body), [cannot_tell("kind")]);
    // under unread `for _ in xs` + `if skip()`, 0 trips is legal while non-skip fails → CannotTell
    let body = format!("{HI_ADA} for _ in xs {{ if skip() {{ continue; }} m.name = None; }} m");
    assert_eq!(built(&body), [cannot_tell("name")]);
}

#[test]
fn a_return_inside_a_loop_is_an_ending_photo() {
    // Unread `while go()` / `if bad()` is May → CannotTell (never a false Pass)
    let body = format!("{HI_ADA} while go() {{ if bad() {{ m.name = None; return m; }} }} m");
    assert_eq!(built(&body), [cannot_tell("name")]);
    // Guaranteed `loop` returning immediately with the illegal photo Fails
    let body = format!("{HI_ADA} loop {{ m.name = None; return m; }}");
    assert_eq!(built(&body), [fail("name")]);
}

/// `break 'outer` leaves both loops. The line after the inner loop never runs,
/// so the fn ends with the illegal kind.
#[test]
fn a_labeled_break_leaves_the_loop_it_names() {
    let body = format!(
        r#"{HI_ADA} 'outer: loop {{ loop {{ m.kind = "nope".into(); break 'outer; }} m.kind = "hi".into(); }} m"#
    );
    assert_eq!(built(&body), [fail("kind")]);
}

/// The body writes 07 after 09 (an illegal rewrite) and then puts 09 back, so
/// the photo at the top of the loop is one that was seen before. The finding
/// made on the way round may not be dropped with it.
#[test]
fn a_rewrite_finding_made_inside_a_loop_survives_a_repeated_photo() {
    // Under `for _ in 0..3` (enters at least once), the illegal rewrite Fails.
    let src = r#"
        fn f(mut r: R) -> R {
            if r.version == "2.3.1" {
                return r;
            }
            r.cancel = "09".into();
            for _ in 0..3 {
                r.cancel = "07".into();
                r.cancel = "09".into();
            }
            r
        }
    "#;
    let report = eval_unfold(&remap_schema(), src).unwrap();
    assert!(
        report.fails().any(|f| f.field == "cancel"),
        "{:?}",
        report.findings
    );
    // Under unread `while go()` (May), 0 trips has no rewrite while 1+ trips fails → CannotTell (not dropped!).
    let may_src = src.replace("for _ in 0..3", "while go()");
    let report = eval_unfold(&remap_schema(), &may_src).unwrap();
    assert!(report.ok(), "{:?}", report.findings);
    assert!(
        report
            .findings
            .iter()
            .any(|f| f.kind == FindingKind::Undecidable && f.field == "cancel"),
        "{:?}",
        report.findings
    );
}

/// A loop that keeps making new photos is cut off. What it would have written
/// next is then not known — which is neither a pass nor a fail.
#[test]
fn a_loop_that_outruns_the_cap_forgets_instead_of_guessing() {
    let steps = 60;
    let legal: Vec<String> = (0..steps).map(|i| format!("k{i}")).collect();
    let legal: Vec<&str> = legal.iter().map(String::as_str).collect();
    let schema = Schema {
        name: "Msg".into(),
        width: None,
        fields: vec![Field {
            name: "kind".into(),
            locator: Locator::Path("kind".into()),
            invariants: vec![one_of(&legal)],
            wire: None,
        }],
        rest: None,
        rewrites: vec![],
    };
    // k0 → k1 → … → k59 → "bad", one step per trip.
    let mut chain = String::new();
    for i in 0..steps {
        let next = if i + 1 == steps { "bad".to_string() } else { format!("k{}", i + 1) };
        chain += &format!(r#"if m.kind == "k{i}" {{ m.kind = "{next}".into(); continue; }} "#);
    }
    let src = format!(r#"fn build(mut m: Msg) -> Msg {{ m.kind = "k0".into(); while go() {{ {chain} }} m }}"#);
    let report = eval_unfold(&schema, &src).unwrap();
    assert!(report.ok(), "the cap is not evidence of an illegal value: {:?}", report.fail_summary());
    assert!(
        report.findings.iter().any(|f| f.kind == FindingKind::Undecidable && f.field == "kind"),
        "past the cap the kind is Unknown, and that is reported"
    );
}

/// A test narrows the photo; it does not overwrite it. The kind is known to be
/// bye, so `if m.kind == "hi"` cannot run — there is no hi message here to be
/// missing its name.
#[test]
fn a_test_on_a_known_field_does_not_invent_the_other_branch() {
    let body = r#"m.kind = "bye".into(); m.name = None; if m.kind == "hi" { log(); } m"#;
    assert_eq!(built(body), []);
    // …and nothing that branch would have written is seen, since it never runs
    let body = r#"m.kind = "bye".into(); if m.kind == "hi" { m.kind = "nope".into(); } m"#;
    assert_eq!(built(body), []);
    let body = r#"m.kind = "bye".into(); if matches!(m.kind.as_str(), "hi" | "x") { m.kind = "nope".into(); } m"#;
    assert_eq!(built(body), []);
    // the branch that can run still does, and what it writes is seen
    let body = r#"m.kind = "hi".into(); m.name = Some("Ada".into()); if m.kind == "hi" { m.name = None; } m"#;
    assert_eq!(built(body), [fail("name")]);
    // `else` of a test that is known to hold cannot run either
    let body = r#"m.kind = "hi".into(); m.name = Some("Ada".into()); if m.kind == "hi" { log(); } else { m.name = None; } m"#;
    assert_eq!(built(body), []);
    // a field nobody wrote is still split both ways. The `then` side is the
    // illegal hi; on the `else` side the kind is simply not known.
    let body = r#"if m.kind == "hi" { m.name = None; } m"#;
    assert_eq!(
        built(body),
        [(FindingKind::Undecidable, "kind".to_string()), fail("name")]
    );
}

// ---- what the walk cannot read, it forgets

fn cannot_tell(field: &str) -> (FindingKind, String) {
    (FindingKind::Undecidable, field.into())
}

/// The mirror of the toy rule: kind is hi|bye, and a **bye has no name**. It is
/// the rule that shows what a label claims: `absent` fails anything that is
/// there, so a label that says "there" without knowing it is a wrong Fail.
fn bye_has_no_name() -> Schema {
    let field = |name: &str, invariants| Field {
        name: name.into(),
        locator: Locator::Path(name.into()),
        invariants,
        wire: None,
    };
    Schema {
        name: "Msg".into(),
        width: None,
        fields: vec![
            field("kind", vec![one_of(&["hi", "bye"])]),
            field("name", vec![when(pred_eq("kind", "bye"), conformance_lang::absent())]),
        ],
        rest: None,
        rewrites: vec![],
    }
}

/// γ: `Unknown` is "some value that is there". A value the walk could not read
/// may be `None`, so that label claims too much. It gets no label at all.
#[test]
fn a_value_the_walk_cannot_read_is_not_called_present() {
    let bye = |rest: &str| built_under(&bye_has_no_name(), &format!(r#"m.kind = "bye".into(); {rest} m"#));
    // `lookup()` returns an Option. It may well be None.
    assert_eq!(bye("m.name = lookup();"), [cannot_tell("name")]);
    // a field copied from one nobody wrote
    assert_eq!(bye("m.name = m.name.clone();"), [cannot_tell("name")]);
    // `Default::default()` — whatever the defaults are, the walk did not read them
    let body = r#"m = Msg::default(); m.kind = "bye".into(); m"#;
    assert_eq!(built_under(&bye_has_no_name(), body), [cannot_tell("name")]);

    // Wrapped in `Some`, it *is* there, whatever it is — and that is illegal.
    assert_eq!(bye("m.name = Some(compute());"), [fail("name")]);
    assert_eq!(bye(r#"m.name = Some("Ada".into());"#), [fail("name")]);
    assert_eq!(bye("m.name = None;"), []);
}

/// Each line may clear the name of a legal hi message. The walk cannot read
/// what it does — so afterwards it does not know the name, and says so.
#[test]
fn a_write_the_walk_cannot_read_is_forgotten_not_skipped() {
    let after = |line: &str| built(&format!("{HI_ADA} {line} m"));
    // a write through one field forgets that field
    for line in [
        "m.name.take();",
        "let old = m.name.take();",
        "std::mem::take(&mut m.name);",
        "m.name.as_mut().map(|n| n.clear());",
        "run!({ m.name = None; });",
        "let wipe = || m.name = None; wipe();",
        "m.name.get_or_insert_with(String::new).push('!');",
        "write!(m.name, \"x\");",
    ] {
        assert_eq!(after(line), [cannot_tell("name")], "{line}");
    }
    // `&mut m` handed to code the walk cannot see may write anything
    for line in [
        "clear(&mut m);",
        "let f = |m: &mut Msg| m.name = None; f(&mut m);",
        "std::mem::swap(&mut m, &mut other);",
        "odd!(m => name);",
    ] {
        assert_eq!(after(line), [cannot_tell("kind"), cannot_tell("name")], "{line}");
    }
    // a write deeper than a field, or one that is not a plain `=`
    assert_eq!(after(r#"m.kind += "x";"#), [cannot_tell("kind"), cannot_tell("name")]);
    assert_eq!(after("m.name.inner.value = None;"), [cannot_tell("name")]);
}

/// A read is not a write. None of these may cost the walk anything it knew:
/// the photo ends legal and fully Known, so the answer is a clean pass.
#[test]
fn a_read_forgets_nothing() {
    for line in [
        "log(&m);",
        r#"println!("{} {:?}", m.kind, m.name);"#,
        "let k = m.kind.clone();",
        "let n = m.name.as_deref().unwrap_or(\"\").len();",
        "if m.name.is_some() { log(); }",
        "if m.kind.starts_with(\"h\") && !m.kind.is_empty() { log(); }",
        "debug!(\"{:?}\", m);",
        "let first = m.kind.chars().take(1).count();",
        "check(m.kind.as_str(), &m.name)?;",
    ] {
        assert_eq!(built(&format!("{HI_ADA} {line} m")), [], "{line}");
        // …and a real illegal ending is still seen past it
        assert_eq!(
            built(&format!(r#"m.kind = "hi".into(); m.name = None; {line} m"#)),
            [fail("name")],
            "{line}"
        );
    }
}

/// A fn in the same file is followed, not forgotten — also behind `?`, and
/// also when its result is bound to something else.
#[test]
fn a_helper_in_the_file_is_followed_wherever_it_is_called() {
    for call in ["fix(&mut m);", "fix(&mut m)?;", "let done = fix(&mut m);"] {
        let src = format!(
            r#"
            fn fix(m: &mut Msg) {{ m.name = None; }}
            fn build(mut m: Msg) -> Msg {{ m.kind = "hi".into(); m.name = Some("Ada".into()); {call} m }}
            "#
        );
        let report = eval_unfold(&msg_toy_schema(), &src).unwrap();
        assert!(report.fails().any(|f| f.field == "name"), "{call}: {:?}", report.findings);
    }
}

/// A `match` in statement position is an `if` with more arms: each arm is a
/// path, and a string pattern on a field narrows the photo like a test does.
#[test]
fn a_match_statement_is_walked_arm_by_arm() {
    // the scrutinee cannot be read (May): one arm passes and one fails → CannotTell (never a false Pass or Fail)
    let body = format!("{HI_ADA} match x {{ 1 => {{ m.name = None; }} _ => {{}} }} m");
    assert_eq!(built(&body), [cannot_tell("name")]);
    // unread scrutinee where EVERY arm fails → proven Fail!
    let body = format!(r#"{HI_ADA} match x {{ 1 => {{ m.name = None; }} _ => {{ m.kind = "nope".into(); }} }} m"#);
    assert!(built(&body).iter().any(|(k, _)| *k == FindingKind::Fail));
    // the kind is known to be hi: only that arm runs
    let body = format!(r#"{HI_ADA} match m.kind.as_str() {{ "hi" => {{ m.name = None; }} _ => {{ m.kind = "nope".into(); }} }} m"#);
    assert_eq!(built(&body), [fail("name")]);
    // the kind is known to be bye: the hi arm cannot run, and writes nothing
    let body = r#"m.kind = "bye".into(); match m.kind.as_str() { "hi" => { m.kind = "nope".into(); } _ => {} } m"#;
    assert_eq!(built(body), []);
    // nobody wrote the kind: each arm takes its share (Must)
    let body = r#"match m.kind.as_str() { "hi" => { m.name = None; } _ => { m.kind = "bye".into(); } } m"#;
    assert_eq!(built(body), [fail("name")]);
    // an arm with an unread guard may decline (May): one arm fixes kind, the next clears name → CannotTell
    let body = format!(
        r#"{HI_ADA} match m.kind.as_str() {{ "hi" if flag() => {{ m.kind = "bye".into(); }} "hi" => {{ m.name = None; }} _ => {{}} }} m"#
    );
    assert_eq!(built(&body), [cannot_tell("name")]);
    // as the last line of the fn, unread match with one legal and one illegal arm is May → CannotTell
    let body = format!("{HI_ADA} match x {{ 1 => m, _ => {{ m.name = None; m }} }}");
    assert_eq!(built(&body), [cannot_tell("name")]);
    // `break` inside an unread match inside a loop is May → CannotTell
    let body = format!(r#"{HI_ADA} loop {{ match x {{ 1 => break, _ => {{ m.kind = "nope".into(); }} }} }} m"#);
    assert_eq!(built(&body), [cannot_tell("kind")]);
}

/// Binding the subject to a fn that splits keeps every path, not the first.
#[test]
fn a_let_that_rebinds_the_subject_keeps_every_path() {
    let src = r#"
        fn pick(mut m: Msg) -> Msg {
            if m.kind == "hi" { m.name = None; return m; }
            m.name = Some("Ada".into());
            m
        }
        fn build(mut m: Msg) -> Msg { let m = pick(m); m }
    "#;
    let report = eval_unfold(&msg_toy_schema(), src).unwrap();
    assert!(report.fails().any(|f| f.field == "name" && f.site.as_deref().is_some_and(|s| s.starts_with("build"))),
        "{:?}", report.findings);
}

// ---- a call the walk does not follow: what it could do to the subject
//
// 1. follow it, in any file of the crate;
// 2. else read its signature: `&self` cannot write, `&mut self` and `self` can;
// 3. else it may have written anything, so forget;
// 4. an author's `#[reads("why")]` / `#[writes(field, "why")]` on the
//    definition says what it does, where it cannot be followed.

/// A legal hi, one line, and the fn returns it. `extra` is more source in the same file.
fn after_call(line: &str, extra: &str) -> Vec<(FindingKind, String)> {
    let src = format!("{extra}\nfn build(mut m: Msg) -> Msg {{ {HI_ADA} {line} }}");
    // Only what `build` ends with. A helper that writes a `Msg` is a site of
    // its own, scored from an empty photo; that is not this question.
    let report = eval_unfold_named(&msg_toy_schema(), &src, "build").unwrap();
    let mut found: Vec<_> = report.findings.into_iter().map(|f| (f.kind, f.field)).collect();
    found.sort_by(|a, b| a.1.cmp(&b.1));
    found.dedup();
    found
}

fn forgot_all() -> Vec<(FindingKind, String)> {
    vec![cannot_tell("kind"), cannot_tell("name")]
}

#[test]
fn an_unknown_method_on_the_subject_may_have_written_anything() {
    assert_eq!(after_call("m.clear_name(); m", ""), forgot_all());
    // …and a read the walk knows stays a read
    assert_eq!(after_call("let n = m.clone(); m", ""), []);
}

#[test]
fn a_call_that_hands_back_the_subject_is_a_new_value() {
    assert_eq!(after_call("m = strip(m); m", ""), forgot_all());
    assert_eq!(after_call("let m = m.without_name(); m", ""), forgot_all());
    assert_eq!(after_call("strip(m)", ""), forgot_all());
    // wrapping it is not changing it
    assert_eq!(after_call("Ok(m)", ""), []);
    assert_eq!(after_call("Box::new(m)", ""), []);
    // and a shared borrow cannot write
    assert_eq!(after_call("log(&m); m", ""), []);
}

#[test]
fn a_signature_says_whether_a_method_can_write() {
    let traits = "trait Check { fn ok(&self) -> bool; fn wipe(&mut self); fn into_bare(self) -> Msg; }";
    assert_eq!(after_call("m.ok(); m", traits), [], "&self cannot write");
    assert_eq!(after_call("if m.ok() { log(); } m", traits), []);
    assert_eq!(after_call("m.wipe(); m", traits), forgot_all(), "&mut self can");
    assert_eq!(after_call("m = m.into_bare(); m", traits), forgot_all(), "self hands back a new one");
    // a method defined on Msg with a body is followed, not guessed at
    let fix = "impl Msg { fn fix(&mut self) { self.name = None; } }";
    assert_eq!(after_call("m.fix(); m", fix), [fail("name")]);
}

#[test]
fn an_author_says_what_a_method_does_where_it_cannot_be_followed() {
    let said = r#"trait Ops {
        #[reads("fills a cache, never a field")] fn touch(&mut self);
        #[writes(name, "clears the name and nothing else")] fn clear_name(&mut self);
        #[writes(name)] fn no_reason(&mut self);
    }"#;
    assert_eq!(after_call("m.touch(); m", said), [], "#[reads] keeps the photo despite &mut self");
    assert_eq!(after_call("m.clear_name(); m", said), [cannot_tell("name")], "#[writes(name)] forgets only name");
    // a claim with no reason is not a claim: back to the signature
    assert_eq!(after_call("m.no_reason(); m", said), forgot_all());
}

#[test]
fn an_author_cannot_overrule_a_body_the_walk_can_read() {
    let lies = r#"impl Msg { #[reads("trust me")] fn fix(&mut self) { self.name = None; } }"#;
    assert_eq!(after_call("m.fix(); m", lies), [fail("name")]);
}

/// A crate is one table of fns: a helper in another file is followed.
#[test]
fn a_helper_in_another_file_of_the_crate_is_followed() {
    let dir = std::env::temp_dir().join(format!("tiny_crate_{}", std::process::id()));
    let src = dir.join("src");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("build.rs"), format!("fn build(mut m: Msg) -> Msg {{ {HI_ADA} m.clear_name(); m }}")).unwrap();
    std::fs::write(src.join("ops.rs"), "impl Msg { fn clear_name(&mut self) { self.name = None; } }").unwrap();
    let report = conformance_lang::eval_crate(&msg_toy_schema(), &dir).unwrap();
    std::fs::remove_dir_all(&dir).ok();
    let found: Vec<_> = report.findings.iter().map(|f| (f.kind.clone(), f.field.as_str(), f.site.clone().unwrap_or_default())).collect();
    let from_build: Vec<_> = found.iter().filter(|(_, _, site)| site.contains("build.rs")).collect();
    assert!(from_build.iter().any(|(k, f, _)| *k == FindingKind::Fail && *f == "name"), "{found:?}");
    assert!(from_build.iter().all(|(k, _, _)| *k == FindingKind::Fail), "followed, not forgotten: {found:?}");
}

/// Two bodies under one name: which one runs is not a fact about the name.
#[test]
fn two_helpers_with_one_name_are_not_followed() {
    let dir = std::env::temp_dir().join(format!("tiny_twice_{}", std::process::id()));
    let src = dir.join("src");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("build.rs"), format!("fn build(mut m: Msg) -> Msg {{ {HI_ADA} fix(&mut m); m }}")).unwrap();
    std::fs::write(src.join("a.rs"), "fn fix(m: &mut Msg) { log(); }").unwrap();
    std::fs::write(src.join("b.rs"), "fn fix(m: &mut Msg) { m.name = None; }").unwrap();
    let report = conformance_lang::eval_crate(&msg_toy_schema(), &dir).unwrap();
    std::fs::remove_dir_all(&dir).ok();
    let from_build: Vec<_> = report.findings.iter().filter(|f| f.site.as_deref().is_some_and(|s| s.contains("build.rs"))).collect();
    assert!(from_build.iter().all(|f| f.kind != FindingKind::Fail), "neither body is known to run: {from_build:?}");
    assert!(from_build.iter().any(|f| f.field == "name" && f.kind == FindingKind::Undecidable));
}

// ---- where a value is built, not only where one is changed
//
// A site was a fn that takes a `Msg` and changes it. A `Msg` built anywhere
// else was not seen at all — even `Msg { kind: "nope", .. }`. Now the struct is
// followed in the code from wherever it is made.

/// What `cargo build` would report for this crate source: `(kind, field, site)`.
fn built_src(src: &str) -> Vec<(FindingKind, String, String)> {
    let report = eval_unfold(&msg_toy_schema(), src).unwrap();
    let mut found: Vec<_> = report
        .findings
        .into_iter()
        .map(|f| (f.kind, f.field, f.site.unwrap_or_default()))
        .collect();
    found.sort_by(|a, b| (a.2.as_str(), a.1.as_str()).cmp(&(b.2.as_str(), b.1.as_str())));
    found.dedup();
    found
}

fn fails_in(src: &str) -> Vec<String> {
    built_src(src)
        .into_iter()
        .filter(|(k, _, _)| *k == FindingKind::Fail)
        .map(|(_, field, site)| format!("{} @ {}", field, site.split('.').next().unwrap_or("")))
        .collect()
}

#[test]
fn a_struct_literal_is_checked_wherever_it_is_written() {
    // returned from a fn that takes no Msg
    assert_eq!(fails_in(r#"fn b() -> Msg { Msg { kind: "hi".into(), name: None } }"#), ["name @ b"]);
    // an illegal kind
    assert_eq!(fails_in(r#"fn f() -> Msg { Msg { kind: "nope".into(), name: None } }"#), ["kind @ f"]);
    // passed straight to a fn
    assert_eq!(fails_in(r#"fn g() { send(Msg { kind: "nope".into(), name: None }); }"#), ["kind @ g"]);
    // made by a closure
    assert_eq!(fails_in(r#"fn h() { let make = || Msg { kind: "nope".into(), name: None }; make(); }"#), ["kind @ h"]);
    // `Self` in its own impl
    assert_eq!(fails_in(r#"impl Msg { fn hi() -> Self { Self { kind: "hi".into(), name: None } } }"#), ["name @ hi"]);
    // legal, and nothing to say
    assert_eq!(built_src(r#"fn ok() -> Msg { Msg { kind: "hi".into(), name: Some("Ada".into()) } }"#), []);
}

#[test]
fn a_value_bound_by_let_is_followed_to_the_end_of_its_block() {
    assert_eq!(fails_in(r#"fn c() { let m = Msg { kind: "hi".into(), name: None }; drop(m); }"#), ["name @ c"]);
    // changed after it is made: the photo is where it ends up
    assert_eq!(fails_in(r#"fn c2() { let mut m = Msg { kind: "bye".into(), name: None }; m.kind = "hi".into(); send(&m); }"#), ["name @ c2"]);
    assert_eq!(built_src(r#"fn c3() { let mut m = Msg { kind: "hi".into(), name: None }; m.name = Some("Ada".into()); send(&m); }"#), []);
    // unread `if x` with one legal and one illegal arm is May → CannotTell (never a false Pass or false Fail)
    let c4 = built_src(r#"fn c4(x: bool) { let mut m = Msg { kind: "hi".into(), name: Some("Ada".into()) }; if x { m.name = None; } send(&m); }"#);
    assert!(c4.iter().all(|(k, _, _)| *k != FindingKind::Fail), "{c4:?}");
    assert!(c4.iter().any(|(k, f, _)| *k == FindingKind::Undecidable && f == "name"), "{c4:?}");
    // unread `if x` where BOTH arms are illegal → proven Fail!
    assert_eq!(
        fails_in(r#"fn c5(x: bool) { let mut m = Msg { kind: "hi".into(), name: Some("Ada".into()) }; if x { m.name = None; } else { m.kind = "nope".into(); } send(&m); }"#),
        ["kind @ c5", "name @ c5"]
    );
}

#[test]
fn a_default_is_not_read_and_what_is_written_after_it_is() {
    // `Msg::default()` is not read: what it gives the name is not known
    let src = r#"fn d() -> Msg { let mut m = Msg::default(); m.kind = "hi".into(); m }"#;
    assert_eq!(fails_in(src), Vec::<String>::new());
    assert!(built_src(src).iter().any(|(k, f, _)| *k == FindingKind::Undecidable && f == "name"));
    // …until it is written
    assert_eq!(fails_in(r#"fn d2() -> Msg { let mut m = Msg::default(); m.kind = "hi".into(); m.name = None; m }"#), ["name @ d2"]);
}

#[test]
fn a_constructor_is_followed_with_its_arguments() {
    let new = r#"impl Msg { fn new(kind: &str, name: Option<String>) -> Msg { Msg { kind: kind.into(), name } } }"#;
    assert_eq!(fails_in(&format!(r#"{new} fn e() -> Msg {{ Msg::new("hi", None) }}"#)), ["name @ e"]);
    assert_eq!(fails_in(&format!(r#"{new} fn e2() -> Msg {{ Msg::new("nope", Some("Ada".into())) }}"#)), ["kind @ e2"]);
    assert_eq!(fails_in(&format!(r#"{new} fn e3() {{ let m = Msg::new("hi", None); send(&m); }}"#)), ["name @ e3"]);
    // an argument that is not known gives no verdict
    let unknown = built_src(&format!(r#"{new} fn e4(k: &str) -> Msg {{ Msg::new(k, None) }}"#));
    assert!(unknown.iter().all(|(k, _, _)| *k != FindingKind::Fail), "{unknown:?}");
    assert!(unknown.iter().any(|(k, f, s)| *k == FindingKind::Undecidable && f == "kind" && s.starts_with("e4")));
    // legal
    assert_eq!(fails_in(&format!(r#"{new} fn e5() -> Msg {{ Msg::new("hi", Some("Ada".into())) }}"#)), Vec::<String>::new());
    // a constructor that calls a constructor
    let hi = r#"impl Msg { fn hi(name: Option<String>) -> Msg { Msg::new("hi", name) } }"#;
    assert_eq!(fails_in(&format!(r#"{new} {hi} fn e6() -> Msg {{ Msg::hi(None) }}"#)), ["name @ e6"]);
    // a constructor that builds with let and writes
    let build = r#"fn make(name: Option<String>) -> Msg { let mut m = Msg { kind: "bye".into(), name: None }; m.kind = "hi".into(); m.name = name; m }"#;
    assert_eq!(fails_in(&format!(r#"{build} fn e7() -> Msg {{ make(None) }}"#)), ["name @ e7"]);
}

#[test]
fn a_literal_a_site_already_scores_is_not_scored_twice() {
    // In a fn that takes a Msg, what it returns is that site's ending photo.
    let src = r#"fn a(m: Msg) -> Msg { Msg { kind: "hi".into(), name: None } }"#;
    let fails: Vec<_> = built_src(src).into_iter().filter(|(k, _, _)| *k == FindingKind::Fail).collect();
    assert_eq!(fails.len(), 1, "{fails:?}");
    // a struct update from an unread base: the names it does not list are not known
    let src = r#"fn u(other: Other) -> Msg { Msg { kind: "hi".into(), ..other.into() } }"#;
    assert!(built_src(src).iter().all(|(k, _, _)| *k != FindingKind::Fail));
}

#[test]
fn except_mutes_a_fn_that_builds_too() {
    let src = r#"#[except("the illegal fixture")] fn fixture() -> Msg { Msg { kind: "hi".into(), name: None } }"#;
    assert_eq!(fails_in(src), Vec::<String>::new());
}

/// A value moved into a call the walk does not follow leaves the fn there.
/// What leaves is scored as it leaves — not forgotten.
#[test]
fn a_value_that_is_moved_away_is_scored_as_it_leaves() {
    let hi_none = r#"m.kind = "hi".into(); m.name = None;"#;
    // in a fn that takes a Msg (this was "can't tell" before)
    assert_eq!(fails_in(&format!("fn f(mut m: Msg) {{ {hi_none} send(m); }}")), ["name @ f"]);
    assert_eq!(fails_in(&format!("fn f2(mut m: Msg) {{ {hi_none} let receipt = send(m); }}")), ["name @ f2"]);
    assert_eq!(fails_in(&format!("fn f3(mut m: Msg, out: &mut Vec<Msg>) {{ {hi_none} out.push(m); }}")), ["name @ f3"]);
    // and where it is built
    assert_eq!(fails_in(r#"fn g() { let m = Msg { kind: "hi".into(), name: None }; drop(m); }"#), ["name @ g"]);
    // a borrow is not a move: the walk goes on, and sees the fix
    assert_eq!(fails_in(&format!(r#"fn h(mut m: Msg) -> Msg {{ {hi_none} log(&m); m.name = Some("Ada".into()); m }}"#)), Vec::<String>::new());
    // handed away and taken back is a new value: forgotten, not scored
    let back = built_src(&format!("fn k(mut m: Msg) -> Msg {{ {hi_none} m = strip(m); m }}"));
    assert!(back.iter().all(|(k, _, _)| *k != FindingKind::Fail), "{back:?}");
}

/// A struct literal is a new value. What was known before is kept only for a
/// struct update from the subject itself.
#[test]
fn a_struct_literal_replaces_what_was_known_unless_it_updates_the_subject() {
    // `..base()` is not read: the name is not known after
    let fresh = built_src(r#"fn r(mut m: Msg) -> Msg { m.name = Some("Ada".into()); m = Msg { kind: "hi".into(), ..base() }; m }"#);
    assert!(fresh.iter().any(|(k, f, _)| *k == FindingKind::Undecidable && f == "name"), "{fresh:?}");
    // `..m` keeps it
    assert_eq!(built_src(r#"fn r2(mut m: Msg) -> Msg { m.name = Some("Ada".into()); m = Msg { kind: "hi".into(), ..m }; m }"#), []);
}

// ---- a test that is a literal runs as the literal says
//
// `if true` has no else path, `while false` has no body, a `for` over a
// literal range that is never empty enters at least once — and over an empty
// one, not at all. Before this, every one of those phantom paths could turn a
// correct program into a build failure, or hide a write that always happens.

#[test]
fn if_true_has_no_else_path() {
    // legal: the then branch always runs and fixes the name
    let body = r#"m.kind = "hi".into(); m.name = None; if true { m.name = Some("Ada".into()); } m"#;
    assert_eq!(built(body), [], "the else path, where the name stays None, cannot run");
    // and what the branch writes is still seen
    let body = format!("{HI_ADA} if true {{ m.name = None; }} m");
    assert_eq!(built(&body), [fail("name")]);
}

#[test]
fn if_false_has_no_then_path() {
    let body = format!("{HI_ADA} if false {{ m.name = None; }} m");
    assert_eq!(built(&body), [], "the then branch cannot run");
    let body = r#"m.kind = "hi".into(); m.name = None; if false { log(); } else { m.name = Some("Ada".into()); } m"#;
    assert_eq!(built(body), [], "the else branch always runs");
}

#[test]
fn while_true_always_enters_and_while_false_never_does() {
    // `while true { …; break }` is a `loop`: there is no path that skips the body
    let body = r#"m.kind = "hi".into(); m.name = None; while true { m.name = Some("Ada".into()); break; } m"#;
    assert_eq!(built(body), []);
    // `while false` never runs its body
    let body = format!(r#"{HI_ADA} while false {{ m.kind = "nope".into(); }} m"#);
    assert_eq!(built(&body), []);
}

#[test]
fn a_for_over_a_literal_range_knows_whether_it_enters() {
    // 0..3 is never empty: the body runs, and the name is always fixed
    let body = r#"m.kind = "hi".into(); m.name = None; for _ in 0..3 { m.name = Some("Ada".into()); } m"#;
    assert_eq!(built(body), []);
    // 0..=0 runs once too
    let body = r#"m.kind = "hi".into(); m.name = None; for _ in 0..=0 { m.name = Some("Ada".into()); } m"#;
    assert_eq!(built(body), []);
    // 3..3 is empty: the body never runs
    let body = format!(r#"{HI_ADA} for _ in 3..3 {{ m.kind = "nope".into(); }} m"#);
    assert_eq!(built(&body), []);
    // and a bad write inside a range that runs is still seen
    let body = format!(r#"{HI_ADA} for _ in 0..3 {{ m.kind = "nope".into(); }} m"#);
    assert_eq!(built(&body), [fail("kind")]);
}

/// Only a literal says. A condition or range the walk cannot read keeps both
/// arms as a `May` fork: never a false Pass, and never a false Fail when one
/// arm is legal. When BOTH arms are illegal, it still proves Fail.
#[test]
fn a_test_the_walk_cannot_read_still_takes_both_paths() {
    let body = r#"m.kind = "hi".into(); m.name = None; if go() { m.name = Some("Ada".into()); } m"#;
    assert_eq!(built(body), [cannot_tell("name")], "mixed May branch is CannotTell");
    let body = r#"m.kind = "hi".into(); m.name = None; for _ in 0..n { m.name = Some("Ada".into()); } m"#;
    assert_eq!(built(body), [cannot_tell("name")], "zero trips is possible when the range is not known");
    // Both arms of an unread `if go()` illegal → proven Fail!
    let body = r#"if go() { m.kind = "hi".into(); m.name = None; } else { m.kind = "nope".into(); } m"#;
    assert!(built(body).iter().any(|(k, _)| *k == FindingKind::Fail));
}

/// Walking inside in-crate value helpers (`fn secret() -> String`):
/// - deterministic `"bye"` kills the dead `if m.kind == "hi"` arm (Pass).
/// - branching on unread `if go()` returns a `May` Outcome (CannotTell, no false Fail).
#[test]
fn in_crate_value_helper_resolves_literal_and_propagates_may() {
    let always_bye = r#"
        fn secret() -> String { "bye".into() }
        fn f(mut m: Msg) -> Msg {
            m.kind = secret();
            if m.kind == "hi" { m.name = None; }
            m
        }
    "#;
    let report = eval_unfold_named(&msg_toy_schema(), always_bye, "f").unwrap();
    assert!(report.findings.is_empty(), "secret() is always bye: {:?}", report.findings);

    let maybe_hi = r#"
        fn secret() -> String { if go() { "bye".into() } else { "hi".into() } }
        fn f(mut m: Msg) -> Msg {
            m.kind = secret();
            if m.kind == "hi" { m.name = None; }
            m
        }
    "#;
    let report = eval_unfold_named(&msg_toy_schema(), maybe_hi, "f").unwrap();
    assert!(report.ok(), "unread go() inside secret() is May, not Fail: {:?}", report.findings);
    assert!(
        report.findings.iter().any(|f| f.kind == FindingKind::Undecidable),
        "{:?}",
        report.findings
    );
}

/// Smart loop widening: past the cap, only fields the loop body can write are
/// forgotten. A field set before the loop and untouched by the body stays known.
#[test]
fn smart_loop_widening_preserves_untouched_fields() {
    let mut arms = String::new();
    for i in 0..40 {
        arms.push_str(&format!(r#"if m.name == Some("n{i}") {{ m.name = Some("n{}".into()); }} else "#, i + 1));
    }
    arms.push_str(r#"{ m.name = Some("n0".into()); }"#);
    // `m.kind` is set to illegal `"nope"` before the loop; the loop only touches `m.name`.
    let src = format!(r#"fn f(mut m: Msg) -> Msg {{ m.kind = "nope".into(); while go() {{ {arms} }} m }}"#);
    let report = eval_unfold(&msg_toy_schema(), &src).unwrap();
    assert!(
        report.fails().any(|f| f.field == "kind"),
        "m.kind was never touched by the loop, so widening must keep it: {:?}",
        report.findings
    );
}
