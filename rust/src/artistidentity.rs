//! Identity evidence and deterministic choice among already proven duplicates.
use std::cmp::Reverse;

#[derive(Debug, PartialEq, Eq, Clone, Copy, PartialOrd, Ord)]
pub enum Evidence {
    Ambiguous,
    StrongCandidate,
    SubscriptionProven,
    ProvenProvenance,
    ExactSource,
}
impl Evidence {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ambiguous => "AMBIGUOUS",
            Self::StrongCandidate => "STRONG_CANDIDATE",
            Self::SubscriptionProven => "SUBSCRIPTION_PROVEN",
            Self::ProvenProvenance => "PROVEN_PROVENANCE",
            Self::ExactSource => "EXACT_SOURCE",
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub id: String,
    pub name: String,
    pub provider: String,
    pub source_id: String,
    pub source_kind: String,
    pub image_url: String,
    pub created_unix_nanos: i128,
    pub release_count: i64,
    pub track_count: i64,
    pub has_subscription: bool,
}

pub fn is_synthetic_source_id(source: &str) -> bool {
    let id = source.trim();
    id.is_empty() || id.starts_with("artist:")
}

impl Candidate {
    pub fn total_items(&self) -> i64 {
        self.release_count.wrapping_add(self.track_count)
    }
    pub fn is_synthetic(&self) -> bool {
        self.source_kind == "legacy_synthetic" || is_synthetic_source_id(&self.source_id)
    }
    pub fn classify(&self, other: &Self) -> Evidence {
        use Evidence::*;
        if !self.id.is_empty() && self.id == other.id {
            return ExactSource;
        }
        if self.provider != other.provider {
            return Ambiguous;
        }
        match (self.is_synthetic(), other.is_synthetic()) {
            (false, false) => {
                if !self.provider.is_empty() && self.source_id == other.source_id {
                    ExactSource
                } else {
                    Ambiguous
                }
            }
            (true, true) if self.source_id.is_empty() || self.source_id != other.source_id => {
                Ambiguous
            }
            _ if self.has_subscription || other.has_subscription => SubscriptionProven,
            _ => StrongCandidate,
        }
    }

    fn rank(&self) -> impl Ord + '_ {
        (
            self.has_subscription,
            !self.is_synthetic(),
            !self.image_url.trim().is_empty(),
            self.total_items(),
            Reverse(self.created_unix_nanos),
            Reverse(&self.id),
        )
    }
    pub fn is_better_than(&self, other: &Self) -> bool {
        self.rank() > other.rank()
    }
}

/// Callers must establish identity first. A ranking never authorizes a merge.
pub fn choose_winner(candidates: &[Candidate]) -> Option<(&Candidate, Vec<&Candidate>)> {
    if candidates.len() < 2 {
        return None;
    }
    let mut best = 0;
    for i in 1..candidates.len() {
        if candidates[i].is_better_than(&candidates[best]) {
            best = i;
        }
    }
    let rest = candidates[..best]
        .iter()
        .chain(&candidates[best + 1..])
        .collect();
    Some((&candidates[best], rest))
}
