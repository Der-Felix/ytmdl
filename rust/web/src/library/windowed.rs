//! The rows of a long library list, held in blocks around what is on screen.
//!
//! The server hands out an index (total and the position of every `step`-th
//! row) and windows of rows behind a position. Only blocks near the visible
//! rows are requested and kept, never the whole list. One store belongs to one
//! set of filters and one order; late answers for another store are dropped.
use super::util::*;
use crate::api;
use gloo_timers::callback::Timeout;
use serde_json::Value;
use std::{
    cell::RefCell,
    collections::HashMap,
    rc::{Rc, Weak},
};
use wasm_bindgen_futures::spawn_local;
use yew::prelude::*;

const BLOCK: usize = 100;
const MAX_OFFSET: usize = 999;
const MAX_BLOCKS: usize = 30;
const OVERSCAN: usize = 30;
const SETTLE_MS: f64 = 120.0;
const MAX_WAIT_MS: f64 = 400.0;
/// The most titles a list puts into the queue.
pub const PLAY_CAP: usize = 500;

#[derive(Clone, PartialEq, Debug)]
pub struct Letter {
    pub letter: String,
    pub start: usize,
    pub count: usize,
}

#[derive(Default)]
struct Index {
    total: usize,
    step: usize,
    positions: Vec<String>,
    letters: Rc<Vec<Letter>>,
}

impl Index {
    fn of(v: &Value) -> Self {
        Self {
            total: n(v, "total") as usize,
            step: n(v, "step") as usize,
            positions: arr(v, "positions")
                .iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect(),
            letters: Rc::new(
                arr(v, "letters")
                    .iter()
                    .map(|l| Letter {
                        letter: s(l, "letter").into(),
                        start: n(l, "start") as usize,
                        count: n(l, "count") as usize,
                    })
                    .collect(),
            ),
        }
    }
}

enum Block {
    Loading(u64),
    Loaded(Vec<Item>),
    Failed,
}

#[derive(Default)]
struct Store {
    kind: &'static str,
    query: Params,
    blocks: HashMap<usize, Block>,
    /// Blocks from before a reload, each shown until its new version arrives.
    stale: HashMap<usize, Vec<Item>>,
    index: Option<Index>,
    error: Option<String>,
    first_rows: usize,
    range: (usize, usize),
    kept: Option<usize>,
    timer: Option<Timeout>,
    /// Since when the visible range has been moving.
    moving: Option<f64>,
    reloads: u8,
    reloading: bool,
    disposed: bool,
    serial: u64,
    /// The latest index request; it overtakes earlier ones.
    index_serial: u64,
    changed: Callback<()>,
}

impl Store {
    /// Where a row is for the server: a position and the rows to leave out.
    fn position(&self, row: usize) -> Option<(String, usize)> {
        let Some(index) = &self.index else {
            return (row < BLOCK).then(|| (String::new(), row));
        };
        let step = if index.step > 0 { index.step } else { 1000 };
        let (at, offset) = (row / step, row % step);
        let after = if at == 0 {
            String::new()
        } else {
            index.positions.get(at - 1)?.clone()
        };
        (offset <= MAX_OFFSET).then_some((after, offset))
    }
    fn expected(&self, block: usize) -> Option<usize> {
        self.index
            .as_ref()
            .map(|x| x.total.saturating_sub(block * BLOCK).min(BLOCK))
    }
    /// True when a block's answer matches the index.
    fn fits(&self, block: usize, rows: usize, more: bool) -> bool {
        let Some(index) = &self.index else {
            return true;
        };
        self.expected(block) == Some(rows) && !(more && block * BLOCK + rows >= index.total)
    }
    /// First and last block for the visible rows.
    fn wanted(&self) -> Option<(usize, usize)> {
        let total = self.index.as_ref()?.total;
        if total == 0 {
            return None;
        }
        let first = self.range.0.saturating_sub(OVERSCAN) / BLOCK;
        let last = ((self.range.1.max(1) - 1 + OVERSCAN) / BLOCK).min((total - 1) / BLOCK);
        (first <= last).then_some((first, last))
    }
    fn kept_block(&self) -> Option<usize> {
        let total = self.index.as_ref()?.total;
        self.kept.filter(|row| *row < total).map(|row| row / BLOCK)
    }
    fn evict(&mut self, first: usize, last: usize) {
        let kept = self.kept_block();
        let mut far: Vec<usize> = self
            .blocks
            .keys()
            .copied()
            .filter(|b| (*b < first || *b > last) && Some(*b) != kept)
            .collect();
        far.sort_by_key(|b| std::cmp::Reverse((2 * b).abs_diff(first + last)));
        let extra = self.blocks.len().saturating_sub(MAX_BLOCKS);
        for b in far.into_iter().take(extra) {
            self.blocks.remove(&b);
        }
    }
    fn row(&self, row: usize) -> Option<Item> {
        let (block, at) = (row / BLOCK, row % BLOCK);
        match self.blocks.get(&block) {
            Some(Block::Loaded(rows)) => rows.get(at).cloned(),
            _ => self.stale.get(&block)?.get(at).cloned(),
        }
    }
}

