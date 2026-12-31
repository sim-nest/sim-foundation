use super::*;
use crate::{PhaseCheck, PhaseGateSpec};

fn scope(text: &str) -> CheckScopeId {
    CheckScopeId::from_text(text).unwrap()
}

fn subject(text: &str) -> CheckedSubjectId {
    CheckedSubjectId::from_text(text).unwrap()
}

fn receipt(text: &str) -> CheckerReceiptId {
    CheckerReceiptId::from_text(text).unwrap()
}

fn proof(
    checker: &str,
    scope_text: &str,
    subject_text: &str,
    revision: &str,
    sequence: u64,
) -> VerifiedPhaseProof {
    VerifiedPhaseProof {
        checker: checker.to_owned(),
        scope: scope(scope_text),
        subject: subject(subject_text),
        revision: revision.to_owned(),
        receipt: receipt(&format!("receipt/{checker}/{sequence}")),
        sequence,
    }
}

fn fixture() -> (PhaseGateSpec, PhaseCommission, Vec<VerifiedPhaseProof>) {
    let spec = PhaseGateSpec {
        phase: "phase/alpha".to_owned(),
        required: vec![
            PhaseCheck {
                checker: "freeze".to_owned(),
                scope: scope("scope/freeze"),
            },
            PhaseCheck {
                checker: "oracle".to_owned(),
                scope: scope("scope/oracle"),
            },
            PhaseCheck {
                checker: "review".to_owned(),
                scope: scope("scope/review"),
            },
            PhaseCheck {
                checker: "dispatch".to_owned(),
                scope: scope("scope/dispatch"),
            },
        ],
    };
    let commission = PhaseCommission {
        phase: "phase/alpha".to_owned(),
        revision: "contract/rev-7".to_owned(),
        candidate: subject("candidate/frozen-1"),
        ordered: vec![
            ("freeze".to_owned(), "dispatch".to_owned()),
            ("review".to_owned(), "dispatch".to_owned()),
        ],
    };
    let proofs = vec![
        proof(
            "freeze",
            "scope/freeze",
            "candidate/frozen-1",
            "contract/rev-7",
            1,
        ),
        proof(
            "oracle",
            "scope/oracle",
            "candidate/frozen-1",
            "contract/rev-7",
            2,
        ),
        proof(
            "review",
            "scope/review",
            "candidate/frozen-1",
            "contract/rev-7",
            3,
        ),
        proof(
            "dispatch",
            "scope/dispatch",
            "candidate/frozen-1",
            "contract/rev-7",
            4,
        ),
    ];
    (spec, commission, proofs)
}

#[test]
fn complete_correctly_ordered_fixture_closes_exactly_its_phase() {
    let (spec, commission, proofs) = fixture();
    assert_eq!(
        decide_phase(&spec, &commission, &proofs),
        Ok(PhaseDecision::Closed {
            phase: "phase/alpha".to_owned()
        })
    );
}

#[test]
fn dropping_one_owning_proof_opens_with_that_proof_named() {
    let (spec, commission, mut proofs) = fixture();
    proofs.remove(2); // review
    assert_eq!(
        decide_phase(&spec, &commission, &proofs),
        Ok(PhaseDecision::Open {
            phase: "phase/alpha".to_owned(),
            gaps: vec![PhaseGap::MissingProof {
                checker: "review".to_owned(),
                scope: scope("scope/review"),
            }],
        })
    );
}

#[test]
fn many_receipts_for_one_claim_do_not_cover_a_missing_owning_proof() {
    let (spec, commission, mut proofs) = fixture();
    proofs.remove(3); // dispatch
    for sequence in 10..76 {
        proofs.push(proof(
            "freeze",
            "scope/freeze",
            "candidate/frozen-1",
            "contract/rev-7",
            sequence,
        ));
    }
    assert_eq!(
        decide_phase(&spec, &commission, &proofs),
        Ok(PhaseDecision::Open {
            phase: "phase/alpha".to_owned(),
            gaps: vec![PhaseGap::MissingProof {
                checker: "dispatch".to_owned(),
                scope: scope("scope/dispatch"),
            }],
        })
    );
}

