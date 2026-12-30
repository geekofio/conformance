//! A suite writes nothing to a gateway whose `readPublished` does not say `testInstance: true`.
//! Nothing overrides this.

use serde::Deserialize;

use crate::call::object;
use crate::context::{Client, Context};

const READ: &str = "GET /v0/published";

#[derive(Deserialize)]
struct Published {
    #[serde(rename = "testInstance")]
    test_instance: bool,
}

async fn declared(client: Client<'_, '_>) -> Result<(), String> {
    let response = client
        .get("/v0/published")
        .send()
        .await
        .map_err(|stop| format!("{READ} failed: {}", stop.reason))?;
    if response.status != 200 {
        return Err(format!("{READ} answered {}", response.status));
    }
    match object::<Published>(response.body()) {
        Some(published) if published.test_instance => Ok(()),
        Some(_) => Err("the gateway says it is not a test instance".to_owned()),
        None => Err(format!("the answer to {READ} could not be interpreted")),
    }
}

/// Why nothing may be written, if so. Base URLs that differ must each declare it: they could
/// lead to different gateways.
pub(crate) async fn check(context: &Context<'_>, one_url: bool) -> Result<(), String> {
    let refusal = |which: &str, why: String| format!("nothing is written{which}: {why}");
    if one_url {
        return declared(context.agents())
            .await
            .map_err(|why| refusal("", why));
    }
    declared(context.agents())
        .await
        .map_err(|why| refusal(", asked at the agents' base URL", why))?;
    declared(context.people())
        .await
        .map_err(|why| refusal(", asked at the people's base URL", why))
}