#[derive(Clone)]
pub struct List(Rc<RefCell<Store>>);

impl PartialEq for List {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl List {
    fn new(kind: &'static str, query: Params, initial: usize, changed: Callback<()>) -> Self {
        Self(Rc::new(RefCell::new(Store {
            kind,
            query,
            range: (initial, initial + 1),
            changed,
            ..Store::default()
        })))
    }
    fn start(&self) {
        self.load_index();
        // The first block needs no index, so the top shows as soon as it is there.
        if self.0.borrow().range.0 < BLOCK {
            self.request(0);
        }
    }
    fn dispose(&self) {
        let mut st = self.0.borrow_mut();
        st.disposed = true;
        st.timer = None;
        st.blocks.clear();
        st.stale.clear();
    }

    pub fn row(&self, row: usize) -> Option<Item> {
        self.0.borrow().row(row)
    }
    /// The block of this row failed.
    pub fn failed(&self, row: usize) -> bool {
        matches!(
            self.0.borrow().blocks.get(&(row / BLOCK)),
            Some(Block::Failed)
        )
    }
    /// The index is there, so the length is final.
    pub fn ready(&self) -> bool {
        self.0.borrow().index.is_some()
    }
    pub fn loading(&self) -> bool {
        let st = self.0.borrow();
        st.index.is_none() && st.error.is_none()
    }
    pub fn error(&self) -> Option<String> {
        self.0.borrow().error.clone()
    }
    pub fn count(&self) -> usize {
        let st = self.0.borrow();
        st.index.as_ref().map_or(st.first_rows, |x| x.total)
    }
    pub fn letters(&self) -> Rc<Vec<Letter>> {
        self.0
            .borrow()
            .index
            .as_ref()
            .map(|x| x.letters.clone())
            .unwrap_or_default()
    }

    /// The rows on screen; their blocks follow once scrolling pauses, but
    /// never later than MAX_WAIT_MS while it keeps moving.
    pub fn set_visible(&self, start: usize, end: usize) {
        let mut st = self.0.borrow_mut();
        let range = (start, end.max(start + 1));
        if st.disposed || st.range == range {
            return;
        }
        st.range = range;
        let now = js_sys::Date::now();
        let since = *st.moving.get_or_insert(now);
        let wait = SETTLE_MS.min(MAX_WAIT_MS - (now - since)).max(0.0);
        let list = Rc::downgrade(&self.0);
        st.timer = Some(Timeout::new(wait as u32, move || {
            if let Some(list) = list.upgrade().map(List) {
                list.0.borrow_mut().moving = None;
                list.ensure();
            }
        }));
    }
    /// Keeps the block of the focused row too.
    pub fn keep(&self, row: Option<usize>) {
        let missing = {
            let mut st = self.0.borrow_mut();
            st.kept = row;
            st.kept_block().is_some_and(|b| !st.blocks.contains_key(&b))
        };
        if missing {
            self.ensure();
        }
    }
    pub fn retry(&self) {
        let (error, index) = {
            let mut st = self.0.borrow_mut();
            st.reloads = 0;
            st.blocks.retain(|_, b| !matches!(b, Block::Failed));
            (st.error.take(), st.index.is_some())
        };
        match (error.is_some(), index) {
            (true, true) => self.reload(),
            (true, false) => {
                self.start();
                self.emit();
            }
            _ => self.ensure(),
        }
    }
    /// Loads the list anew after an edit or a deletion.
    pub fn refresh(&self) {
        self.0.borrow_mut().reloads = 0;
        self.reload();
    }
    /// The list changed underneath: index and blocks load anew, and the rows on
    /// screen stay until their new version arrives.
    fn reload(&self) {
        {
            let mut st = self.0.borrow_mut();
            if st.disposed {
                return;
            }
            for (b, block) in std::mem::take(&mut st.blocks) {
                if let Block::Loaded(rows) = block {
                    st.stale.insert(b, rows);
                }
            }
            st.error = None;
            st.reloading = true;
        }
        self.load_index();
        self.emit();
    }