#[test]
fn wrong_scope_does_not_cover_the_required_tuple() {
    let (spec, commission, mut proofs) = fixture();
    proofs[1].scope = scope("scope/other");
    assert_eq!(
        decide_phase(&spec, &commission, &proofs),
        Ok(PhaseDecision::Open {
            phase: "phase/alpha".to_owned(),
            gaps: vec![PhaseGap::MissingProof {
                checker: "oracle".to_owned(),
                scope: scope("scope/oracle"),
            }],
        })
    );
}

#[test]
fn wrong_candidate_and_wrong_revision_name_their_own_gaps() {
    let (spec, commission, mut proofs) = fixture();
    proofs[1].subject = subject("candidate/other");
    assert_eq!(
        decide_phase(&spec, &commission, &proofs),
        Ok(PhaseDecision::Open {
            phase: "phase/alpha".to_owned(),
            gaps: vec![PhaseGap::WrongCandidate {
                checker: "oracle".to_owned(),
                expected: subject("candidate/frozen-1"),
                found: subject("candidate/other"),
            }],
        })
    );
    let (spec, commission, mut proofs) = fixture();
    proofs[1].revision = "contract/rev-6".to_owned();
    assert_eq!(
        decide_phase(&spec, &commission, &proofs),
        Ok(PhaseDecision::Open {
            phase: "phase/alpha".to_owned(),
            gaps: vec![PhaseGap::WrongRevision {
                checker: "oracle".to_owned(),
                expected: "contract/rev-7".to_owned(),
                found: "contract/rev-6".to_owned(),
            }],
        })
    );
}

#[test]
fn reversed_chronology_opens_with_the_chronology_failure_named() {
    let (spec, commission, mut proofs) = fixture();
    proofs[3].sequence = 0; // dispatch before freeze and review
    assert_eq!(
        decide_phase(&spec, &commission, &proofs),
        Ok(PhaseDecision::Open {
            phase: "phase/alpha".to_owned(),
            gaps: vec![
                PhaseGap::Chronology {
                    earlier: "freeze".to_owned(),
                    later: "dispatch".to_owned(),
                },
                PhaseGap::Chronology {
                    earlier: "review".to_owned(),
                    later: "dispatch".to_owned(),
                },
            ],
        })
    );
}

#[test]
fn chronology_uses_the_earliest_fully_matching_proof_not_slice_order() {
    // Freeze offered first at sequence 9, then again at 2; dispatch
    // at 5. First-match chronology would open (9 >= 5); the
    // earliest fully-matching freeze proof (2) closes.
    let (spec, commission, mut proofs) = fixture();
    proofs[0].sequence = 9;
    proofs.insert(
        1,
        proof(
            "freeze",
            "scope/freeze",
            "candidate/frozen-1",
            "contract/rev-7",
            2,
        ),
    );
    proofs[4].sequence = 5; // dispatch (was index 3, shifted by insert)
    assert_eq!(
        decide_phase(&spec, &commission, &proofs),
        Ok(PhaseDecision::Closed {
            phase: "phase/alpha".to_owned()
        })
    );
    // Conversely, an earliest dispatch proof at 1 must open the
    // phase even though a later dispatch proof at 10 follows a
    // freeze at 5: earliest freeze 5 >= earliest dispatch 1.
    let (spec, commission, mut proofs) = fixture();
    proofs[0].sequence = 5;
    proofs[3].sequence = 10;
    proofs.push(proof(
        "dispatch",
        "scope/dispatch",
        "candidate/frozen-1",
        "contract/rev-7",
        1,
    ));
    assert_eq!(
        decide_phase(&spec, &commission, &proofs),
        Ok(PhaseDecision::Open {
            phase: "phase/alpha".to_owned(),
            gaps: vec![
                PhaseGap::Chronology {
                    earlier: "freeze".to_owned(),
                    later: "dispatch".to_owned(),
                },
                PhaseGap::Chronology {
                    earlier: "review".to_owned(),
                    later: "dispatch".to_owned(),
                },
            ],
        })
    );
}

