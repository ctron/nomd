//! Settings: connections to GitHub and JIRA instances.

use crate::{api, util::{ago, now_signal}};
use leptos::{prelude::*, task::spawn_local};
use nomd_common::api::{Integration, IntegrationAuth, IntegrationKind, NewIntegration, UpdateIntegration};

/// What the add form offers; JIRA Cloud and Server/DC authenticate differently.
#[derive(Clone, Copy, PartialEq)]
enum Flavor {
    Github,
    JiraCloud,
    JiraServer,
}

impl Flavor {
    fn parse(s: &str) -> Self {
        match s {
            "jira-cloud" => Self::JiraCloud,
            "jira-server" => Self::JiraServer,
            _ => Self::Github,
        }
    }
}

fn kind_label(i: &Integration) -> &'static str {
    match (i.kind, i.auth) {
        (IntegrationKind::Github, _) => "GitHub",
        (IntegrationKind::Jira, IntegrationAuth::Basic) => "JIRA Cloud",
        (IntegrationKind::Jira, _) => "JIRA",
    }
}

/// Runs a change, shows its error, reloads the list.
#[derive(Clone, Copy)]
struct Ctl {
    busy: RwSignal<bool>,
    error: RwSignal<Option<String>>,
    reload: RwSignal<u32>,
}

impl Ctl {
    fn run(self, fut: impl std::future::Future<Output = Result<(), api::ApiError>> + 'static) {
        self.busy.set(true);
        self.error.set(None);
        // the page may have been left meanwhile
        spawn_local(async move {
            if let Err(e) = fut.await {
                self.error.try_set(Some(e.to_string()));
            }
            self.busy.try_set(false);
            self.reload.try_update(|n| *n += 1);
        });
    }
}

