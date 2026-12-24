//! The skills this application makes available to other agents.

use crate::rahti::a2a::{self, Agent, Message, Reply, Skill};

/// Every skill the Agent Card advertises. A2A has one endpoint and does not
/// route by skill, so `reply` decides which one a message is for.
const SKILLS: &[Skill] = &[Skill {
    id: "application-info",
    name: "Application information",
    description: "Returns the public application name and version.",
    tags: &["application", "information"],
    examples: &["What is this application?"],
}];

pub(super) fn routes() -> axum::Router {
    a2a::routes(
        Agent {
            name: env!("CARGO_PKG_NAME"),
            description: "Answers with the application's name and version.",
            version: env!("CARGO_PKG_VERSION"),
            skills: SKILLS,
            provider: None,
            documentation_url: None,
            icon_url: None,
        },
        reply,
    )
}

/// Answer one message.
///
/// `message.text` and `message.data` are what the caller sent,
/// `message.context_id` names the conversation, and `message.caller` is the
/// verified name of the credential it used. Answer with `Reply::text`,
/// `Reply::data`, or `Reply::task` for work that outlives the request.
///
/// Return `rahti::Error::new` with a 4xx status when the caller's message is
/// the problem: its text reaches the caller. Any other error is reported to
/// the caller as an internal failure without its text.
async fn reply(_message: Message) -> rahti::Result<Reply> {
    Ok(Reply::text(format!(
        "{} {}",
        env!("CARGO_PKG_NAME"),
        env!("CARGO_PKG_VERSION")
    )))
}
