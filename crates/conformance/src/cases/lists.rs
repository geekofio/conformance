//! `listForbiddenAttempts`, `listAgents`, `listKinds` and `readPublished`.

use std::collections::HashSet;

use serde::Deserialize;
use serde::de::DeserializeOwned;

use super::api::{self, read, segment};
use crate::context::{Client, Context};
use crate::credentials::Secret;
use crate::model::Stop;

/// A page that says `more` is followed at most this often.
const MAX_PAGES: usize = 100;

/// Whether `listForbiddenAttempts` has this attempt under this agent.
pub(crate) async fn attempt_listed(
    context: &Context<'_>,
    agent: &str,
    action: &str,
    resource: (&str, &str),
) -> Result<bool, Stop> {
    #[derive(Deserialize)]
    struct Page {
        attempts: Vec<Attempt>,
        more: bool,
    }
    #[derive(Deserialize)]
    struct Attempt {
        sequence: u64,
        agent: Option<String>,
        action: String,
        resource: Resource,
    }
    #[derive(Deserialize)]
    struct Resource {
        r#type: String,
        id: String,
    }
    let mut after = None;
    for _ in 0..MAX_PAGES {
        let path = match after {
            Some(after) => format!("/v0/steward/forbidden-attempts?after={after}"),
            None => "/v0/steward/forbidden-attempts".to_owned(),
        };
        let page: Page = read(context, &path).await?;
        let found = page.attempts.iter().any(|attempt| {
            attempt.agent.as_deref() == Some(agent)
                && attempt.action == action
                && (
                    attempt.resource.r#type.as_str(),
                    attempt.resource.id.as_str(),
                ) == resource
        });
        if found {
            return Ok(true);
        }
        if !page.more {
            return Ok(false);
        }
        let last = page.attempts.last().map(|attempt| attempt.sequence);
        if last <= after {
            return Err(context.errored("a page of forbidden attempts did not move on"));
        }
        after = last;
    }
    Err(context.errored("there are too many pages of forbidden attempts to read"))
}

#[derive(Deserialize)]
pub(crate) struct Listed {
    pub(crate) id: String,
    pub(crate) status: String,
    pub(crate) parent: Option<String>,
}

/// Every agent `listAgents` gives.
pub(crate) async fn list_agents(context: &Context<'_>) -> Result<Vec<Listed>, Stop> {
    #[derive(Deserialize)]
    struct Page {
        agents: Vec<Listed>,
        more: bool,
    }
    let mut agents: Vec<Listed> = Vec::new();
    let mut seen = HashSet::new();
    let mut path = "/v0/steward/agents".to_owned();
    for _ in 0..MAX_PAGES {
        let page: Page = read(context, &path).await?;
        let last = page.agents.last().map(|agent| agent.id.clone());
        let mut moved = false;
        for agent in page.agents {
            moved |= seen.insert(agent.id.clone());
            agents.push(agent);
        }
        if !page.more {
            return Ok(agents);
        }
        let Some(last) = last.filter(|_| moved) else {
            return Err(context.errored("a page of agents did not move on"));
        };
        path = format!("/v0/steward/agents?after={}", segment(&last));
    }
    Err(context.errored("there are too many pages of agents to read"))
}

/// A published read, with no token.
async fn open<T: DeserializeOwned>(
    client: &Client<'_, '_>,
    path: &str,
    tokens: &[Secret],
) -> Result<T, Stop> {
    let call = client.get(path).must_not_hold(tokens).no_secrets();
    let response = call.send().await?;
    response.expect_listed(200)?;
    response.json()
}

#[derive(Deserialize)]
pub(crate) struct Kind {
    pub(crate) name: String,
    pub(crate) actions: Vec<String>,
}

/// Every entry `listKinds` gives at one base URL, a repeated one each time, and each answer
/// searched for `tokens`.
pub(crate) async fn list_kinds(
    context: &Context<'_>,
    client: &Client<'_, '_>,
    tokens: &[Secret],
) -> Result<Vec<Kind>, Stop> {
    #[derive(Deserialize)]
    struct Page {
        kinds: Vec<Kind>,
        more: bool,
    }
    let mut kinds: Vec<Kind> = Vec::new();
    let mut seen = HashSet::new();
    let mut path = "/v0/kinds".to_owned();
    for _ in 0..MAX_PAGES {
        let page: Page = open(client, &path, tokens).await?;
        let last = page.kinds.last().map(|kind| kind.name.clone());
        let mut moved = false;
        for kind in page.kinds {
            moved |= seen.insert(kind.name.clone());
            kinds.push(kind);
        }
        if !page.more {
            return Ok(kinds);
        }
        let Some(last) = last.filter(|_| moved) else {
            return Err(context.errored("a page of kinds did not move on"));
        };
        path = format!("/v0/kinds?after={}", api::segment(&last));
    }
    Err(context.errored("there are too many pages of kinds to read"))
}

pub(crate) async fn read_published(client: &Client<'_, '_>, tokens: &[Secret]) -> Result<(), Stop> {
    #[derive(Deserialize)]
    struct Published {
        #[serde(rename = "testInstance")]
        _test_instance: bool,
    }
    let _: Published = open(client, "/v0/published", tokens).await?;
    Ok(())
}
