// SPDX-License-Identifier: MPL-2.0
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Performance bound in the unit the caller enforces.
//!
//! A bound is derived offline from retained raw samples: the
//! statistic (the maximum sample) scaled by the multiplier and
//! rounded up, in the bound's declared unit. An observation is
//! admitted only when the caller enforces the same unit the
//! bound was derived in and the observation, expressed in that
//! unit, does not exceed the derived limit. A bound displayed in
//! whole milliseconds and a caller enforcing nanoseconds can
//! legitimately give different answers at the edge, so the unit
//! is part of the bound's identity, not a display choice.

use crate::ConformanceError;

/// Unit a performance bound is derived and enforced in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoundUnit {
    /// Nanoseconds; the authoritative unit of the retained fixture.
    Nanoseconds,
    /// Whole milliseconds.
    Milliseconds,
}

impl BoundUnit {
    /// Nanoseconds per one unit.
    const fn ns_per_unit(self) -> u128 {
        match self {
            Self::Nanoseconds => 1,
            Self::Milliseconds => 1_000_000,
        }
    }
}

/// Refusal for a performance claim whose enforced unit differs
/// from the bound's declared unit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnitMismatch {
    /// Unit the bound was derived in.
    pub bound_unit: BoundUnit,
    /// Unit the caller enforces.
    pub enforced_unit: BoundUnit,
}

/// One performance bound over retained raw samples.
///
/// Samples are expressed in `unit`. The statistic is the
/// maximum sample; the multiplier is `multiplier_num` per
/// `multiplier_den` (the retained fixture uses 115/100).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PerformanceBound {
    /// Workload the samples measure.
    pub workload: String,
    /// Raw successful samples, in `unit`.
    pub samples: Vec<u128>,
    /// Statistic: the maximum sample.
    pub statistic_max: bool,
    /// Multiplier numerator.
    pub multiplier_num: u128,
    /// Multiplier denominator.
    pub multiplier_den: u128,
    /// Declared unit of the samples and of the derived limit.
    pub unit: BoundUnit,
    /// Actual invocation profile the samples were taken under.
    pub profile: String,
}

impl PerformanceBound {
    /// Derives the limit in the bound's declared unit:
    /// `ceil(max(sample) * multiplier_num / multiplier_den)`.
    ///
    /// Refuses an empty sample set, a zero denominator, a bound
    /// whose statistic is not the maximum, or an overflowing
    /// derivation.
    pub fn derive_limit(&self) -> Result<u128, ConformanceError> {
        if self.samples.is_empty() {
            return Err(ConformanceError::BoundExceeded("empty-performance-samples"));
        }
        if self.multiplier_den == 0 {
            return Err(ConformanceError::BoundExceeded(
                "zero-multiplier-denominator",
            ));
        }
        if !self.statistic_max {
            return Err(ConformanceError::BoundExceeded("unsupported-statistic"));
        }
        let max = *self.samples.iter().max().expect("non-empty samples");
        let scaled =
            max.checked_mul(self.multiplier_num)
                .ok_or(ConformanceError::BoundExceeded(
                    "performance-limit-overflow",
                ))?;
        Ok(scaled.div_ceil(self.multiplier_den))
    }

    /// Whether `observation` in the bound's declared unit is
    /// inside the derived limit. The boundary is inclusive:
    /// an observation at the limit passes, one tick above fails.
    /// An overflowing derivation admits nothing.
    pub fn within(&self, observation: u128) -> bool {
        self.derive_limit().is_ok_and(|limit| observation <= limit)
    }

