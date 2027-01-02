//! A long list of which only the rows on screen are in the page. The page's
//! own scroll area (#main) scrolls; every row has the same height.
use super::{ui::*, util::*, windowed::Letter};
use gloo_events::EventListener;
use gloo_timers::callback::Timeout;
use std::rc::Rc;
use wasm_bindgen::{JsCast, closure::Closure};
use web_sys::{Element, HtmlElement};
use yew::prelude::*;

/// Browsers stop drawing elements taller than about 17.9 million pixels.
const MAX_PIXELS: f64 = 16_000_000.0;
const OVERSCAN: usize = 3;
const GAP: f64 = 16.0;

#[derive(Clone, Copy, PartialEq)]
pub enum Shape {
    Row(f64),
    Release,
    Artist,
}

#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct Layout {
    pub columns: usize,
    /// Height of a row with the space below it.
    pub row: f64,
}

impl Shape {
    /// Columns and row height for a width; the card heights match library.css.
    pub fn layout(self, width: f64) -> Layout {
        if let Self::Row(height) = self {
            return Layout {
                columns: 1,
                row: height,
            };
        }
        let columns = (((width + GAP) / (165.0 + GAP)).floor() as usize).clamp(2, 8);
        let column = ((width - GAP * (columns - 1) as f64) / columns as f64).max(0.0);
        let card = match self {
            Self::Release => column + 76.0,
            _ => (column - 34.0).clamp(0.0, 112.0) + 168.0,
        };
        Layout {
            columns,
            row: card.ceil() + GAP,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Default, Debug)]
struct View {
    layout: Layout,
    /// Rows on screen, end exclusive.
    first: usize,
    last: usize,
    /// The first entry below what sticks to the top.
    top: usize,
    height: f64,
}

fn view(layout: Layout, rows: usize, above: f64, sticky: f64, height: f64) -> View {
    let row_at = |y: f64| ((y / layout.row).floor().max(0.0) as usize).min(rows.saturating_sub(1));
    let first = row_at(above);
    let last = if above + height <= 0.0 {
        first
    } else {
        (row_at(above + height) + 1).min(rows)
    };
    View {
        layout,
        first,
        last,
        top: row_at(above + sticky) * layout.columns,
        height,
    }
}

pub fn scroller() -> Option<Element> {
    let doc = win().document()?;
    doc.get_element_by_id("main")
        .or_else(|| doc.document_element())
}

#[derive(Properties, Clone, PartialEq)]
pub struct Props {
    pub count: usize,
    pub shape: Shape,
    /// One entry; `None`-like entries render their own placeholder.
    pub render: Callback<usize, Html>,
    pub label: String,
    /// The entries' name in the plural.
    pub noun: &'static str,
    /// Height of what sticks to the top above the rows.
    #[prop_or_default]
    pub sticky: f64,
    #[prop_or_default]
    pub header: Html,
    /// Names the list for saved positions; empty for lists inside a page.
    #[prop_or_default]
    pub list_key: String,
    #[prop_or_default]
    pub opening: Option<(usize, f64)>,
    /// The length is final, so the list can open further down.
    #[prop_or(true)]
    pub ready: bool,
    #[prop_or_default]
    pub letters: Rc<Vec<Letter>>,
    #[prop_or_default]
    pub visible: Callback<(usize, usize)>,
    /// The focused entry, which must stay loaded.
    #[prop_or_default]
    pub keep: Callback<Option<usize>>,
    /// Enter on a row; a card follows its link.
    #[prop_or_default]
    pub activate: Callback<usize>,
    #[prop_or_default]
    pub selected: Option<Callback<usize, bool>>,
    #[prop_or_default]
    pub row_class: Classes,
    #[prop_or_default]
    pub double: Callback<(MouseEvent, usize)>,
    #[prop_or_default]
    pub context: Callback<(MouseEvent, usize)>,
}

impl Props {
    fn rows(&self, layout: Layout) -> usize {
        if layout.columns == 0 || layout.row <= 0.0 {
            return 0;
        }
        self.count
            .div_ceil(layout.columns)
            .min((MAX_PIXELS / layout.row) as usize)
    }
}

/// Measured against the scroll area: (view, rows' distance above its top edge).
fn measure(p: &Props, rows: &NodeRef) -> Option<(View, f64)> {
    let (rows, main) = (rows.cast::<HtmlElement>()?, scroller()?);
    let layout = p.shape.layout(f64::from(rows.client_width()));
    let above =
        main.get_bounding_client_rect().top().max(0.0) - rows.get_bounding_client_rect().top();
    Some((
        view(
            layout,
            p.rows(layout),
            above,
            p.sticky,
            f64::from(main.client_height()),
        ),
        above,
    ))
}

/// Brings the row of `item` under what sticks to the top, or just into view.
fn scroll_to(p: &Props, rows: &NodeRef, item: usize, offset: f64, only_if_hidden: bool) {
    let (Some((v, above)), Some(main)) = (measure(p, rows), scroller()) else {
        return;
    };
    if v.layout.columns == 0 {
        return;
    }
    let top = (item / v.layout.columns) as f64 * v.layout.row;
    let mut by = top + offset - above - p.sticky;
    if only_if_hidden && by >= 0.0 {
        by = (top + v.layout.row - above - v.height).max(0.0);
    }
    if by != 0.0 {
        main.set_scroll_top((f64::from(main.scroll_top()) + by).max(0.0).round() as i32);
    }
}

#[component(VirtualList)]
pub fn virtual_list(p: &Props) -> Html {
    let rows = use_node_ref();
    let grid = use_node_ref();
    let shown = use_state_eq(View::default);
    let active = use_state_eq(|| 0usize);
    let focused = use_state_eq(|| false);
    let focus_next = use_mut_ref(|| None::<usize>);
    // Listeners read the props of the latest render.
    let latest = use_mut_ref(|| p.clone());
    *latest.borrow_mut() = p.clone();
    // The list that already stands where it opens.
    let opened = use_mut_ref(|| None::<String>);
    let drawn = use_mut_ref(|| (Layout::default(), 0usize));

    // Places the rows first: the effects below measure and scroll.
    {
        let (rows, layout) = (rows.clone(), shown.layout);
        let height = p.rows(layout) as f64 * layout.row;
        let gap = if matches!(p.shape, Shape::Row(_)) {
            0.0
        } else {
            GAP
        };
        use_effect(move || {
            let Some(rows) = rows.cast::<Element>() else {
                return;
            };
            set_styles(
                &rows,
                &[
                    ("height", format!("{height}px")),
                    ("--lib-columns", layout.columns.max(1).to_string()),
                ],
            );
            let all = rows.children();
            for el in (0..all.length()).filter_map(|i| all.item(i)) {
                if let Some(row) = el
                    .get_attribute("data-row")
                    .and_then(|x| x.parse::<f64>().ok())
                {
                    set_styles(
                        &el,
                        &[
                            ("top", format!("{}px", row * layout.row)),
                            ("height", format!("{}px", layout.row - gap)),
                        ],
                    );
                }
            }
        });
    }

    let refresh = {
        let (rows, latest, shown, drawn) =
            (rows.clone(), latest.clone(), shown.setter(), drawn.clone());
        use_callback((), move |_: (), ()| {
            if let Some((v, _)) = measure(&latest.borrow(), &rows) {
                let mut drawn = drawn.borrow_mut();
                if drawn.0 == v.layout {
                    drawn.1 = v.top;
                }
                shown.set(v);
            }
        })
    };
    {
        let (rows, latest, refresh, opened) = (
            rows.clone(),
            latest.clone(),
            refresh.clone(),
            opened.clone(),
        );
        use_effect_with((), move |_| {
            let save = {
                let (rows, latest) = (rows.clone(), latest.clone());
                move || {
                    let p = latest.borrow();
                    if p.list_key.is_empty()
                        || p.count == 0
                        || opened.borrow().as_ref() != Some(&p.list_key)
                    {
                        return;
                    }
                    // Only while the address still shows this list.
                    let (path, params) = location();
                    if path != "/library" || list_key(&params) != p.list_key {
                        return;
                    }
                    if let Some((v, above)) = measure(&p, &rows) {
                        let past = above + p.sticky;
                        let offset =
                            (past - (v.top / v.layout.columns) as f64 * v.layout.row).round();
                        save_position(&p.list_key, (past > 0.0).then_some((v.top, offset)));
                    }
                }
            };
            let save = Rc::new(save);
            let timer = Rc::new(std::cell::RefCell::new(None::<Timeout>));
            let mut listeners = Vec::new();
            if let Some(main) = scroller() {
                let (refresh, save, timer) = (refresh.clone(), save.clone(), timer.clone());
                listeners.push(EventListener::new(&main, "scroll", move |_| {
                    refresh.emit(());
                    let save = save.clone();
                    *timer.borrow_mut() = Some(Timeout::new(150, move || save()));
                }));
            }
            listeners.push(EventListener::new(&win(), "pagehide", move |_| save()));
            // Yew renders in a microtask, still inside the observer's delivery. Resizing
            // the list there is a ResizeObserver loop error, so a task of its own does it.
            let mut pending = None::<Timeout>;
            let resized = Closure::<dyn FnMut()>::new(move || {
                let refresh = refresh.clone();
                pending.replace(Timeout::new(0, move || refresh.emit(())));
            });
            let observer = web_sys::ResizeObserver::new(resized.as_ref().unchecked_ref()).ok();
            if let Some(observer) = &observer {
                for el in [rows.cast::<Element>(), scroller()].into_iter().flatten() {
                    observer.observe(&el);
                }
            }
            move || {
                if let Some(observer) = observer {
                    observer.disconnect();
                }
                timer.borrow_mut().take();
                drop((listeners, resized));
            }
        });
    }
    // Another list opens at its top, or where it was left once its length is known.
    {
        let (rows, latest, opened, active, grid) = (
            rows.clone(),
            latest.clone(),
            opened.clone(),
            active.clone(),
            grid.clone(),
        );
        use_effect_with(
            (p.list_key.clone(), p.ready, shown.layout.columns > 0),
            move |(key, ready, sized)| {
                if key.is_empty() || opened.borrow().as_ref() == Some(key) {
                    return;
                }
                let p = latest.borrow();
                match p.opening {
                    None => {
                        active.set(0);
                        if let (Some(grid), Some(main)) = (grid.cast::<Element>(), scroller()) {
                            let past = main.get_bounding_client_rect().top()
                                - grid.get_bounding_client_rect().top();
                            if past > 0.0 {
                                main.set_scroll_top(main.scroll_top() - past as i32 - 72);
                            }
                        }
                    }
                    Some((item, offset)) if *ready && *sized => {
                        let item = item.min(p.count.saturating_sub(1));
                        active.set(item);
                        scroll_to(&p, &rows, item, offset, false);
                    }
                    Some(_) => return,
                }
                *opened.borrow_mut() = Some(key.clone());
            },
        );
    }
    // Another width keeps the first visible entry in place.
    {
        let (rows, latest, drawn) = (rows.clone(), latest.clone(), drawn.clone());
        use_effect_with(shown.layout, move |layout| {
            let (before, item) = *drawn.borrow();
            drawn.borrow_mut().0 = *layout;
            if before.columns > 0 && item > 0 && before != *layout {
                scroll_to(&latest.borrow(), &rows, item, 0.0, false);
            }
        });
    }
    {
        let refresh = refresh.clone();
        use_effect(move || refresh.emit(()));
    }

    let v = *shown;
    let columns = v.layout.columns.max(1);
    let total_rows = p.rows(v.layout);
    let count = p.count.min(total_rows * columns);
    {
        let visible = p.visible.clone();
        let range = (v.first * columns, (v.last * columns).min(count));
        use_effect_with((p.list_key.clone(), range), move |(_, range)| {
            if range.1 > 0 {
                visible.emit(*range);
            }
        });
    }
    {
        let keep = p.keep.clone();
        use_effect_with(focused.then_some(*active), move |item| keep.emit(*item));
    }
    let tab_item = if *focused { *active } else { v.top };
    // The list is one Tab stop: controls are reachable in the active entry only.
    {
        let (grid, focus_next) = (grid.clone(), focus_next.clone());
        use_effect(move || {
            let Some(grid) = grid.cast::<Element>() else {
                return;
            };
            let wanted = *focus_next.borrow();
            if let Some(el) = wanted.and_then(|item| {
                grid.query_selector(&format!("[data-item=\"{item}\"]"))
                    .ok()
                    .flatten()
            }) {
                focus_next.borrow_mut().take();
                if let Ok(el) = el.dyn_into::<HtmlElement>() {
                    let _ = el.focus();
                }
            }
            let Ok(inner) = grid.query_selector_all("[data-item] :is(a[href],button,input,select)")
            else {
                return;
            };
            for at in 0..inner.length() {
                let Some(el) = inner.get(at).and_then(|x| x.dyn_into::<Element>().ok()) else {
                    continue;
                };
                let item = el
                    .closest("[data-item]")
                    .ok()
                    .flatten()
                    .and_then(|x| x.get_attribute("data-item"));
                if item == Some(tab_item.to_string()) {
                    let _ = el.remove_attribute("tabindex");
                } else {
                    let _ = el.set_attribute("tabindex", "-1");
                }
            }
        });
    }

    let move_to = {
        let (rows, latest, active, refresh) = (
            rows.clone(),
            latest.clone(),
            active.clone(),
            refresh.clone(),
        );
        Callback::from(move |(item, start): (usize, bool)| {
            active.set(item);
            scroll_to(&latest.borrow(), &rows, item, 0.0, !start);
            refresh.emit(());
        })
    };
    let keydown = {
        let (move_to, latest, active) = (move_to.clone(), latest.clone(), *active);
        move |e: KeyboardEvent| {
            if e.default_prevented()
                || e.alt_key()
                || e.ctrl_key()
                || e.meta_key()
                || e.shift_key()
                || count == 0
            {
                return;
            }
            let Some(at) = target(&e) else { return };
            let entry = at.closest("[data-item]").ok().flatten();
            if entry.is_none()
                || at
                    .closest("input:not([type=checkbox]),select,textarea")
                    .ok()
                    .flatten()
                    .is_some()
            {
                return;
            }
            let here = entry
                .as_ref()
                .and_then(|x| x.get_attribute("data-item"))
                .and_then(|x| x.parse().ok())
                .unwrap_or(active);
            let p = latest.borrow();
            let page = (((v.height - p.sticky) / v.layout.row) as usize).max(1) * columns;
            let next = match e.key().as_str() {
                "ArrowDown" => here + columns,
                "ArrowUp" => here.saturating_sub(columns),
                "ArrowRight" if columns > 1 => here + 1,
                "ArrowLeft" if columns > 1 => here.saturating_sub(1),
                "Home" => 0,
                "End" => count - 1,
                "PageDown" => here + page,
                "PageUp" => here.saturating_sub(page),
                "Enter" if Some(&at) == entry.as_ref() => {
                    e.prevent_default();
                    if let Ok(Some(link)) = at.query_selector("a[href]")
                        && !matches!(p.shape, Shape::Row(_))
                    {
                        link.unchecked_into::<HtmlElement>().click();
                    } else {
                        p.activate.emit(here);
                    }
                    return;
                }
                _ => return,
            };
            e.prevent_default();
            drop(p);
            let next = next.min(count - 1);
            *focus_next.borrow_mut() = Some(next);
            move_to.emit((next, false));
        }
    };
    let focusin = {
        let (focused, active) = (focused.clone(), active.clone());
        move |e: FocusEvent| {
            let entry = target(&e).and_then(|x| x.closest("[data-item]").ok().flatten());
            if let Some(item) = entry
                .and_then(|x| x.get_attribute("data-item"))
                .and_then(|x| x.parse().ok())
            {
                focused.set(true);
                active.set(item);
            }
        }
    };
    let focusout = {
        let (focused, grid) = (focused.clone(), grid.clone());
        move |e: FocusEvent| {
            let to = e
                .related_target()
                .and_then(|x| x.dyn_into::<web_sys::Node>().ok());
            if !grid
                .cast::<Element>()
                .is_some_and(|x| to.is_some() && x.contains(to.as_ref()))
            {
                focused.set(false);
            }
        }
    };

    let header_rows = usize::from(p.header != Html::default());
    let mut wanted: Vec<usize> =
        (v.first.saturating_sub(OVERSCAN)..(v.last + OVERSCAN).min(total_rows)).collect();
    // The focused row stays in the page even when it scrolls out of view.
    let active_row = *active / columns;
    if *focused && active_row < total_rows && !wanted.contains(&active_row) {
        wanted.push(active_row);
        wanted.sort_unstable();
    }
    let tab = |item: usize| if item == tab_item { "0" } else { "-1" };
    let single = matches!(p.shape, Shape::Row(_));
    let body = wanted.into_iter().map(|r| {
        if single {
            let (double, context) = (p.double.clone(), p.context.clone());
            return html! {<div key={r} role="row" class={classes!("lib-row", p.row_class.clone())} data-row={r.to_string()}
                aria-rowindex={(r + 1 + header_rows).to_string()} aria-selected={p.selected.as_ref().map(|f| f.emit(r).to_string())}
                data-item={r.to_string()} tabindex={tab(r)}
                ondblclick={move |e| double.emit((e, r))} oncontextmenu={move |e| context.emit((e, r))}>{p.render.emit(r)}</div>};
        }
        html! {<div key={r} role="row" class="lib-row cards" data-row={r.to_string()} aria-rowindex={(r + 1).to_string()}>
            {for (r * columns..((r + 1) * columns).min(count)).map(|i| html! {
                <div key={i} role="gridcell" class="lib-cell" data-item={i.to_string()} tabindex={tab(i)}>{p.render.emit(i)}</div>
            })}
        </div>}
    });
    let height = total_rows as f64 * v.layout.row;
    html! {<div class="lib-virtual">
        <div class="lib-virtual-main">
            <div ref={grid} role="grid" aria-label={p.label.clone()} aria-busy={(!p.ready).to_string()}
                aria-rowcount={if p.ready {(total_rows + header_rows).to_string()} else {"-1".into()}}
                aria-multiselectable={p.selected.is_some().then_some("true")}
                onkeydown={keydown} onfocusin={focusin} onfocusout={focusout}>
                {p.header.clone()}
                <div ref={rows} role="rowgroup" class="lib-rows">{for body}</div>
            </div>
            if v.layout.columns > 0 && count < p.count {
                <p class="muted lib-center">{format!("Die Liste zeigt die ersten {} von {} {}. Grenze sie mit Filtern ein, um den Rest zu sehen.", number(count as f64), number(p.count as f64), p.noun)}</p>
            }
        </div>
        if !p.letters.is_empty() {
            <LetterBar letters={p.letters.clone()} noun={p.noun} top={p.sticky + 8.0} height={(v.height - p.sticky - 16.0).min((height + 40.0).max(240.0))}
                current={letter_at(&p.letters, (v.top + columns - 1).min(count.saturating_sub(1)))}
                jump={move_to.reform(move |item: usize| (item.min(count.saturating_sub(1)), true))}/>
        }
    </div>}
}

/* ------------------------------------------------------------ letter bar */

/// '#' and A to Z always, so the bar keeps its shape; a descending list gets a
/// descending bar. Letters without names have no entry.
fn letter_entries(letters: &[Letter]) -> Vec<(String, Option<Letter>)> {
    let alphabet: Vec<String> = std::iter::once('#')
        .chain('A'..='Z')
        .chain(['…'])
        .map(String::from)
        .collect();
    let find = |x: &str| letters.iter().find(|l| l.letter == x).cloned();
    let mut out: Vec<_> = alphabet
        .iter()
        .map(|x| (x.clone(), find(x)))
        .filter(|(x, l)| x != "…" || l.is_some())
        .collect();
    out.extend(
        letters
            .iter()
            .filter(|l| !alphabet.contains(&l.letter))
            .map(|l| (l.letter.clone(), Some(l.clone()))),
    );
    let at = |l: Option<&Letter>| l.and_then(|l| alphabet.iter().position(|x| *x == l.letter));
    if at(letters.first()) > at(letters.last()) {
        out.reverse();
    }
    out
}
fn letter_at(letters: &[Letter], item: usize) -> Option<String> {
    letters
        .iter()
        .rev()
        .find(|l| l.start <= item)
        .map(|l| l.letter.clone())
}

#[derive(Properties, PartialEq)]
struct BarProps {
    letters: Rc<Vec<Letter>>,
    noun: &'static str,
    current: Option<String>,
    jump: Callback<usize>,
    top: f64,
    height: f64,
}

/// The letters beside a list sorted by a name: click, drag or arrow keys.
#[component(LetterBar)]
fn letter_bar(p: &BarProps) -> Html {
    let entries = Rc::new(letter_entries(&p.letters));
    let bar = use_node_ref();
    use_styles(
        &bar,
        vec![
            ("top", format!("{}px", p.top)),
            ("height", format!("{}px", p.height)),
        ],
    );
    let drag = use_state_eq(|| None::<String>);
    let scrub = {
        let (entries, drag, jump, bar) =
            (entries.clone(), drag.clone(), p.jump.clone(), bar.clone());
        move |y: f64| {
            let Some(rect) = bar.cast::<Element>().map(|x| x.get_bounding_client_rect()) else {
                return;
            };
            let at = ((y - rect.top()) / rect.height().max(1.0) * entries.len() as f64).max(0.0)
                as usize;
            let at = at.min(entries.len() - 1);
            // The nearest letter with names: this one, else the next, else the one before.
            let found = entries[at..]
                .iter()
                .chain(entries[..at].iter().rev())
                .find(|(_, l)| l.is_some());
            if let Some((letter, Some(l))) = found
                && drag.as_ref() != Some(letter)
            {
                drag.set(Some(letter.clone()));
                jump.emit(l.start);
            }
        }
    };
    let down = {
        let (scrub, bar) = (scrub.clone(), bar.clone());
        move |e: PointerEvent| {
            if e.button() == 0 {
                if let Some(bar) = bar.cast::<Element>() {
                    let _ = bar.set_pointer_capture(e.pointer_id());
                }
                scrub(f64::from(e.client_y()));
            }
        }
    };
    let moved = {
        let held = drag.is_some();
        move |e: PointerEvent| {
            if held {
                scrub(f64::from(e.client_y()));
            }
        }
    };
    let end = {
        let drag = drag.clone();
        Callback::from(move |_: PointerEvent| drag.set(None))
    };
    let keydown = {
        let bar = bar.clone();
        move |e: KeyboardEvent| {
            let step = match e.key().as_str() {
                "ArrowDown" | "ArrowRight" => 1,
                "ArrowUp" | "ArrowLeft" => -1,
                _ => return,
            };
            let Some(all) = bar
                .cast::<Element>()
                .and_then(|x| x.query_selector_all("button:not(:disabled)").ok())
            else {
                return;
            };
            e.prevent_default();
            let here = target(&e);
            let at = (0..all.length())
                .find(|i| all.get(*i).and_then(|x| x.dyn_into::<Element>().ok()) == here);
            let next = (at.unwrap_or(0) as i32 + step).max(0) as u32;
            if let Some(el) = all.get(next.min(all.length().saturating_sub(1))) {
                let _ = el.unchecked_into::<HtmlElement>().focus();
            }
        }
    };
    let first = entries
        .iter()
        .find(|(_, l)| l.is_some())
        .map(|(x, _)| x.clone());
    let stop = p
        .current
        .clone()
        .filter(|x| entries.iter().any(|(y, l)| x == y && l.is_some()))
        .or(first);
    html! {<div ref={bar} class="lib-letters" role="toolbar" aria-orientation="vertical" aria-label="Zu Anfangsbuchstabe springen"
        onkeydown={keydown}
        onpointerdown={down} onpointermove={moved} onpointerup={end.clone()} onpointercancel={end}>
        {for entries.iter().map(|(letter, l)| {
            let spoken = match letter.as_str() {"#" => "Ziffern und Zeichen", "…" => "Andere Schriften", x => x};
            let label = match l {
                Some(l) => format!("{spoken}: {} {}", number(l.count as f64), p.noun),
                None => format!("{spoken}: keine {}", p.noun),
            };
            let (jump, start) = (p.jump.clone(), l.as_ref().map(|l| l.start));
            html! {<button type="button" key={letter.clone()} disabled={l.is_none()} aria-label={label}
                tabindex={if Some(letter) == stop.as_ref() {"0"} else {"-1"}} aria-current={(p.current.as_ref() == Some(letter)).then_some("true")}
                onclick={move |e: MouseEvent| if let (0, Some(start)) = (e.detail(), start) {jump.emit(start)}}>{letter}</button>}
        })}
        if let Some(letter) = &*drag {<span class="lib-letter-bubble" aria-hidden="true">{letter}</span>}
    </div>}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_only_what_is_on_screen() {
        let layout = Shape::Row(48.0).layout(900.0);
        assert_eq!(
            layout,
            Layout {
                columns: 1,
                row: 48.0
            }
        );
        let top = view(layout, 300_000, -200.0, 96.0, 800.0);
        assert_eq!((top.first, top.last, top.top), (0, 13, 0));
        let deep = view(layout, 300_000, 4_800_000.0, 96.0, 800.0);
        assert_eq!(
            (deep.first, deep.last, deep.top),
            (100_000, 100_017, 100_002)
        );
        let past = view(layout, 10, 9_000.0, 0.0, 800.0);
        assert!(past.last <= 10 && past.last - past.first <= 1);
        // A list that is still below the screen shows nothing yet.
        let below = view(layout, 10, -900.0, 0.0, 800.0);
        assert_eq!((below.first, below.last), (0, 0));
        assert_eq!(view(layout, 0, 0.0, 0.0, 800.0).last, 0);
    }

    #[test]
    fn cards_fit_the_width() {
        assert_eq!(Shape::Release.layout(328.0).columns, 2);
        let wide = Shape::Artist.layout(1100.0);
        assert_eq!((wide.columns, wide.row), (6, 112.0 + 168.0 + GAP));
    }

    #[test]
    fn letters_keep_their_shape() {
        let l = |letter: &str, start| Letter {
            letter: letter.into(),
            start,
            count: 2,
        };
        let up = [l("B", 0), l("D", 2)];
        let entries = letter_entries(&up);
        assert_eq!(
            (entries.len(), entries[0].0.as_str(), entries[2].1.is_some()),
            (27, "#", true)
        );
        assert_eq!(letter_at(&up, 1).as_deref(), Some("B"));
        assert_eq!(letter_at(&up, 9).as_deref(), Some("D"));
        assert_eq!(letter_entries(&[l("D", 0), l("B", 2), l("…", 4)])[0].0, "#");
        assert_eq!(letter_entries(&[l("D", 0), l("B", 2)])[0].0, "Z");
    }
}