    fn emit(&self) {
        let changed = {
            let st = self.0.borrow();
            if st.disposed {
                return;
            }
            st.changed.clone()
        };
        changed.emit(());
    }
    fn serial(&self) -> u64 {
        let mut st = self.0.borrow_mut();
        st.serial += 1;
        st.serial
    }

    fn load_index(&self) {
        let serial = self.serial();
        let path = {
            let st = self.0.borrow();
            st.query.to(&format!("/library/index/{}", st.kind))
        };
        let list: Weak<_> = Rc::downgrade(&self.0);
        self.0.borrow_mut().index_serial = serial;
        spawn_local(async move {
            let result = api::get(&path).await;
            let Some(list) = list.upgrade().map(List) else {
                return;
            };
            let changed = {
                let mut st = list.0.borrow_mut();
                if st.disposed || st.index_serial != serial {
                    return;
                }
                st.reloading = false;
                match result {
                    Ok(v) => {
                        st.index = Some(Index::of(&v));
                        let rows = match st.blocks.get(&0) {
                            Some(Block::Loaded(rows)) => Some(rows.len()),
                            _ => None,
                        };
                        rows.is_some_and(|rows| !st.fits(0, rows, false))
                    }
                    Err(e) => {
                        st.error = Some(e);
                        false
                    }
                }
            };
            if changed {
                list.changed_underneath()
            } else {
                list.ensure()
            }
        });
    }
    fn ensure(&self) {
        let missing = {
            let mut st = self.0.borrow_mut();
            if st.disposed || st.reloading {
                return;
            }
            let Some((first, last)) = st.wanted() else {
                st.stale.clear();
                drop(st);
                self.emit();
                return;
            };
            let kept = st.kept_block();
            st.stale
                .retain(|b, _| (first..=last).contains(b) || Some(*b) == kept);
            st.evict(first, last);
            (first..=last)
                .chain(kept)
                .filter(|b| !st.blocks.contains_key(b))
                .collect::<Vec<_>>()
        };
        for b in missing {
            if !self.0.borrow().reloading {
                self.request(b);
            }
        }
        self.emit();
    }

    fn window(&self, row: usize, limit: usize) -> Option<(String, bool)> {
        let st = self.0.borrow();
        let (after, offset) = st.position(row)?;
        let refusable = !after.is_empty();
        let mut query = st.query.clone();
        if offset > 0 {
            query.set("offset", &offset.to_string());
        }
        query.set("limit", &limit.to_string());
        // An empty position is the beginning and must be sent all the same.
        query.0.push(("after".into(), after));
        Some((query.to(&format!("/library/{}", st.kind)), refusable))
    }

    fn request(&self, block: usize) {
        let limit = self.0.borrow().expected(block).unwrap_or(BLOCK);
        if limit == 0 || self.0.borrow().blocks.contains_key(&block) {
            return;
        }
        let Some((path, refusable)) = self.window(block * BLOCK, limit) else {
            // The index has no position this far down: it is older than the list.
            self.changed_underneath();
            return;
        };
        let serial = self.serial();
        self.0
            .borrow_mut()
            .blocks
            .insert(block, Block::Loading(serial));
        let list = Rc::downgrade(&self.0);
        spawn_local(async move {
            let result = api::envelope(&path).await;
            let Some(list) = list.upgrade().map(List) else {
                return;
            };
            let changed = {
                let mut st = list.0.borrow_mut();
                if !matches!(st.blocks.get(&block), Some(Block::Loading(x)) if *x == serial) {
                    return;
                }
                match result {
                    Ok(mut answer) => {
                        let more = b(&answer["meta"], "has_more");
                        let rows = take_items(answer["data"].take());
                        if !st.fits(block, rows.len(), more) {
                            true
                        } else {
                            if block == 0 {
                                st.first_rows = rows.len();
                            }
                            st.stale.remove(&block);
                            st.blocks.insert(block, Block::Loaded(rows));
                            // Everything on screen agrees with the index again.
                            if st.wanted().is_some_and(|(a, z)| {
                                (a..=z).all(|b| matches!(st.blocks.get(&b), Some(Block::Loaded(_))))
                            }) {
                                st.reloads = 0;
                            }
                            false
                        }
                    }
                    Err(_) => {
                        // A position can be refused once the list changed; the
                        // answer's status is not known here, so it loads anew.
                        let again = refusable && st.reloads < 1;
                        st.blocks.insert(block, Block::Failed);
                        if !again {
                            st.stale.remove(&block);
                        }
                        again
                    }
                }
            };
            if changed {
                list.changed_underneath()
            } else {
                list.emit()
            }
        });
    }