#[test]
fn a_checker_required_under_two_scopes_needs_a_proof_per_scope() {
    let (mut spec, commission, mut proofs) = fixture();
    spec.required.push(PhaseCheck {
        checker: "oracle".to_owned(),
        scope: scope("scope/oracle-extra"),
    });
    // Both oracle scopes covered: closes.
    proofs.push(proof(
        "oracle",
        "scope/oracle-extra",
        "candidate/frozen-1",
        "contract/rev-7",
        2,
    ));
    assert_eq!(
        decide_phase(&spec, &commission, &proofs),
        Ok(PhaseDecision::Closed {
            phase: "phase/alpha".to_owned()
        })
    );
    // Extra scope uncovered: only that tuple gaps.
    proofs.pop();
    assert_eq!(
        decide_phase(&spec, &commission, &proofs),
        Ok(PhaseDecision::Open {
            phase: "phase/alpha".to_owned(),
            gaps: vec![PhaseGap::MissingProof {
                checker: "oracle".to_owned(),
                scope: scope("scope/oracle-extra"),
            }],
        })
    );
}

#[test]
fn independent_defects_are_all_reported_not_masked_by_the_first() {
    let (spec, commission, mut proofs) = fixture();
    proofs.remove(1); // oracle missing; remaining: freeze, review, dispatch
    proofs[1].sequence = 3; // review after dispatch
    proofs[2].sequence = 2; // dispatch
    let decision = decide_phase(&spec, &commission, &proofs).unwrap();
    let PhaseDecision::Open { gaps, .. } = decision else {
        panic!("expected open decision");
    };
    assert!(gaps.contains(&PhaseGap::MissingProof {
        checker: "oracle".to_owned(),
        scope: scope("scope/oracle"),
    }));
    assert!(gaps.contains(&PhaseGap::Chronology {
        earlier: "review".to_owned(),
        later: "dispatch".to_owned(),
    }));
    assert_eq!(gaps.len(), 2);
}

#[test]
fn a_commission_for_another_phase_is_refused() {
    let (spec, mut commission, proofs) = fixture();
    commission.phase = "phase/beta".to_owned();
    assert_eq!(
        decide_phase(&spec, &commission, &proofs),
        Err(ConformanceError::WrongProducingPhase)
    );
}

#[test]
fn malformed_gates_are_refused() {
    let (spec, commission, proofs) = fixture();
    let mut empty = spec.clone();
    empty.required.clear();
    assert!(matches!(
        decide_phase(&empty, &commission, &proofs),
        Err(ConformanceError::BoundExceeded(_))
    ));
    let mut duplicated = spec.clone();
    duplicated.required.push(duplicated.required[0].clone());
    assert!(matches!(
        decide_phase(&duplicated, &commission, &proofs),
        Err(ConformanceError::DuplicateField(_))
    ));
    let (spec, mut commission, proofs) = fixture();
    commission
        .ordered
        .push(("ghost".to_owned(), "dispatch".to_owned()));
    assert_eq!(
        decide_phase(&spec, &commission, &proofs),
        Err(ConformanceError::MissingSurface("ghost".to_owned()))
    );
}

fn current(_: &CheckerReceiptId) -> RevocationStatus {
    RevocationStatus::Current
}

#[test]
fn status_view_applies_every_claim_and_is_a_cold_read() {
    let (spec, commission, proofs) = fixture();
    let first = phase_status(&spec, &commission, &proofs, current).unwrap();
    let second = phase_status(&spec, &commission, &proofs, current).unwrap();
    assert_eq!(first, second);
    assert_eq!(first.phase, "phase/alpha");
    assert_eq!(first.claims.len(), 4);
    assert!(
        first
            .claims
            .iter()
            .all(|claim| matches!(claim.coverage, ClaimCoverage::Applies { .. }))
    );
    assert_eq!(
        first.decision,
        PhaseDecision::Closed {
            phase: "phase/alpha".to_owned()
        }
    );
}

