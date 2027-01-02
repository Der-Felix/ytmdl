//! Job and item state machines. Stored names match the SQL constraints.

macro_rules! states {
    ($name:ident { $($state:ident => $wire:literal),+ $(,)? }) => {
        /// Ordered as the pipeline runs.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
        pub enum $name { $($state),+ }
        impl $name {
            pub fn as_str(self) -> &'static str {
                match self { $(Self::$state => $wire),+ }
            }
            pub fn from_wire(value: &str) -> Option<Self> {
                match value { $($wire => Some(Self::$state),)+ _ => None }
            }
        }
    };
}
states! { Status {
    Queued => "queued",
    ResolvingArtist => "resolving_artist",
    ResolvingReleases => "resolving_releases",
    ResolvingTracks => "resolving_tracks",
    Deduplicating => "deduplicating",
    Matching => "matching",
    Downloading => "downloading",
    Tagging => "tagging",
    Finalizing => "finalizing",
    RetryWait => "retry_wait",
    WaitingStorage => "waiting_for_storage",
    WaitingSpace => "waiting_for_space",
    Completed => "completed",
    Failed => "failed",
    Cancelled => "cancelled",
} }
states! { ItemStatus {
    Pending => "pending",
    Matching => "matching",
    Downloading => "downloading",
    Tagging => "tagging",
    Finalizing => "finalizing",
    RetryWait => "retry_wait",
    WaitingStorage => "waiting_for_storage",
    WaitingSpace => "waiting_for_space",
    Completed => "completed",
    Failed => "failed",
    Skipped => "skipped",
    Cancelled => "cancelled",
} }

impl Status {
    pub fn terminal(self) -> bool {
        self >= Self::Completed
    }
    /// Jobs only move forward, except inside the resolving and the processing
    /// phase, where a restart or parallel items may step back.
    pub fn can_become(self, next: Self) -> bool {
        let resolving = Self::ResolvingArtist..=Self::Deduplicating;
        let processing = Self::Matching..=Self::WaitingSpace;
        self == next
            || !self.terminal()
                && (next > self
                    || (resolving.contains(&self) && resolving.contains(&next))
                    || (processing.contains(&self) && processing.contains(&next)))
    }
}
impl ItemStatus {
    pub fn terminal(self) -> bool {
        self >= Self::Completed
    }
}

/// Aggregate state of a job with the error it inherits from its items.
pub(super) fn derive<'a>(
    items: impl Iterator<Item = (ItemStatus, &'a str, &'a str)> + Clone,
) -> (Status, &'a str, &'a str) {
    use ItemStatus::*;
    let any = |status| items.clone().any(|(s, ..)| s == status);
    let all = |status| items.clone().all(|(s, ..)| s == status);
    if items.clone().next().is_none() {
        return (Status::Queued, "", "");
    }
    if items.clone().all(|(s, ..)| s.terminal()) {
        if any(Completed) || all(Skipped) {
            return (Status::Completed, "", "");
        }
        if all(Cancelled) {
            return (Status::Cancelled, "", "");
        }
        let (_, code, message) = items
            .clone()
            .find(|(s, ..)| *s == Failed)
            .unwrap_or((Failed, "", ""));
        return (
            Status::Failed,
            if code.is_empty() {
                "DOWNLOAD_FAILED"
            } else {
                code
            },
            if message.is_empty() {
                "All tracks in this job failed."
            } else {
                message
            },
        );
    }
    for (item, job) in [
        (Downloading, Status::Downloading),
        (Matching, Status::Matching),
        (Tagging, Status::Tagging),
        (Finalizing, Status::Finalizing),
        (WaitingStorage, Status::WaitingStorage),
        (WaitingSpace, Status::WaitingSpace),
    ] {
        if any(item) {
            return (job, "", "");
        }
    }
    if !any(RetryWait) {
        return (Status::Queued, "", "");
    }
    // Name the session only when nothing else could move.
    let mut open = items.filter(|(s, ..)| !s.terminal());
    let message = open.clone().map(|(.., m)| m).find(|m| !m.is_empty());
    if open.all(|(_, code, _)| code == "SESSION_UNAVAILABLE") {
        return (
            Status::RetryWait,
            "SESSION_UNAVAILABLE",
            message.unwrap_or("Provider vorübergehend nicht verfügbar"),
        );
    }
    (Status::RetryWait, "", "")
}

#[cfg(test)]
mod tests {
    use super::*;
    fn derived(items: &[(ItemStatus, &'static str)]) -> (Status, &'static str) {
        let (status, code, _) = derive(items.iter().map(|(s, c)| (*s, *c, "")));
        (status, code)
    }
    #[test]
    fn jobs_move_forward() {
        assert!(Status::Queued.can_become(Status::Matching));
        assert!(Status::Downloading.can_become(Status::Matching));
        assert!(Status::Deduplicating.can_become(Status::ResolvingArtist));
        assert!(!Status::Matching.can_become(Status::Queued));
        assert!(!Status::Matching.can_become(Status::ResolvingTracks));
        assert!(!Status::Cancelled.can_become(Status::Completed));
        assert!(Status::RetryWait.can_become(Status::Failed));
    }
    #[test]
    fn job_state_from_items() {
        use ItemStatus::*;
        assert_eq!(derived(&[]).0, Status::Queued);
        assert_eq!(
            derived(&[(Completed, ""), (Failed, "X")]).0,
            Status::Completed
        );
        assert_eq!(
            derived(&[(Skipped, ""), (Skipped, "")]).0,
            Status::Completed
        );
        assert_eq!(derived(&[(Cancelled, "")]).0, Status::Cancelled);
        assert_eq!(
            derived(&[(Cancelled, ""), (Failed, "X")]),
            (Status::Failed, "X")
        );
        assert_eq!(
            derived(&[(Matching, ""), (Downloading, "")]).0,
            Status::Downloading
        );
        assert_eq!(derived(&[(Pending, ""), (Completed, "")]).0, Status::Queued);
        let wait = (RetryWait, "SESSION_UNAVAILABLE");
        assert_eq!(
            derived(&[wait, (Failed, "X")]),
            (Status::RetryWait, "SESSION_UNAVAILABLE")
        );
        assert_eq!(derived(&[wait, (Pending, "")]), (Status::RetryWait, ""));
    }
}
