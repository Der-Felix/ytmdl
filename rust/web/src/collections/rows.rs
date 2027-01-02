//! A long list of which only the rows near the screen are in the page. Empty
//! elements stand for the others, so the scroll area keeps its full length.
use super::ui::style;
use gloo_events::{EventListener, EventListenerOptions};
use gloo_timers::callback::Timeout;
use std::{collections::BTreeSet, rc::Rc};
use wasm_bindgen::{JsCast, closure::Closure};
use web_sys::{Element, HtmlElement};
use yew::prelude::*;

/// Rows drawn beyond each edge of the screen.
const OVERSCAN: usize = 10;
/// Rows drawn until the height of one is known.
const FIRST: usize = 30;

/// Measured, so the stylesheet alone decides how tall a row is.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
struct Heights {
    row: f64,
    /// What a heading adds to its row.
    heading: f64,
}
impl Heights {
    /// Where a row starts. `headings` are the rows with a heading, ascending.
    fn top(self, row: usize, headings: &[usize]) -> f64 {
        let above = headings.partition_point(|at| *at < row);
        row as f64 * self.row + above as f64 * self.heading
    }
    /// The row at a height, or the nearest one.
    fn row_at(self, y: f64, count: usize, headings: &[usize]) -> usize {
        let (mut low, mut high) = (0, count);
        while low < high {
            let middle = (low + high) / 2;
            if self.top(middle, headings) <= y {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        low.saturating_sub(1)
    }
    /// The rows to draw, end exclusive, for a list starting at `top` on the screen.
    fn near(self, top: f64, screen: f64, count: usize, headings: &[usize]) -> (usize, usize) {
        let first = self.row_at(-top, count, headings);
        let last = self.row_at(screen - top, count, headings);
        (
            first.saturating_sub(OVERSCAN),
            (last + 1 + OVERSCAN).min(count),
        )
    }
}

#[derive(Properties, Clone, PartialEq)]
pub struct Props {
    /// `ol` or `tbody`.
    pub tag: &'static str,
    pub count: usize,
    /// One keyed row whose `data-row` is its place. All rows are equally tall,
    /// apart from an `h3` in those listed in `headings`.
    pub row: Callback<usize, Html>,
    #[prop_or_default]
    pub headings: Rc<Vec<usize>>,
    /// A row that must stay in the page, such as the one being dragged.
    #[prop_or_default]
    pub keep: Option<usize>,
    #[prop_or_default]
    pub label: Option<AttrValue>,
}

// shortcut: browsers stop at about 17 million pixels of height, some 250,000
// rows; page or scale the list if one ever gets that long.
#[component(Rows)]
pub fn rows(p: &Props) -> Html {
    let node = use_node_ref();
    let heights = use_state_eq(Heights::default);
    let window = use_state_eq(|| (0, FIRST));
    let focused = use_state_eq(|| None::<usize>);
    // The listeners outlive a render and read the latest one.
    let latest = use_mut_ref(|| (p.clone(), *heights));
    *latest.borrow_mut() = (p.clone(), *heights);

    // WebKit lays out while rows are exchanged, and would cut the scroll position
    // to the length of that moment. A table body has no minimum, so its frame gets
    // it, with the header. Rounded: a changing value would stop scroll anchoring.
    {
        let (node, length) = (node.clone(), heights.top(p.count, &p.headings));
        use_effect(move || {
            let Some(list) = node.cast::<Element>() else {
                return;
            };
            let frame = list.closest("ol,.table").ok().flatten();
            if let Some(frame) = frame.and_then(|el| el.dyn_into::<HtmlElement>().ok()) {
                let top = |el: &Element| el.get_bounding_client_rect().top();
                let above = top(&list) - top(&frame) + f64::from(frame.client_top());
                style(&frame, "minHeight", (length + above).round());
            }
        });
    }
    let measure = {
        let (node, heights, window) = (node.clone(), heights.setter(), window.setter());
        use_callback((), move |(), ()| {
            let Some(list) = node.cast::<Element>() else {
                return;
            };
            let Some(screen) = web_sys::window()
                .and_then(|w| w.inner_height().ok())
                .and_then(|h| h.as_f64())
            else {
                return;
            };
            let (p, mut known) = latest.borrow().clone();
            let tall = |el: &Element| el.get_bounding_client_rect().height();
            let find = |el: &Element, what| el.query_selector(what).ok().flatten();
            // Rounding differs from row to row; only a real change counts.
            let settle = |known: &mut f64, now: f64| {
                if (*known - now).abs() > 0.5 {
                    *known = now;
                }
            };
            if let Some(row) = find(&list, "[data-row]") {
                let heading = find(&row, "h3").map_or(0., |h| tall(&h));
                // Hidden, as in a dialog that is not open yet.
                if tall(&row) == 0. {
                    return;
                }
                settle(&mut known.row, tall(&row) - heading);
            }
            if let Some(heading) = find(&list, "h3") {
                settle(&mut known.heading, tall(&heading));
            }
            if known.row > 0. {
                let top = list.get_bounding_client_rect().top();
                heights.set(known);
                window.set(known.near(top, screen, p.count, &p.headings));
            }
        })
    };
    {
        let (node, measure) = (node.clone(), measure.clone());
        use_effect_with((), move |()| {
            // Captured on the window: none of these bubble. `toggle` is an
            // opened section above the list.
            let listeners = web_sys::window().map(|window| {
                ["scroll", "resize", "toggle"].map(|name| {
                    let measure = measure.clone();
                    EventListener::new_with_options(
                        &window,
                        name,
                        EventListenerOptions::run_in_capture_phase(),
                        move |_| measure.emit(()),
                    )
                })
            });
            // Yew renders in a microtask, still inside the observer's delivery. Resizing
            // the list there is a ResizeObserver loop error, so a task of its own does it.
            let mut pending = None::<Timeout>;
            let resized = Closure::<dyn FnMut()>::new(move || {
                let measure = measure.clone();
                pending.replace(Timeout::new(0, move || measure.emit(())));
            });
            let observer = web_sys::ResizeObserver::new(resized.as_ref().unchecked_ref()).ok();
            if let (Some(observer), Some(list)) = (&observer, node.cast::<Element>()) {
                observer.observe(&list);
            }
            move || {
                if let Some(observer) = observer {
                    observer.disconnect();
                }
                drop((listeners, resized));
            }
        });
    }
    use_effect(move || measure.emit(()));

    let follow = {
        let (node, focused) = (node.clone(), focused.setter());
        use_callback((), move |(), ()| {
            let row = web_sys::window()
                .and_then(|w| w.document()?.active_element())
                .filter(|el| node.get().is_some_and(|list| list.contains(Some(el))))
                .and_then(|el| el.closest("[data-row]").ok()?)
                .and_then(|row| row.get_attribute("data-row")?.parse().ok());
            if row.is_some() {
                focused.set(row);
            }
        })
    };
    let onfocusin = follow.reform(|_: FocusEvent| ());
    // A row that moves with the focus in it reports nothing.
    use_effect(move || follow.emit(()));
    // The focused row keeps the focus when it scrolls away, and its neighbours
    // are where Tab goes next.
    let beside = focused.map_or(0..0, |at| at.saturating_sub(1)..at + 2);
    let shown: BTreeSet<usize> = (window.0..window.1)
        .chain(beside)
        .chain(p.keep)
        .filter(|at| *at < p.count)
        .collect();
    // The height is an attribute: the document policy blocks styles, and one
    // set later would leave a moment without it.
    let gap = |from: usize, to: usize| {
        let height = heights.top(to, &p.headings) - heights.top(from, &p.headings);
        let (key, height) = (format!("gap-{to}"), height.to_string());
        (from < to).then(|| match p.tag {
            "tbody" => {
                html! { <tr {key} class="gap" aria-hidden="true"><td {height} /></tr> }
            }
            _ => {
                html! { <li {key} class="gap" aria-hidden="true"><svg width="1" {height} /></li> }
            }
        })
    };
    let mut next = 0;
    let mut content = Vec::new();
    for at in shown {
        content.extend(gap(next, at));
        content.push(p.row.emit(at));
        next = at + 1;
    }
    content.extend(gap(next, p.count));
    html! { <@{p.tag} ref={node} aria-label={p.label.clone()} {onfocusin}>{for content}</@> }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEIGHTS: Heights = Heights {
        row: 50.,
        heading: 30.,
    };

    #[test]
    fn headings_push_the_rows_below_them() {
        let headings = [0, 2, 5];
        assert_eq!(
            [0, 1, 2, 3, 6].map(|row| HEIGHTS.top(row, &headings)),
            [0., 80., 130., 210., 390.]
        );
        for row in 0..100 {
            let top = HEIGHTS.top(row, &headings);
            assert_eq!(HEIGHTS.row_at(top, 100, &headings), row);
            assert_eq!(HEIGHTS.row_at(top + 49., 100, &headings), row);
        }
    }

    #[test]
    fn draws_the_screen_and_a_margin() {
        let near = |top, count| HEIGHTS.near(top, 900., count, &[]);
        assert_eq!(near(0., 100_000), (0, 29));
        assert_eq!(near(-2_500_000., 100_000), (49_990, 50_029));
        assert_eq!(near(-4_999_100., 100_000), (99_972, 100_000));
        // Below the screen, scrolled past, shorter than the screen and empty.
        assert_eq!(near(5_000., 100_000), (0, 11));
        assert_eq!(near(-90_000., 100), (89, 100));
        assert_eq!(near(0., 3), (0, 3));
        assert_eq!(near(0., 0), (0, 0));
    }
}
