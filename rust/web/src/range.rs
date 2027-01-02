use web_sys::HtmlInputElement;
use yew::prelude::*;

#[derive(Properties, PartialEq)]
pub struct RangeProps {
    pub label: AttrValue,
    #[prop_or_default]
    pub text: Option<AttrValue>,
    #[prop_or_default]
    pub min: f64,
    pub max: f64,
    pub step: f64,
    pub value: f64,
    #[prop_or_default]
    pub disabled: bool,
    pub oninput: Callback<InputEvent>,
    #[prop_or_default]
    pub onchange: Option<Callback<Event>>,
}

#[component(Range)]
pub fn range(p: &RangeProps) -> Html {
    let node = use_node_ref();
    {
        let node = node.clone();
        use_effect_with((p.min, p.max, p.step, p.value), move |&(min, max, _, _)| {
            if let Some(input) = node.cast::<HtmlInputElement>() {
                // Use the browser's step-rounded value, including keyboard changes.
                let fraction = if max > min {
                    ((input.value_as_number() - min) / (max - min)).clamp(0., 1.)
                } else {
                    0.
                };
                let _ = input
                    .style()
                    .set_property("--fraction", &fraction.to_string());
            }
        });
    }
    html! {
        <input ref={node} type="range" min={p.min.to_string()} max={p.max.to_string()}
            step={p.step.to_string()} value={p.value.to_string()} disabled={p.disabled}
            aria-label={p.label.clone()} aria-valuetext={p.text.clone()}
            oninput={p.oninput.clone()} onchange={p.onchange.clone()} />
    }
}