#[test]
fn revoking_one_receipt_loses_only_that_claims_coverage() {
    let (spec, commission, proofs) = fixture();
    let revoked = receipt("receipt/review/3");
    let status = phase_status(&spec, &commission, &proofs, |id| {
        if *id == revoked {
            RevocationStatus::Revoked
        } else {
            RevocationStatus::Current
        }
    })
    .unwrap();
    assert_eq!(
        status.claims[2],
        ClaimStatus {
            checker: "review".to_owned(),
            scope: scope("scope/review"),
            coverage: ClaimCoverage::LostCoverage(PhaseGap::RevokedProof {
                checker: "review".to_owned(),
                receipt: revoked.clone(),
            }),
        }
    );
    assert!(status.claims.iter().enumerate().all(
        |(index, claim)| index == 2 || matches!(claim.coverage, ClaimCoverage::Applies { .. })
    ));
    assert_eq!(
        status.decision,
        PhaseDecision::Open {
            phase: "phase/alpha".to_owned(),
            gaps: vec![PhaseGap::RevokedProof {
                checker: "review".to_owned(),
                receipt: revoked,
            }],
        }
    );
}

#[test]
fn unknown_revocation_loses_coverage_without_affirming_it() {
    let (spec, commission, proofs) = fixture();
    let unknown = receipt("receipt/oracle/2");
    let status = phase_status(&spec, &commission, &proofs, |id| {
        if *id == unknown {
            RevocationStatus::Unknown
        } else {
            RevocationStatus::Current
        }
    })
    .unwrap();
    assert_eq!(
        status.claims[1].coverage,
        ClaimCoverage::LostCoverage(PhaseGap::UnknownRevocation {
            checker: "oracle".to_owned(),
            receipt: unknown,
        })
    );
    assert!(matches!(status.decision, PhaseDecision::Open { .. }));
}

#[test]
fn changing_only_one_claims_input_loses_only_that_claim() {
    let (spec, commission, mut proofs) = fixture();
    proofs[1].subject = subject("candidate/other");
    let status = phase_status(&spec, &commission, &proofs, current).unwrap();
    assert_eq!(
        status.claims[1].coverage,
        ClaimCoverage::LostCoverage(PhaseGap::WrongCandidate {
            checker: "oracle".to_owned(),
            expected: subject("candidate/frozen-1"),
            found: subject("candidate/other"),
        })
    );
    assert!(matches!(
        status.claims[2].coverage,
        ClaimCoverage::Applies { .. }
    ));
    assert!(matches!(
        status.claims[0].coverage,
        ClaimCoverage::Applies { .. }
    ));
}

#[test]
fn the_earliest_fully_matching_proof_governs_revocation() {
    let (spec, commission, mut proofs) = fixture();
    // Freeze: earliest (sequence 2) revoked, later duplicate
    // (sequence 9) current. The anchor governs: coverage lost.
    proofs[0].sequence = 9;
    proofs.insert(
        1,
        proof(
            "freeze",
            "scope/freeze",
            "candidate/frozen-1",
            "contract/rev-7",
            2,
        ),
    );
    let earliest = receipt("receipt/freeze/2");
    let status = phase_status(&spec, &commission, &proofs, |id| {
        if *id == earliest {
            RevocationStatus::Revoked
        } else {
            RevocationStatus::Current
        }
    })
    .unwrap();
    assert_eq!(
        status.claims[0].coverage,
        ClaimCoverage::LostCoverage(PhaseGap::RevokedProof {
            checker: "freeze".to_owned(),
            receipt: earliest.clone(),
        })
    );
    // Swapped: earliest current, later duplicate revoked - applies.
    let status = phase_status(&spec, &commission, &proofs, |id| {
        if *id == receipt("receipt/freeze/9") {
            RevocationStatus::Revoked
        } else {
            RevocationStatus::Current
        }
    })
    .unwrap();
    assert_eq!(
        status.claims[0].coverage,
        ClaimCoverage::Applies {
            receipt: earliest.clone(),
        }
    );
    assert_eq!(
        status.decision,
        PhaseDecision::Closed {
            phase: "phase/alpha".to_owned()
        }
    );
}

fn claim_status<'a>(status: &'a PhaseStatus, checker: &str) -> &'a ClaimCoverage {
    &status
        .claims
        .iter()
        .find(|claim| claim.checker == checker)
        .unwrap_or_else(|| panic!("missing claim {checker}"))
        .coverage
}

fn applies(status: &PhaseStatus, checker: &str) -> bool {
    matches!(claim_status(status, checker), ClaimCoverage::Applies { .. })
}

