//! Playback state of the offline page; the audio element follows it.
use super::store::blob_key;
use serde_json::Value;
use std::rc::Rc;
use yew::prelude::*;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Player {
    pub queue: Rc<Vec<Value>>,
    pub index: usize,
    /// What the user asked for; loading may still be under way.
    pub playing: bool,
    /// Changes whenever the current track has to be loaded (again).
    pub serial: u32,
    pub error: Option<String>,
}
pub enum Action {
    Album(Vec<Value>),
    Index(usize),
    Next,
    Previous,
    Restart,
    Toggle,
    Playing(bool),
    Error(String),
    /// Clears the queue when it holds one of these tracks.
    Forget(Vec<Value>),
}
impl Player {
    pub fn track(&self) -> Option<&Value> {
        self.queue.get(self.index)
    }
    pub fn is_last(&self) -> bool {
        self.index + 1 >= self.queue.len()
    }
}
impl Reducible for Player {
    type Action = Action;
    fn reduce(self: Rc<Self>, action: Action) -> Rc<Self> {
        let mut next = (*self).clone();
        let mut load = |index: usize| {
            next.index = index;
            next.playing = true;
            next.serial += 1;
            next.error = None;
        };
        match action {
            Action::Album(tracks) if !tracks.is_empty() => {
                load(0);
                next.queue = Rc::new(tracks);
            }
            Action::Index(index) if index < self.queue.len() => load(index),
            Action::Next if self.is_last() => next.playing = false,
            Action::Next => load(self.index + 1),
            Action::Previous if !self.queue.is_empty() => load(self.index.saturating_sub(1)),
            Action::Restart => next.playing = true,
            // A failed track is read again instead of resuming a broken source.
            Action::Toggle if self.error.is_some() => load(self.index),
            Action::Toggle => next.playing = !self.playing,
            Action::Playing(playing) => next.playing = playing,
            Action::Error(error) => {
                next.playing = false;
                next.error = Some(error);
            }
            Action::Forget(tracks)
                if self
                    .queue
                    .iter()
                    .any(|queued| tracks.iter().any(|t| blob_key(t) == blob_key(queued))) =>
            {
                next = Player {
                    serial: self.serial + 1,
                    ..Default::default()
                }
            }
            Action::Album(_) | Action::Index(_) | Action::Previous | Action::Forget(_) => {}
        }
        Rc::new(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn tracks(batch: &str) -> Vec<Value> {
        (0..3)
            .map(|i| json!({"offline_blob_key": format!("{batch}:{i}")}))
            .collect()
    }
    fn run(player: &Rc<Player>, action: Action) -> Rc<Player> {
        player.clone().reduce(action)
    }
    #[test]
    fn queue_moves_and_stops_at_its_ends() {
        let start = run(&Rc::default(), Action::Album(tracks("a")));
        assert!(start.playing && start.index == 0);
        let first = run(&start, Action::Previous);
        assert_eq!((first.index, first.serial), (0, start.serial + 1));
        let last = run(&start, Action::Index(2));
        let end = run(&last, Action::Next);
        assert_eq!(
            (end.index, end.playing, end.serial),
            (2, false, last.serial)
        );
        assert_eq!(run(&last, Action::Index(9)), last);
    }
    #[test]
    fn failed_track_is_loaded_again() {
        let start = run(&Rc::default(), Action::Album(tracks("a")));
        let failed = run(&start, Action::Error("weg".into()));
        assert!(!failed.playing);
        let retry = run(&failed, Action::Toggle);
        assert!(retry.playing && retry.error.is_none() && retry.serial > failed.serial);
    }
    #[test]
    fn removal_only_clears_its_own_queue() {
        let start = run(&Rc::default(), Action::Album(tracks("a")));
        assert_eq!(run(&start, Action::Forget(tracks("b"))), start);
        let gone = run(&start, Action::Forget(tracks("a")));
        assert!(gone.track().is_none() && !gone.playing && gone.serial > start.serial);
    }
}
