use crate::api;
use serde_json::{Value, json};
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;
use web_sys::HtmlInputElement;
use yew::prelude::*;

#[derive(Properties, PartialEq)]
pub struct Props {
    pub setup: bool,
    pub done: Callback<Value>,
}
#[component(Login)]
pub fn login(props: &Props) -> Html {
    let setup = props.setup;
    let message = use_state(String::new);
    let busy = use_state(|| false);
    let submit = {
        let message = message.clone();
        let busy = busy.clone();
        let done = props.done.clone();
        Callback::from(move |e: SubmitEvent| {
            e.prevent_default();
            if *busy {
                return;
            }
            let form = e.target_unchecked_into::<web_sys::HtmlFormElement>();
            let field = |name: &str| {
                form.query_selector(&format!("input[name={name}]"))
                    .ok()
                    .flatten()
                    .map(|n| n.unchecked_into::<HtmlInputElement>().value())
                    .unwrap_or_default()
            };
            let password = field("password");
            if setup && password != field("confirm") {
                message.set("Die Passwörter stimmen nicht überein.".into());
                return;
            }
            let mut data = json!({"username":field("username").trim(),"password":password});
            if setup {
                data["display_name"] = json!(field("display_name").trim());
                data["setup_token"] = json!(field("token").trim());
            }
            message.set(String::new());
            busy.set(true);
            let (busy, message, done) = (busy.clone(), message.clone(), done.clone());
            spawn_local(async move {
                let path = if setup { "/auth/setup" } else { "/auth/login" };
                match api::request("POST", path, Some(data)).await {
                    Ok(user) => done.emit(user),
                    Err(err) => message.set(err),
                }
                busy.set(false);
            })
        })
    };
    html! {
        <main class="entry"><form class="card signin" onsubmit={submit}>
            <div class="brand"><img src="/logo-mark.png" alt=""/>{"YTMDL"}</div>
            <h1>{if setup{"Administrator einrichten"}else{"Anmelden"}}</h1>
            if setup{
                <label>{"Einrichtungstoken"}<input name="token" autocomplete="off" required=true /></label>
                <label>{"Anzeigename"}<input name="display_name" autocomplete="name"/></label>
            }
            <label>{"Benutzername"}<input name="username" autocomplete="username" required=true/></label>
            <label>{"Passwort"}<input name="password" type="password" autocomplete={if setup{"new-password"}else{"current-password"}} minlength={if setup{"8"}else{"1"}} required=true/></label>
            if setup{
                <label>{"Passwort wiederholen"}<input name="confirm" type="password" autocomplete="new-password" required=true/></label>
            }
            if !message.is_empty(){<div role="alert" class="error">{(*message).clone()}</div>}
            <button type="submit" class="primary" disabled={*busy}>{if *busy{"Bitte warten …"}else if setup{"Konto erstellen"}else{"Anmelden"}}</button>
            <a href="/offline">{"Offline gespeicherte Musik"}</a>
        </form></main>
    }
}