fn twenty_five() -> (PhaseGateSpec, PhaseCommission, Vec<VerifiedPhaseProof>) {
    let required = (1..=25)
        .map(|number| PhaseCheck {
            checker: format!("claim-{number}"),
            scope: scope(&format!("scope/claim-{number}")),
        })
        .collect();
    let spec = PhaseGateSpec {
        phase: "phase/closure".to_owned(),
        required,
    };
    let commission = PhaseCommission {
        phase: "phase/closure".to_owned(),
        revision: "contract/rev-9".to_owned(),
        candidate: subject("candidate/frozen-9"),
        ordered: vec![
            ("claim-1".to_owned(), "claim-25".to_owned()),
            ("claim-2".to_owned(), "claim-25".to_owned()),
        ],
    };
    let proofs = (1..=25)
        .map(|number| {
            proof(
                &format!("claim-{number}"),
                &format!("scope/claim-{number}"),
                "candidate/frozen-9",
                "contract/rev-9",
                number as u64,
            )
        })
        .collect();
    (spec, commission, proofs)
}

fn evaluate_status(
    spec: &PhaseGateSpec,
    commission: &PhaseCommission,
    proofs: &[VerifiedPhaseProof],
) -> PhaseStatus {
    phase_status(spec, commission, proofs, |_| RevocationStatus::Current).expect("status")
}

#[test]
fn claim_25_sees_actual_support_records() {
    // Healthy control: all 24 admissions retained and
    // claim 25's own record present - the phase closes.
    let (spec, commission, proofs) = twenty_five();
    let status = evaluate_status(&spec, &commission, &proofs);
    assert_eq!(
        status.decision,
        PhaseDecision::Closed {
            phase: "phase/closure".to_owned()
        }
    );
    assert!(applies(&status, "claim-25"));
    // Zero support records: no claim applies.
    let status = evaluate_status(&spec, &commission, &[]);
    assert!(matches!(status.decision, PhaseDecision::Open { .. }));
    assert!(
        status
            .claims
            .iter()
            .all(|claim| !matches!(claim.coverage, ClaimCoverage::Applies { .. }))
    );
    // One support record: only its claim applies.
    let status = evaluate_status(&spec, &commission, &proofs[24..]);
    assert!(applies(&status, "claim-25"));
    assert!(!applies(&status, "claim-1"));
    // Missing record: claim 2 drops out, the other
    // 24 - including claim 25 - still apply.
    let proofs: Vec<_> = proofs
        .iter()
        .filter(|proof| proof.checker != "claim-2")
        .cloned()
        .collect();
    let status = evaluate_status(&spec, &commission, &proofs);
    assert!(matches!(
        claim_status(&status, "claim-2"),
        ClaimCoverage::LostCoverage(PhaseGap::MissingProof { .. })
    ));
    assert!(applies(&status, "claim-25"));
    assert_eq!(
        status
            .claims
            .iter()
            .filter(|claim| applies(&status, &claim.checker))
            .count(),
        24
    );
    // Support record changed only at claim 2: the
    // revision change revokes that claim's coverage
    // while the other 24 admissions are retained.
    let (spec, commission, mut proofs) = twenty_five();
    proofs[1].revision = "contract/rev-8".to_owned();
    let status = evaluate_status(&spec, &commission, &proofs);
    assert!(matches!(
        claim_status(&status, "claim-2"),
        ClaimCoverage::LostCoverage(PhaseGap::WrongRevision { .. })
    ));
    assert_eq!(
        status
            .claims
            .iter()
            .filter(|claim| applies(&status, &claim.checker))
            .count(),
        24
    );
    assert!(applies(&status, "claim-25"));
    // Cycle: ordering claim 2 both before and after
    // claim 25 cannot be satisfied by any sequence.
    let (spec, mut commission, proofs) = twenty_five();
    commission
        .ordered
        .push(("claim-25".to_owned(), "claim-2".to_owned()));
    let status = evaluate_status(&spec, &commission, &proofs);
    assert!(matches!(status.decision, PhaseDecision::Open { .. }));
    assert!(
        status
            .claims
            .iter()
            .all(|claim| applies(&status, &claim.checker))
    );
    assert!(
        status
            .claims
            .iter()
            .filter(|claim| !matches!(claim.coverage, ClaimCoverage::Applies { .. }))
            .count()
            == 0
    );
}