#[component]
pub fn Connections() -> impl IntoView {
    let now = now_signal();
    let ctl = Ctl { busy: RwSignal::new(false), error: RwSignal::new(None), reload: RwSignal::new(0) };
    let Ctl { busy, error, .. } = ctl;
    let list = LocalResource::new(move || {
        ctl.reload.track();
        api::integrations()
    });

    let flavor = RwSignal::new(Flavor::Github);
    let name = RwSignal::new(String::new());
    let address = RwSignal::new("https://github.com".to_string());
    let email = RwSignal::new(String::new());
    let token = RwSignal::new(String::new());
    // JIRA only: where its REST API is, if not under the address
    let api_address = RwSignal::new(String::new());

    let add = move || {
        let f = flavor.get_untracked();
        let secret = Some(token.get_untracked().trim().to_string()).filter(|t| !t.is_empty());
        let email = Some(email.get_untracked().trim().to_string()).filter(|e| !e.is_empty());
        let auth = match (f, &secret) {
            (_, None) => IntegrationAuth::None,
            (Flavor::JiraCloud, Some(_)) => IntegrationAuth::Basic,
            (_, Some(_)) => IntegrationAuth::Token,
        };
        let new = NewIntegration {
            kind: if f == Flavor::Github { IntegrationKind::Github } else { IntegrationKind::Jira },
            name: Some(name.get_untracked()).filter(|n| !n.trim().is_empty()),
            base_url: Some(address.get_untracked()).filter(|a| !a.trim().is_empty()),
            auth,
            username: email.filter(|_| auth == IntegrationAuth::Basic),
            secret,
            api_url: Some(api_address.get_untracked().trim().to_string()).filter(|a| !a.is_empty() && f != Flavor::Github),
        };
        ctl.run(async move {
            let i = api::create_integration(new).await?;
            token.try_set(String::new());
            name.try_set(String::new());
            api_address.try_set(String::new());
            if let Some(e) = i.last_error {
                return Err(api::ApiError::Status(0, format!("Added, but the check failed: {e}")));
            }
            Ok(())
        });
    };

    let set_flavor = move |ev: leptos::ev::Event| {
        let f = Flavor::parse(&event_target_value(&ev));
        flavor.set(f);
        address.set(if f == Flavor::Github { "https://github.com".into() } else { String::new() });
    };

    view! {
        <h2>"GitHub and JIRA"</h2>
        <p class="muted small">
            "Connections fetch the title and state of the issues and PRs your cards reference, and let you "
            "import issues as cards. Without a token only public issues work (GitHub also limits anonymous "
            "requests to 60 an hour)."
        </p>
        <Suspense fallback=|| ()>
            {move || list.get().map(|r| match r {
                Ok(l) if l.is_empty() => view! { <p class="muted">"No connections yet."</p> }.into_any(),
                Ok(l) => view! {
                    <table class="list connections">
                        <tr><th>"Name"</th><th>"Kind"</th><th>"Address"</th><th>"Status"</th><th></th></tr>
                        {l.into_iter().map(|i| view! { <ConnectionRow i=i now ctl /> }).collect_view()}
                    </table>
                }.into_any(),
                Err(e) => view! { <p class="error">{e.to_string()}</p> }.into_any(),
            })}
        </Suspense>

        <form class="row connection-form" on:submit=move |ev| { ev.prevent_default(); add(); }>
            <label>"Kind"
                <select on:change=set_flavor>
                    <option value="github">"GitHub"</option>
                    <option value="jira-cloud">"JIRA Cloud"</option>
                    <option value="jira-server">"JIRA Server / Data Center"</option>
                </select>
            </label>
            <label>"Address"
                <input type="url" bind:value=address required
                    placeholder=move || if flavor.get() == Flavor::JiraCloud { "https://acme.atlassian.net" } else { "https://issues.example.com" } />
            </label>
            <Show when=move || flavor.get() != Flavor::Github>
                <label title="For scoped JIRA Cloud tokens, use https://api.atlassian.com/ex/jira/<cloudId>">"API address"
                    <input type="url" bind:value=api_address placeholder="optional: the address" />
                </label>
            </Show>
            <label>"Name" <input type="text" bind:value=name placeholder="optional" /></label>
            <Show when=move || flavor.get() == Flavor::JiraCloud>
                <label>"Account email" <input type="email" bind:value=email /></label>
            </Show>
            <label>
                {move || match flavor.get() {
                    Flavor::Github => "Token",
                    Flavor::JiraCloud => "API token",
                    Flavor::JiraServer => "Personal access token",
                }}
                <input type="password" bind:value=token placeholder="optional" autocomplete="off" />
            </label>
            <button type="submit" disabled=move || busy.get() || address.with(|a| a.trim().is_empty())
                || (flavor.get() == Flavor::JiraCloud && token.with(|t| !t.trim().is_empty()) && email.with(|e| e.trim().is_empty()))>
                "Add"
            </button>
        </form>
        <p class="muted small">
            "GitHub: a fine-grained token with read access to issues and pull requests (or a classic one with "
            <code>"repo"</code>"). JIRA Cloud: an API token of your Atlassian account. JIRA Server / Data Center: "
            "a personal access token. Tokens are stored encrypted and never shown again."
        </p>
        {move || error.get().map(|e| view! { <p class="error">{e}</p> })}
    }
}

