//! Deterministic policy resolution. These values become traffic limits only when
//! the engine acquires a scheduler permit before admitting payload.

use std::collections::BTreeSet;
use std::fmt;

pub use burstpeer_contracts::{Direction, RateLimit, Scope};

pub fn intersect_limits(left: RateLimit, right: RateLimit) -> RateLimit {
    match (left, right) {
        (RateLimit::Blocked, _) | (_, RateLimit::Blocked) => RateLimit::Blocked,
        (RateLimit::Unlimited, x) | (x, RateLimit::Unlimited) => x,
        (
            RateLimit::Limited {
                bytes_per_second: a,
                burst_bytes: ab,
            },
            RateLimit::Limited {
                bytes_per_second: b,
                burst_bytes: bb,
            },
        ) => RateLimit::Limited {
            bytes_per_second: a.min(b),
            burst_bytes: ab.min(bb),
        },
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PolicyError {
    InvalidRate,
    InvalidBurst,
    InvalidWeight,
    DuplicateSource(String),
    InvalidParameter(&'static str),
    RevisionConflict { expected: u64, actual: u64 },
}

impl fmt::Display for PolicyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for PolicyError {}

/// An optional field inherits; Unlimited is an explicit request to remove the
/// local cap. Neither removes a parent or a safety constraint.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IntentLayer {
    pub source: String,
    pub rate: Option<RateLimit>,
    pub weight: Option<u16>,
    pub force_queue: Option<bool>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Constraint {
    pub source: String,
    pub scope: Scope,
    pub rate: RateLimit,
    pub quota_remaining_bytes: Option<u64>,
    pub network_allowed: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ResolutionReason {
    Intent {
        source: String,
        rate: RateLimit,
    },
    Cap {
        source: String,
        scope: Scope,
        rate: RateLimit,
    },
    QuotaExhausted {
        source: String,
    },
    NetworkDenied {
        source: String,
    },
    QueueForced,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResolvedPolicy {
    pub revision: u64,
    pub direction: Direction,
    pub requested: RateLimit,
    pub effective: RateLimit,
    pub weight: u16,
    pub force_queue: bool,
    pub quota_remaining_bytes: Option<u64>,
    pub reasons: Vec<ResolutionReason>,
}

#[derive(Clone, Debug)]
pub struct PolicyResolver {
    revision: u64,
    default_rate: RateLimit,
    default_weight: u16,
}

impl PolicyResolver {
    pub fn new(
        revision: u64,
        default_rate: RateLimit,
        default_weight: u16,
    ) -> Result<Self, PolicyError> {
        validate_weight(default_weight)?;
        Ok(Self {
            revision,
            default_rate,
            default_weight,
        })
    }

    /// The caller orders intentions product -> profile -> user override. All
    /// rule/parent/resource restrictions belong in constraints, never intentions.
    pub fn resolve(
        &self,
        expected_revision: Option<u64>,
        direction: Direction,
        intentions: &[IntentLayer],
        constraints: &[Constraint],
    ) -> Result<ResolvedPolicy, PolicyError> {
        match expected_revision {
            Some(expected) if expected != self.revision => {
                return Err(PolicyError::RevisionConflict {
                    expected,
                    actual: self.revision,
                });
            }
            _ => {}
        }
        let mut requested = self.default_rate;
        let mut weight = self.default_weight;
        let mut force_queue = false;
        let mut reasons = Vec::new();
        let mut names = BTreeSet::new();
        for layer in intentions {
            if !names.insert(layer.source.clone()) {
                return Err(PolicyError::DuplicateSource(layer.source.clone()));
            }
            if let Some(rate) = layer.rate {
                requested = rate;
                reasons.push(ResolutionReason::Intent {
                    source: layer.source.clone(),
                    rate,
                });
            }
            if let Some(value) = layer.weight {
                validate_weight(value)?;
                weight = value;
            }
            if let Some(value) = layer.force_queue {
                force_queue = value;
            }
        }
        let mut effective = requested;
        let mut quota = None;
        // Stable ordering makes reasons reproducible independent of map traversal.
        let mut ordered: Vec<_> = constraints.iter().collect();
        ordered.sort_by(|a, b| (&a.scope, &a.source).cmp(&(&b.scope, &b.source)));
        let mut constraint_names = BTreeSet::new();
        for cap in ordered {
            if !constraint_names.insert((cap.scope.clone(), cap.source.clone())) {
                return Err(PolicyError::DuplicateSource(cap.source.clone()));
            }
            effective = intersect_limits(effective, cap.rate);
            reasons.push(ResolutionReason::Cap {
                source: cap.source.clone(),
                scope: cap.scope.clone(),
                rate: cap.rate,
            });
            if let Some(remaining) = cap.quota_remaining_bytes {
                quota = Some(quota.map_or(remaining, |old: u64| old.min(remaining)));
                if remaining == 0 {
                    effective = RateLimit::Blocked;
                    reasons.push(ResolutionReason::QuotaExhausted {
                        source: cap.source.clone(),
                    });
                }
            }
            if !cap.network_allowed {
                effective = RateLimit::Blocked;
                reasons.push(ResolutionReason::NetworkDenied {
                    source: cap.source.clone(),
                });
            }
        }
        if force_queue {
            reasons.push(ResolutionReason::QueueForced);
        }
        Ok(ResolvedPolicy {
            revision: self.revision,
            direction,
            requested,
            effective,
            weight,
            force_queue,
            quota_remaining_bytes: quota,
            reasons,
        })
    }
}

fn validate_weight(value: u16) -> Result<(), PolicyError> {
    if (1..=1024).contains(&value) {
        Ok(())
    } else {
        Err(PolicyError::InvalidWeight)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SeedingAction {
    Continue,
    Stop,
    RemoveFromQueue,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SeedingRule {
    /// Integer numerator/denominator avoids floating-point rounding in ratios.
    pub maximum_ratio: Option<(u64, u64)>,
    pub maximum_seed_seconds: Option<u64>,
    pub maximum_idle_seconds: Option<u64>,
    pub action: SeedingAction,
}

impl SeedingRule {
    pub fn evaluate(
        &self,
        uploaded: u64,
        downloaded: u64,
        seed_seconds: u64,
        idle_seconds: u64,
        whole_torrent_verified: bool,
    ) -> Result<SeedingAction, PolicyError> {
        if let Some((_, 0)) = self.maximum_ratio {
            return Err(PolicyError::InvalidParameter("ratio denominator"));
        }
        // A selected subset is not a full seed and cannot satisfy a seed rule.
        if !whole_torrent_verified {
            return Ok(SeedingAction::Continue);
        }
        let ratio_met = self.maximum_ratio.is_some_and(|(n, d)| {
            downloaded > 0 && (uploaded as u128) * (d as u128) >= (downloaded as u128) * (n as u128)
        });
        let time_met = self
            .maximum_seed_seconds
            .is_some_and(|limit| seed_seconds >= limit);
        let idle_met = self
            .maximum_idle_seconds
            .is_some_and(|limit| idle_seconds >= limit);
        Ok(if ratio_met || time_met || idle_met {
            self.action
        } else {
            SeedingAction::Continue
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ParameterDescriptor {
    pub name: &'static str,
    pub unit: &'static str,
    pub minimum: u64,
    pub maximum: u64,
    pub live: bool,
}

/// Registry for parameters actually consumed by these primitives. It does not
/// claim these are all parameters of the eventual torrent engine.
pub const PARAMETERS: &[ParameterDescriptor] = &[
    ParameterDescriptor {
        name: "rate.bytes_per_second",
        unit: "byte/s",
        minimum: 1,
        maximum: u64::MAX,
        live: true,
    },
    ParameterDescriptor {
        name: "rate.burst_bytes",
        unit: "byte",
        minimum: 1,
        maximum: u64::MAX,
        live: true,
    },
    ParameterDescriptor {
        name: "scheduler.weight",
        unit: "weight",
        minimum: 1,
        maximum: 1024,
        live: true,
    },
    ParameterDescriptor {
        name: "queue.max_bytes",
        unit: "byte",
        minimum: 0,
        maximum: u64::MAX,
        live: false,
    },
    ParameterDescriptor {
        name: "queue.max_messages",
        unit: "message",
        minimum: 0,
        maximum: usize::MAX as u64,
        live: false,
    },
    ParameterDescriptor {
        name: "picker.priority",
        unit: "priority",
        minimum: 0,
        maximum: 255,
        live: true,
    },
    ParameterDescriptor {
        name: "picker.endgame_duplicates",
        unit: "request",
        minimum: 1,
        maximum: 32,
        live: true,
    },
    ParameterDescriptor {
        name: "upload.regular_slots",
        unit: "peer",
        minimum: 0,
        maximum: 65535,
        live: true,
    },
    ParameterDescriptor {
        name: "upload.optimistic_slots",
        unit: "peer",
        minimum: 0,
        maximum: 1,
        live: true,
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    fn limited(rate: u64, burst: u64) -> RateLimit {
        RateLimit::limited(rate, burst).unwrap()
    }

    #[test]
    fn override_preserves_request_and_all_parent_caps() {
        let resolver = PolicyResolver::new(4, RateLimit::Unlimited, 1).unwrap();
        let intentions = vec![
            IntentLayer {
                source: "profile".into(),
                rate: Some(limited(100, 50)),
                weight: Some(3),
                force_queue: None,
            },
            IntentLayer {
                source: "user".into(),
                rate: Some(RateLimit::Unlimited),
                weight: None,
                force_queue: Some(true),
            },
        ];
        let caps = vec![
            Constraint {
                source: "session".into(),
                scope: Scope::Session,
                rate: limited(80, 60),
                quota_remaining_bytes: Some(30),
                network_allowed: true,
            },
            Constraint {
                source: "group2".into(),
                scope: Scope::Group(burstpeer_contracts::GroupId(2)),
                rate: limited(90, 20),
                quota_remaining_bytes: Some(50),
                network_allowed: true,
            },
        ];
        let result = resolver
            .resolve(Some(4), Direction::Upload, &intentions, &caps)
            .unwrap();
        assert_eq!(result.requested, RateLimit::Unlimited);
        assert_eq!(result.effective, limited(80, 20));
        assert_eq!(result.quota_remaining_bytes, Some(30));
        assert_eq!(result.weight, 3);
        assert!(result.force_queue);
    }

    #[test]
    fn force_queue_cannot_override_network_or_quota() {
        let resolver = PolicyResolver::new(0, RateLimit::Unlimited, 1).unwrap();
        for (remaining, network) in [(Some(0), true), (None, false)] {
            let result = resolver
                .resolve(
                    None,
                    Direction::Download,
                    &[IntentLayer {
                        source: "force".into(),
                        rate: None,
                        weight: None,
                        force_queue: Some(true),
                    }],
                    &[Constraint {
                        source: "constraint".into(),
                        scope: Scope::Session,
                        rate: RateLimit::Unlimited,
                        quota_remaining_bytes: remaining,
                        network_allowed: network,
                    }],
                )
                .unwrap();
            assert_eq!(result.effective, RateLimit::Blocked);
        }
    }

    #[test]
    fn resolution_order_and_validation_are_stable() {
        let resolver = PolicyResolver::new(8, RateLimit::Unlimited, 1).unwrap();
        let a = Constraint {
            source: "a".into(),
            scope: Scope::Group(burstpeer_contracts::GroupId(1)),
            rate: limited(10, 4),
            quota_remaining_bytes: None,
            network_allowed: true,
        };
        let b = Constraint {
            source: "b".into(),
            scope: Scope::Session,
            rate: limited(5, 9),
            quota_remaining_bytes: None,
            network_allowed: true,
        };
        assert_eq!(
            resolver.resolve(None, Direction::Upload, &[], &[a.clone(), b.clone()]),
            resolver.resolve(None, Direction::Upload, &[], &[b, a.clone()])
        );
        assert!(matches!(
            resolver.resolve(Some(7), Direction::Upload, &[], &[]),
            Err(PolicyError::RevisionConflict { .. })
        ));
        assert!(
            resolver
                .resolve(None, Direction::Upload, &[], &[a.clone(), a])
                .is_err()
        );
        assert!(RateLimit::limited(0, 1).is_err());
        assert!(RateLimit::limited(1, 0).is_err());
        assert!(PolicyResolver::new(0, RateLimit::Unlimited, 0).is_err());
    }

    #[test]
    fn ratio_uses_wide_math_and_requires_full_seed() {
        let rule = SeedingRule {
            maximum_ratio: Some((2, 1)),
            maximum_seed_seconds: None,
            maximum_idle_seconds: None,
            action: SeedingAction::Stop,
        };
        assert_eq!(
            rule.evaluate(20, 10, 0, 0, true).unwrap(),
            SeedingAction::Stop
        );
        assert_eq!(
            rule.evaluate(20, 10, 0, 0, false).unwrap(),
            SeedingAction::Continue
        );
        assert_eq!(
            rule.evaluate(u64::MAX, u64::MAX, 0, 0, true).unwrap(),
            SeedingAction::Continue
        );
        assert_eq!(
            rule.evaluate(20, 0, 0, 0, true).unwrap(),
            SeedingAction::Continue
        );
    }
}