    fn changed_underneath(&self) {
        let stop = {
            let mut st = self.0.borrow_mut();
            st.reloads += 1;
            let stop = st.reloads > 3;
            if stop {
                // The list keeps changing: stop and let the user retry.
                for block in st.blocks.values_mut() {
                    *block = Block::Failed;
                }
                let wanted = st.wanted();
                for b in wanted.into_iter().flat_map(|(a, z)| a..=z) {
                    st.blocks.entry(b).or_insert(Block::Failed);
                }
                st.stale.clear();
            }
            stop
        };
        if stop { self.emit() } else { self.reload() }
    }

    /// The rows there are from `start` on without a gap.
    pub fn loaded_from(&self, start: usize) -> Vec<Item> {
        let st = self.0.borrow();
        (start..start + PLAY_CAP)
            .map_while(|row| st.row(row))
            .collect()
    }
    /// Up to PLAY_CAP rows from `start` on; loaded ones are not asked for again.
    pub async fn rows_from(&self, start: usize) -> Result<Vec<Item>, String> {
        let end = self.count().min(start + PLAY_CAP);
        let mut out: Vec<Item> = Vec::new();
        let mut at = start;
        while at < end {
            if let Some(row) = self.row(at) {
                out.push(row);
                at += 1;
                continue;
            }
            let Some((path, _)) = self.window(at, BLOCK.min(end - at)) else {
                break;
            };
            let rows = take_items(api::get(&path).await?);
            if rows.is_empty() {
                break;
            }
            at += rows.len();
            out.extend(rows);
        }
        // While the list reloads, an old and a new block can share a title.
        let mut seen = std::collections::HashSet::new();
        out.retain(|t| seen.insert(s(t, "id").to_owned()));
        Ok(out)
    }
}

#[hook]
pub fn use_windowed(kind: &'static str, query: Params, initial: usize) -> List {
    let update = use_force_update();
    let list = use_memo((kind, query), move |(kind, query)| {
        List::new(
            kind,
            query.clone(),
            initial,
            Callback::from(move |()| update.force_update()),
        )
    });
    let list = (*list).clone();
    use_effect_with(list.clone(), |list| {
        list.start();
        let list = list.clone();
        move || list.dispose()
    });
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(total: usize) -> Store {
        let positions = (1..=total / 1000).map(|x| format!("p{x}")).collect();
        Store {
            index: Some(Index {
                total,
                step: 1000,
                positions,
                letters: Rc::default(),
            }),
            range: (0, 20),
            ..Store::default()
        }
    }

    #[test]
    fn finds_positions() {
        let st = store(2500);
        assert_eq!(st.position(0), Some((String::new(), 0)));
        assert_eq!(st.position(999), Some((String::new(), 999)));
        assert_eq!(st.position(2100), Some(("p2".into(), 100)));
        assert_eq!(st.position(3100), None);
        // Before the index is known only the first block can be asked for.
        assert_eq!(Store::default().position(0), Some((String::new(), 0)));
        assert_eq!(Store::default().position(100), None);
    }

    #[test]
    fn wants_blocks_around_the_screen() {
        let mut st = store(2450);
        assert_eq!(st.wanted(), Some((0, 0)));
        st.range = (180, 200);
        assert_eq!(st.wanted(), Some((1, 2)));
        st.range = (2440, 2450);
        assert_eq!(st.wanted(), Some((24, 24)));
        assert_eq!(st.expected(24), Some(50));
        assert!(st.fits(24, 50, false) && !st.fits(24, 50, true) && !st.fits(24, 49, false));
        assert!(st.fits(3, 100, true));
        assert_eq!(store(0).wanted(), None);
    }

    #[test]
    fn keeps_a_bounded_number_of_blocks() {
        let mut st = store(100_000);
        for b in 0..200 {
            st.blocks.insert(b, Block::Loaded(Vec::new()));
        }
        st.kept = Some(50);
        st.evict(100, 101);
        assert_eq!(st.blocks.len(), MAX_BLOCKS);
        // What is on screen and the focused row's block are never dropped.
        assert!([0, 100, 101].iter().all(|b| st.blocks.contains_key(b)));
    }
}