#[component]
fn ConnectionRow(
    i: Integration,
    now: ReadSignal<f64>,
    ctl: Ctl,
) -> impl IntoView {
    let busy = ctl.busy;
    let id = i.id;
    let editing = RwSignal::new(false);
    let token = RwSignal::new(String::new());
    let kind = kind_label(&i);
    // JIRA Cloud signs in with the account email and an API token
    let cloud = i.kind == IntegrationKind::Jira
        && (i.auth == IntegrationAuth::Basic || i.base_url.contains(".atlassian.net"));
    let has_secret = i.has_secret;
    let email = RwSignal::new(i.username.clone().unwrap_or_default());
    let jira = i.kind == IntegrationKind::Jira;
    let editing_api = RwSignal::new(false);
    let api_address = RwSignal::new(i.api_url.clone());
    // shown when the API is not where the address says
    let own_api = (i.api_url != i.base_url).then(|| i.api_url.clone()).filter(|_| jira);
    let name = i.name.clone();
    let checked = i.checked_at;
    let status = match (&i.last_error, &i.account) {
        (Some(e), _) => view! { <span class="error">{e.clone()}</span> }.into_any(),
        (None, Some(a)) => view! { <span>{a.clone()}</span> }.into_any(),
        (None, None) => view! { <span class="muted">"not checked"</span> }.into_any(),
    };
    let save = move || {
        let secret = token.get_untracked().trim().to_string();
        if secret.is_empty() {
            return;
        }
        let (auth, username) = if cloud {
            (IntegrationAuth::Basic, Some(email.get_untracked().trim().to_string()))
        } else {
            (IntegrationAuth::Token, None)
        };
        ctl.run(async move {
            api::update_integration(id, UpdateIntegration { auth: Some(auth), secret: Some(secret), username, ..Default::default() }).await?;
            token.try_set(String::new());
            editing.try_set(false);
            Ok(())
        });
    };
    view! {
        <tr>
            <td>{i.name.clone()}</td>
            <td>{kind}</td>
            <td class="muted">
                {i.base_url.clone()}
                {own_api.map(|a| view! { <div class="small">"API: " {a}</div> })}
            </td>
            <td class="status">
                {status}
                {move || checked.map(|t| view! { <div class="muted small">"checked " {ago(t, now.get())}</div> })}
            </td>
            <td class="actions">
                <button class="link small" disabled=move || busy.get()
                    on:click=move |_| ctl.run(async move { api::check_integration(id).await.map(|_| ()) })>"Check"</button>
                <button class="link small" on:click=move |_| editing.update(|e| *e = !*e)>
                    {if has_secret { "Replace token" } else { "Add token" }}
                </button>
                <Show when=move || jira>
                    <button class="link small" on:click=move |_| editing_api.update(|e| *e = !*e)>"API address"</button>
                </Show>
                <Show when=move || has_secret>
                    <button class="link small" disabled=move || busy.get() on:click=move |_| {
                        ctl.run(async move {
                            api::update_integration(id, UpdateIntegration { auth: Some(IntegrationAuth::None), ..Default::default() }).await.map(|_| ())
                        })
                    }>"Remove token"</button>
                </Show>
                <button class="link small" disabled=move || busy.get() on:click={
                    let name = name.clone();
                    move |_| {
                        if window().confirm_with_message(&format!("Remove the connection \"{name}\"?")).unwrap_or(false) {
                            ctl.run(async move { api::delete_integration(id).await });
                        }
                    }
                }>"Remove"</button>
            </td>
        </tr>
        <Show when=move || editing.get()>
            <tr>
                <td colspan="5">
                    <form class="row" on:submit=move |ev| { ev.prevent_default(); save(); }>
                        <Show when=move || cloud>
                            <input type="email" bind:value=email placeholder="account email" />
                        </Show>
                        <input type="password" bind:value=token autocomplete="off" placeholder="new token" />
                        <button type="submit" disabled=move || busy.get() || token.with(|t| t.trim().is_empty())>"Save"</button>
                    </form>
                </td>
            </tr>
        </Show>
        <Show when=move || editing_api.get()>
            <tr>
                <td colspan="5">
                    <form class="row" on:submit=move |ev| {
                        ev.prevent_default();
                        let api_url = Some(api_address.get_untracked());
                        ctl.run(async move {
                            api::update_integration(id, UpdateIntegration { api_url, ..Default::default() }).await?;
                            editing_api.try_set(false);
                            Ok(())
                        });
                    }>
                        <input type="url" bind:value=api_address placeholder="empty: the address" title="For scoped JIRA Cloud tokens, use https://api.atlassian.com/ex/jira/<cloudId>" />
                        <button type="submit" disabled=move || busy.get()>"Save"</button>
                    </form>
                </td>
            </tr>
        </Show>
    }
}
