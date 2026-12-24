// SPDX-License-Identifier: MPL-2.0
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Phase-closure decision: does admitted evidence close exactly one phase?
//!
//! The decision is pure data comparison. It takes the selected
//! [`PhaseGateSpec`] and a [`PhaseCommission`] independently of any
//! worker's list of successes, and matches each required
//! (checker, scope) tuple against admitted owner results on their exact
//! subject (frozen candidate), contract revision and chronology.
//! Every unmet obligation is reported, in specification order, so the
//! first refusal cannot mask the others. A count of receipts is not
//! coverage: only a proof matching the required tuple, candidate and
//! revision covers it.

use std::collections::{BTreeMap, BTreeSet};

use crate::{
    CheckScopeId, CheckedSubjectId, CheckerReceiptId, ConformanceError, PhaseCheck, PhaseGateSpec,
};

/// One admitted owner result offered for one required phase check.
///
/// Admission of the underlying proof (exact executable, input closure
/// and invocation) is the owner's business; this record carries only
/// the identities the closure decision compares.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedPhaseProof {
    /// Checker declaration this proof answers.
    pub checker: String,
    /// Exact checker scope of this proof.
    pub scope: CheckScopeId,
    /// Frozen candidate (subject) the proof was produced on.
    pub subject: CheckedSubjectId,
    /// Contract revision the proof answers.
    pub revision: String,
    /// Receipt that admitted this proof.
    pub receipt: CheckerReceiptId,
    /// Position in the commission chronology; lower is earlier.
    pub sequence: u64,
}

/// Commission identity a phase decision is bound to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PhaseCommission {
    /// Producing phase; must equal the gate spec's phase.
    pub phase: String,
    /// Contract revision every covering proof must answer.
    pub revision: String,
    /// Frozen candidate every covering proof must have run on.
    pub candidate: CheckedSubjectId,
    /// Chronology constraints as (earlier checker, later checker)
    /// pairs by checker name. The earlier checker's covering proof
    /// must have a strictly smaller `sequence` than the later
    /// checker's. Endpoints must be checkers required by the spec.
    pub ordered: Vec<(String, String)>,
}

/// One unmet obligation, with its reason and owning check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PhaseGap {
    /// No admitted proof matches the required (checker, scope) tuple.
    MissingProof {
        /// Required checker declaration.
        checker: String,
        /// Required exact scope.
        scope: CheckScopeId,
    },
    /// A proof matches the tuple but ran on a different candidate.
    WrongCandidate {
        /// Checker declaration of the offered proof.
        checker: String,
        /// Frozen candidate the commission requires.
        expected: CheckedSubjectId,
        /// Candidate the offered proof ran on.
        found: CheckedSubjectId,
    },
    /// A proof matches the tuple and candidate but answers a
    /// different contract revision.
    WrongRevision {
        /// Checker declaration of the offered proof.
        checker: String,
        /// Contract revision the commission requires.
        expected: String,
        /// Revision the offered proof answers.
        found: String,
    },
    /// A chronology constraint is violated: the earlier checker's
    /// covering proof is not strictly before the later checker's.
    Chronology {
        /// Checker that must come first.
        earlier: String,
        /// Checker that must come later.
        later: String,
    },
}

/// Closure decision for one phase against one commission.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PhaseDecision {
    /// Every required tuple is covered on the exact candidate and
    /// revision, and every chronology constraint holds. Closes
    /// exactly `phase` and no other phase.
    Closed {
        /// Phase this decision closes.
        phase: String,
    },
    /// The phase stays open. `gaps` names every unmet obligation in
    /// specification order, then chronology order; no gap is
    /// masked by an earlier one.
    Open {
        /// Phase this decision leaves open.
        phase: String,
        /// Every unmet obligation.
        gaps: Vec<PhaseGap>,
    },
}

