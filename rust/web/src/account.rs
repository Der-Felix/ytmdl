mod device;
mod profile;
mod ui;
mod users;

use yew::prelude::*;

#[component(Account)]
pub fn account(props: &crate::PageProps) -> Html {
    let path = props.path.split(['?', '#']).next().unwrap_or_default();
    let users = path.trim_end_matches('/') == "/users";
    html! {
        <div class="page account">
            if !users {
                <profile::Profile user={props.user.clone()} />
            } else if props.admin {
                <users::Users user={props.user.clone()} />
            } else {
                <crate::errors::Fault failure={crate::errors::missing_page()}/>
            }
        </div>
    }
}
