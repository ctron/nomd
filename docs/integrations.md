# GitHub and JIRA

References to GitHub issues/PRs and JIRA issues show their state on the card (open, draft, merged,
the JIRA status) and, in the side panel, their title. nomd never writes to GitHub or JIRA.

## Connections

Add a connection per system under **Settings → GitHub and JIRA**, any number of JIRA instances
included:

- **GitHub** (github.com or GitHub Enterprise): a fine-grained token with read access to issues and
  pull requests, or a classic token with `repo`.
- **JIRA Cloud**: your Atlassian account email and an API token.
- **JIRA Server / Data Center**: a personal access token.
- A JIRA whose REST API is not under its web address (e.g. behind a gateway) takes an **API
  address** as well; it can be changed later.
- **No token**: only public issues. GitHub then allows 60 requests an hour; nomd waits when the
  limit is reached.

For a **JIRA Cloud API token with scopes**, use your Jira site URL as **Address**
(for example, `https://acme.atlassian.net`) and enter
`https://api.atlassian.com/ex/jira/<cloudId>` as **API address**. Find the site’s
Cloud ID at `https://acme.atlassian.net/_edge/tenant_info` or in Atlassian
Administration. Use your account email and scoped token in the usual fields.
Issue links still point to the Jira site. Leave the API address blank for a
standard unscoped Cloud token.
[Atlassian token setup](https://support.atlassian.com/atlassian-account/docs/manage-api-tokens-for-your-atlassian-account)
· [Find your Cloud ID](https://support.atlassian.com/jira/kb/retrieve-my-atlassian-sites-cloud-id/)

Tokens are stored encrypted (the key is `data_dir/secrets.key`) and never shown again.

## Refreshing

References are matched to a connection by host. They are fetched when added, with **↻ refresh** in
the side panel, and in the background (open cards every `[integrations] refresh`, 15 minutes by
default; done cards daily).

## Importing and closing

- **Import** (toolbar) searches a connection (GitHub search syntax, or JQL) and makes cards from
  the results, with their kind (bug, feature, task) and status taken from the issue. Issues that a
  card references already are marked and skipped.
- When everything a card references is closed or merged, the card shows a **✓** chip and the side
  panel offers **Mark done**.
