use super::*;

fn h(c: char) -> String {
    std::iter::repeat_n(c, 64).collect()
}

fn approved_spec() -> SpecFacts {
    SpecFacts {
        spec_id: "s1".into(),
        spec_key: "SPEC-001".into(),
        disk_hash: Some(h('a')),
        ever_approved: true,
        approved_hash: Some(h('a')),
        plan: Some(PlanFacts {
            plan_id: "p2".into(),
            revision: 2,
            disk_hash: Some(h('b')),
            ever_approved: true,
            approved: Some((h('b'), Some(h('a')))),
        }),
    }
}

fn task() -> TaskFacts {
    TaskFacts {
        task_id: "t1".into(),
        key: "T-1".into(),
        spec_mode: true,
    }
}

fn reasons(items: &[DriftItem]) -> Vec<(DriftEntity, &str, Remediation)> {
    items
        .iter()
        .map(|i| (i.entity, i.reason.as_str(), i.remediation))
        .collect()
}

#[test]
fn nothing_drifts_when_every_hash_matches() {
    let facts = DriftFacts {
        spec: Some(approved_spec()),
        tasks: vec![task()],
        evidence: vec![TreeFact {
            id: "e1".into(),
            label: "Evidence AC-001".into(),
            recorded_tree: Some("t".into()),
            current_tree: Some("t".into()),
            spec_current: true,
        }],
        reviews: vec![TreeFact {
            id: "r1".into(),
            label: "Review".into(),
            recorded_tree: Some("t".into()),
            current_tree: Some("t".into()),
            spec_current: true,
        }],
        bases: vec![BaseFact {
            run_id: "run1".into(),
            label: "Run".into(),
            base_ref: "main".into(),
            checkpoint_base: Some("abc1234".into()),
            resolved: Some("abc1234def".into()),
        }],
    };
    assert!(compute_drift(&facts).is_empty());
}

#[test]
fn a_spec_edit_stales_spec_plan_and_task_approvals() {
    let mut s = approved_spec();
    s.disk_hash = Some(h('c'));
    s.approved_hash = None; // SC-06 superseded it on re-index.
    let items = compute_drift(&DriftFacts {
        spec: Some(s),
        tasks: vec![
            task(),
            TaskFacts {
                spec_mode: false,
                ..task()
            },
        ],
        ..Default::default()
    });
    assert_eq!(
        reasons(&items),
        vec![
            (
                DriftEntity::Spec,
                reason::REQUIREMENTS_CHANGED,
                Remediation::ReApprove
            ),
            (
                DriftEntity::Plan,
                reason::REQUIREMENTS_CHANGED,
                Remediation::ReApprove
            ),
            (
                DriftEntity::Task,
                reason::REQUIREMENTS_CHANGED,
                Remediation::ReApprove
            ),
        ],
        "direct-mode tasks have no gate to stale"
    );
}

#[test]
fn a_plan_edit_stales_the_plan_and_task_approvals_only() {
    let mut s = approved_spec();
    s.plan.as_mut().unwrap().disk_hash = Some(h('d'));
    let items = compute_drift(&DriftFacts {
        spec: Some(s),
        tasks: vec![task()],
        ..Default::default()
    });
    assert_eq!(
        reasons(&items),
        vec![
            (
                DriftEntity::Plan,
                reason::PLAN_CHANGED,
                Remediation::ReApprove
            ),
            (
                DriftEntity::Task,
                reason::PLAN_CHANGED,
                Remediation::ReApprove
            ),
        ]
    );
}

#[test]
fn never_approved_specs_and_plans_are_not_drift() {
    let s = SpecFacts {
        ever_approved: false,
        approved_hash: None,
        plan: Some(PlanFacts {
            ever_approved: false,
            approved: None,
            ..Default::default()
        }),
        ..approved_spec()
    };
    let items = compute_drift(&DriftFacts {
        spec: Some(s),
        tasks: vec![task()],
        ..Default::default()
    });
    assert!(items.is_empty(), "{items:?}");
}

#[test]
fn source_changes_stale_evidence_and_reviews() {
    let tree = |id: &str, rec: Option<&str>, now: Option<&str>, spec_current: bool| TreeFact {
        id: id.into(),
        label: id.into(),
        recorded_tree: rec.map(Into::into),
        current_tree: now.map(Into::into),
        spec_current,
    };
    let items = compute_drift(&DriftFacts {
        evidence: vec![
            tree("e-changed", Some("t1"), Some("t2"), true),
            tree("e-gone", Some("t1"), None, true),
            tree("e-old-spec", Some("t1"), Some("t1"), false),
            tree("e-fresh", Some("t1"), Some("t1"), true),
        ],
        reviews: vec![
            tree("r-outdated", Some("t1"), Some("t9"), true),
            tree("r-unknown", None, Some("t9"), true),
        ],
        ..Default::default()
    });
    let got: Vec<(&str, &str, Remediation)> = items
        .iter()
        .map(|i| (i.id.as_str(), i.reason.as_str(), i.remediation))
        .collect();
    assert_eq!(
        got,
        vec![
            (
                "e-changed",
                reason::SOURCE_CHANGED,
                Remediation::ReRunValidation
            ),
            (
                "e-gone",
                reason::SOURCE_UNKNOWN,
                Remediation::ReRunValidation
            ),
            (
                "e-old-spec",
                reason::REQUIREMENTS_CHANGED,
                Remediation::ReRunValidation
            ),
            ("r-outdated", reason::SOURCE_CHANGED, Remediation::ReReview),
            ("r-unknown", reason::SOURCE_UNKNOWN, Remediation::ReReview),
        ]
    );
}

#[test]
fn a_moved_base_ref_stales_diff_reviews_and_unknown_bases_are_stale() {
    let base = |id: &str, cp: Option<&str>, now: Option<&str>| BaseFact {
        run_id: id.into(),
        label: id.into(),
        base_ref: "main".into(),
        checkpoint_base: cp.map(Into::into),
        resolved: now.map(Into::into),
    };
    let items = compute_drift(&DriftFacts {
        bases: vec![
            base("moved", Some("aaaa111"), Some("bbbb222")),
            base("same", Some("aaaa111"), Some("aaaa111ffff")),
            base("unresolvable", Some("aaaa111"), None),
            base("no-checkpoint", None, Some("aaaa111")),
        ],
        ..Default::default()
    });
    let got: Vec<(&str, &str)> = items
        .iter()
        .map(|i| (i.id.as_str(), i.reason.as_str()))
        .collect();
    assert_eq!(
        got,
        vec![
            ("moved", reason::BASE_CHANGED),
            ("unresolvable", reason::BASE_UNKNOWN),
            ("no-checkpoint", reason::BASE_UNKNOWN),
        ]
    );
    assert!(items.iter().all(|i| i.remediation == Remediation::ReReview));
}

#[test]
fn a_missing_spec_file_is_conservatively_stale() {
    let mut s = approved_spec();
    s.disk_hash = None;
    s.approved_hash = None;
    s.plan = None;
    let items = compute_drift(&DriftFacts {
        spec: Some(s),
        ..Default::default()
    });
    assert_eq!(
        reasons(&items),
        vec![(
            DriftEntity::Spec,
            reason::SPEC_MISSING,
            Remediation::ReApprove
        )]
    );
}