    /// Admits an observation given in nanoseconds under the
    /// unit the caller enforces.
    ///
    /// Refuses with [`UnitMismatch`] when the enforced unit
    /// differs from the bound's declared unit, even when the
    /// observation would pass under a unit conversion. When the
    /// enforced unit is milliseconds, the observation is rounded
    /// up to whole milliseconds before comparison, so a
    /// sub-millisecond excess cannot hide below the display
    /// resolution.
    pub fn admit(
        &self,
        observation_ns: u128,
        enforced_unit: BoundUnit,
    ) -> Result<bool, UnitMismatch> {
        if enforced_unit != self.unit {
            return Err(UnitMismatch {
                bound_unit: self.unit,
                enforced_unit,
            });
        }
        let observation = match enforced_unit {
            BoundUnit::Nanoseconds => observation_ns,
            BoundUnit::Milliseconds => {
                observation_ns.div_ceil(BoundUnit::Milliseconds.ns_per_unit())
            }
        };
        Ok(self.within(observation))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RETAINED_SAMPLES_NS: [u128; 5] = [
        21_591_208_778,
        21_897_900_999,
        22_033_422_777,
        22_151_309_619,
        21_845_743_608,
    ];

    fn retained_bound() -> PerformanceBound {
        PerformanceBound {
            workload: "cold-replay".to_owned(),
            samples: RETAINED_SAMPLES_NS.to_vec(),
            statistic_max: true,
            multiplier_num: 115,
            multiplier_den: 100,
            unit: BoundUnit::Nanoseconds,
            profile: "bwrap-ubuntu-worker".to_owned(),
        }
    }

    #[test]
    fn retained_fixture_rederives_the_limit_in_nanoseconds() {
        let bound = retained_bound();
        assert_eq!(bound.derive_limit(), Ok(25_474_006_062));
        assert!(bound.within(25_474_006_062));
        assert!(!bound.within(25_474_006_063));
        assert!(bound.within(22_151_309_619));
    }

    #[test]
    fn all_five_original_samples_pass_the_derived_limit() {
        let bound = retained_bound();
        assert!(bound.samples.iter().all(|sample| bound.within(*sample)));
    }

    #[test]
    fn admission_requires_the_callers_unit_to_match_the_bound() {
        let bound = retained_bound();
        // Inside the nanosecond limit, but a millisecond-enforcing
        // caller cannot use a nanosecond bound.
        assert_eq!(
            bound.admit(25_474_006_062, BoundUnit::Milliseconds),
            Err(UnitMismatch {
                bound_unit: BoundUnit::Nanoseconds,
                enforced_unit: BoundUnit::Milliseconds,
            })
        );
        assert_eq!(
            bound.admit(25_474_006_062, BoundUnit::Nanoseconds),
            Ok(true)
        );
        assert_eq!(
            bound.admit(25_474_006_063, BoundUnit::Nanoseconds),
            Ok(false)
        );
    }

    #[test]
    fn a_millisecond_bound_rounds_the_observation_up() {
        let bound = PerformanceBound {
            workload: "cold-replay".to_owned(),
            samples: vec![21_591, 21_897, 22_033, 22_151, 21_845],
            statistic_max: true,
            multiplier_num: 115,
            multiplier_den: 100,
            unit: BoundUnit::Milliseconds,
            profile: "bwrap-ubuntu-worker".to_owned(),
        };
        assert_eq!(bound.derive_limit(), Ok(25_474));
        assert_eq!(
            bound.admit(25_474_000_000, BoundUnit::Milliseconds),
            Ok(true)
        );
        // 500 ns over the whole-millisecond limit rounds up to
        // 25,475 ms and fails, where truncation would pass.
        assert_eq!(
            bound.admit(25_474_000_500, BoundUnit::Milliseconds),
            Ok(false)
        );
    }

    #[test]
    fn malformed_bounds_refuse_to_derive() {
        let mut bound = retained_bound();
        bound.samples.clear();
        assert!(matches!(
            bound.derive_limit(),
            Err(ConformanceError::BoundExceeded(_))
        ));
        assert!(!bound.within(0));

        let mut bound = retained_bound();
        bound.multiplier_den = 0;
        assert!(matches!(
            bound.derive_limit(),
            Err(ConformanceError::BoundExceeded(_))
        ));

        let mut bound = retained_bound();
        bound.statistic_max = false;
        assert!(matches!(
            bound.derive_limit(),
            Err(ConformanceError::BoundExceeded(_))
        ));

        let mut bound = retained_bound();
        bound.samples = vec![u128::MAX];
        assert!(matches!(
            bound.derive_limit(),
            Err(ConformanceError::BoundExceeded(_))
        ));
    }
}
