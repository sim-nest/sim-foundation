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
    RevocationStatus,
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
    /// The earliest fully-matching proof's receipt is revoked, so
    /// the claim no longer applies even though a proof exists.
    RevokedProof {
        /// Checker declaration of the revoked proof.
        checker: String,
        /// Revoked receipt identity.
        receipt: CheckerReceiptId,
    },
    /// The earliest fully-matching proof's revocation status is
    /// unknown, so the claim's coverage cannot be affirmed.
    UnknownRevocation {
        /// Checker declaration of the proof.
        checker: String,
        /// Receipt whose revocation is unknown.
        receipt: CheckerReceiptId,
    },
}

/// Coverage of one required claim on the evidence cut.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClaimCoverage {
    /// A fully-matching proof applies on the exact candidate and
    /// revision, with current revocation when a revocation gate
    /// is consulted.
    Applies {
        /// Receipt of the earliest fully-matching proof.
        receipt: CheckerReceiptId,
    },
    /// The claim does not apply on this cut; the gap names why.
    LostCoverage(PhaseGap),
}

/// Status of one required (checker, scope) tuple.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClaimStatus {
    /// Required checker declaration.
    pub checker: String,
    /// Required exact scope.
    pub scope: CheckScopeId,
    /// Whether the claim applies on this evidence cut.
    pub coverage: ClaimCoverage,
}

/// Per-claim status view over the same evidence cut as a
/// [`decide_phase`] call, plus the decision that cut earns.
///
/// Pure over retained records: a cold read runs zero checks.
/// With a revocation gate, a claim whose earliest fully-matching
/// proof is revoked or unknown loses coverage, and the decision
/// opens with the corresponding gap.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PhaseStatus {
    /// Phase this view describes.
    pub phase: String,
    /// One status per required tuple, in specification order.
    pub claims: Vec<ClaimStatus>,
    /// Decision this evidence cut earns.
    pub decision: PhaseDecision,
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
    Ok(evaluate(spec, commission, proofs, None)?.decision)
}

/// Status view over the same evidence cut as [`decide_phase`],
/// with revocation consulted for each covering proof.
///
/// `revocation` is consulted only for the earliest fully-matching
/// proof of each tuple; a revoked or unknown receipt loses that
/// claim's coverage and opens the decision with the matching gap.
/// The view is pure over retained records: reading it runs zero
/// checks.
pub fn phase_status<F>(
    spec: &PhaseGateSpec,
    commission: &PhaseCommission,
    proofs: &[VerifiedPhaseProof],
    mut revocation: F,
) -> Result<PhaseStatus, ConformanceError>
where
    F: FnMut(&CheckerReceiptId) -> RevocationStatus,
{
    let evaluated = evaluate(
        spec,
        commission,
        proofs,
        Some(&mut revocation as &mut dyn FnMut(&CheckerReceiptId) -> RevocationStatus),
    )?;
    Ok(PhaseStatus {
        phase: spec.phase.clone(),
        claims: evaluated.claims,
        decision: evaluated.decision,
    })
}

struct Evaluated {
    claims: Vec<ClaimStatus>,
    decision: PhaseDecision,
}

fn evaluate(
    spec: &PhaseGateSpec,
    commission: &PhaseCommission,
    proofs: &[VerifiedPhaseProof],
    mut revocation: Option<&mut dyn FnMut(&CheckerReceiptId) -> RevocationStatus>,
) -> Result<Evaluated, ConformanceError> {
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
    let mut claims: Vec<ClaimStatus> = Vec::new();
    let mut earliest_covered: BTreeMap<&str, u64> = BTreeMap::new();
    for check in &spec.required {
        let matching: Vec<&VerifiedPhaseProof> = proofs
            .iter()
            .filter(|proof| proof.checker == check.checker && proof.scope == check.scope)
            .collect();
        // Chronology and revocation are judged by the earliest
        // fully-matching proof, not by slice order: a later
        // duplicate offered first must not move the check in time
        // or mask a revoked anchor.
        let covering = matching
            .iter()
            .filter(|proof| {
                proof.subject == commission.candidate && proof.revision == commission.revision
            })
            .min_by_key(|proof| proof.sequence);
        let Some(covering) = covering else {
            let gap = mismatch_gap(check, &matching, commission);
            gaps.push(gap.clone());
            claims.push(ClaimStatus {
                checker: check.checker.clone(),
                scope: check.scope.clone(),
                coverage: ClaimCoverage::LostCoverage(gap),
            });
            continue;
        };
        let revoked = revocation
            .as_deref_mut()
            .map(|oracle| oracle(&covering.receipt));
        let gap = match revoked {
            Some(RevocationStatus::Current) | None => None,
            Some(RevocationStatus::Revoked) => Some(PhaseGap::RevokedProof {
                checker: check.checker.clone(),
                receipt: covering.receipt.clone(),
            }),
            Some(RevocationStatus::Unknown) => Some(PhaseGap::UnknownRevocation {
                checker: check.checker.clone(),
                receipt: covering.receipt.clone(),
            }),
        };
        match gap {
            Some(gap) => {
                gaps.push(gap.clone());
                claims.push(ClaimStatus {
                    checker: check.checker.clone(),
                    scope: check.scope.clone(),
                    coverage: ClaimCoverage::LostCoverage(gap),
                });
            }
            None => {
                claims.push(ClaimStatus {
                    checker: check.checker.clone(),
                    scope: check.scope.clone(),
                    coverage: ClaimCoverage::Applies {
                        receipt: covering.receipt.clone(),
                    },
                });
                earliest_covered
                    .entry(check.checker.as_str())
                    .and_modify(|sequence| *sequence = (*sequence).min(covering.sequence))
                    .or_insert(covering.sequence);
            }
        }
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
    let decision = if gaps.is_empty() {
        PhaseDecision::Closed {
            phase: spec.phase.clone(),
        }
    } else {
        PhaseDecision::Open {
            phase: spec.phase.clone(),
            gaps,
        }
    };
    Ok(Evaluated { claims, decision })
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
#[path = "phase_decision_tests.rs"]
mod tests;