/// Decides whether `proofs` close the phase declared by `spec`
/// under `commission`.
///
/// Refuses a commission for a different phase, an empty gate, a
/// duplicated required tuple, or a chronology endpoint the spec
/// does not require. Otherwise returns [`PhaseDecision::Closed`]
/// only when every required tuple is covered by a proof matching
/// checker, scope, frozen candidate and contract revision, and
/// every chronology pair is strictly ordered by `sequence`.
/// For a covered checker, chronology uses the earliest
/// fully-matching proof.
pub fn decide_phase(
    spec: &PhaseGateSpec,
    commission: &PhaseCommission,
    proofs: &[VerifiedPhaseProof],
) -> Result<PhaseDecision, ConformanceError> {
    if commission.phase != spec.phase {
        return Err(ConformanceError::WrongProducingPhase);
    }
    if spec.required.is_empty() {
        return Err(ConformanceError::BoundExceeded("empty-phase-gate"));
    }
    let mut seen: BTreeSet<(&str, &CheckScopeId)> = BTreeSet::new();
    for check in &spec.required {
        if !seen.insert((check.checker.as_str(), &check.scope)) {
            return Err(ConformanceError::DuplicateField(format!(
                "{}@{:?}",
                check.checker, check.scope
            )));
        }
    }
    let required_checkers: BTreeSet<&str> = spec
        .required
        .iter()
        .map(|check| check.checker.as_str())
        .collect();
    for (earlier, later) in &commission.ordered {
        for endpoint in [earlier, later] {
            if !required_checkers.contains(endpoint.as_str()) {
                return Err(ConformanceError::MissingSurface(endpoint.clone()));
            }
        }
    }

    let mut gaps: Vec<PhaseGap> = Vec::new();
    let mut earliest_covered: BTreeMap<&str, u64> = BTreeMap::new();
    for check in &spec.required {
        let matching: Vec<&VerifiedPhaseProof> = proofs
            .iter()
            .filter(|proof| proof.checker == check.checker && proof.scope == check.scope)
            .collect();
        // Chronology is judged by the earliest fully-matching proof,
        // not by slice order: a later duplicate offered first must not
        // move the check in time.
        let covering = matching
            .iter()
            .filter(|proof| {
                proof.subject == commission.candidate && proof.revision == commission.revision
            })
            .min_by_key(|proof| proof.sequence);
        let Some(covering) = covering else {
            gaps.push(mismatch_gap(check, &matching, commission));
            continue;
        };
        earliest_covered
            .entry(check.checker.as_str())
            .and_modify(|sequence| *sequence = (*sequence).min(covering.sequence))
            .or_insert(covering.sequence);
    }
    for (earlier, later) in &commission.ordered {
        // A chronology pair is judged only when both endpoints are
        // covered; an uncovered endpoint already reports its gap.
        if let (Some(earlier_sequence), Some(later_sequence)) = (
            earliest_covered.get(earlier.as_str()),
            earliest_covered.get(later.as_str()),
        ) && earlier_sequence >= later_sequence
        {
            gaps.push(PhaseGap::Chronology {
                earlier: earlier.clone(),
                later: later.clone(),
            });
        }
    }
    if gaps.is_empty() {
        Ok(PhaseDecision::Closed {
            phase: spec.phase.clone(),
        })
    } else {
        Ok(PhaseDecision::Open {
            phase: spec.phase.clone(),
            gaps,
        })
    }
}

fn mismatch_gap(
    check: &PhaseCheck,
    matching: &[&VerifiedPhaseProof],
    commission: &PhaseCommission,
) -> PhaseGap {
    if matching.is_empty() {
        return PhaseGap::MissingProof {
            checker: check.checker.clone(),
            scope: check.scope.clone(),
        };
    }
    if let Some(found) = matching
        .iter()
        .find(|proof| proof.subject == commission.candidate)
    {
        return PhaseGap::WrongRevision {
            checker: check.checker.clone(),
            expected: commission.revision.clone(),
            found: found.revision.clone(),
        };
    }
    PhaseGap::WrongCandidate {
        checker: check.checker.clone(),
        expected: commission.candidate.clone(),
        found: matching[0].subject.clone(),
    }
}

#[cfg(test)]
mod tests {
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
}
