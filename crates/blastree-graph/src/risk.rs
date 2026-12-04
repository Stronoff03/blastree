//! The deterministic risk score (SPEC §7.7). Integer arithmetic only.

use crate::model::{RiskAssessment, RiskBand, RiskInputs, RiskTerm, RiskTermKind};

/// Computes the score and its breakdown from counts.
pub fn risk_score(inputs: &RiskInputs) -> RiskAssessment {
    use RiskTermKind::*;
    let mut breakdown = Vec::new();
    let mut raw: i64 = 0;
    for (kind, count, each) in [
        (BreakingChange, inputs.breaking_changes, 25),
        (BehavioralChange, inputs.behavioral_changes, 8),
        (DirectCaller, inputs.direct_callers, 4),
        (IndirectCaller, inputs.indirect_callers, 2),
        (PossibleDirectCaller, inputs.possible_direct_callers, 2),
        (PossibleIndirectCaller, inputs.possible_indirect_callers, 1),
        (EntryPoint, inputs.entry_points, 10),
    ] {
        if count > 0 {
            let points = i64::from(count) * each;
            raw += points;
            breakdown.push(RiskTerm {
                kind,
                count,
                points: clamp(points),
            });
        }
    }
    let mut score = raw;
    if inputs.all_seeds_tested && inputs.seeds > 0 {
        score = raw * 85 / 100;
        breakdown.push(RiskTerm {
            kind: TestCoverage,
            count: inputs.seeds,
            points: clamp(score - raw),
        });
    }
    if score > 100 {
        breakdown.push(RiskTerm {
            kind: Cap,
            count: 1,
            points: clamp(100 - score),
        });
        score = 100;
    }
    let score = u8::try_from(score).unwrap_or(100);
    RiskAssessment {
        score,
        band: RiskBand::of(score),
        breakdown,
    }
}

fn clamp(value: i64) -> i32 {
    i32::try_from(value).unwrap_or(if value < 0 { i32::MIN } else { i32::MAX })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The worked example of SPEC §7.7.
    #[test]
    fn spec_example_scores_62() {
        let risk = risk_score(&RiskInputs {
            breaking_changes: 1,
            behavioral_changes: 2,
            direct_callers: 3,
            indirect_callers: 4,
            possible_direct_callers: 1,
            possible_indirect_callers: 0,
            entry_points: 1,
            seeds: 3,
            all_seeds_tested: true,
        });
        assert_eq!(risk.score, 62);
        assert_eq!(risk.band, RiskBand::Medium);
        let points: Vec<(RiskTermKind, i32)> =
            risk.breakdown.iter().map(|t| (t.kind, t.points)).collect();
        assert_eq!(
            points,
            [
                (RiskTermKind::BreakingChange, 25),
                (RiskTermKind::BehavioralChange, 16),
                (RiskTermKind::DirectCaller, 12),
                (RiskTermKind::IndirectCaller, 8),
                (RiskTermKind::PossibleDirectCaller, 2),
                (RiskTermKind::EntryPoint, 10),
                (RiskTermKind::TestCoverage, -11),
            ]
        );
    }

    #[test]
    fn caps_at_100_and_bands() {
        let risk = risk_score(&RiskInputs {
            breaking_changes: 5,
            ..RiskInputs::default()
        });
        assert_eq!((risk.score, risk.band), (100, RiskBand::High));
        assert_eq!(risk.breakdown.last().unwrap().points, -25);
        assert_eq!(risk_score(&RiskInputs::default()).score, 0);
        assert_eq!(RiskBand::of(29), RiskBand::Low);
        assert_eq!(RiskBand::of(30), RiskBand::Medium);
        assert_eq!(RiskBand::of(70), RiskBand::High);
    }
}
