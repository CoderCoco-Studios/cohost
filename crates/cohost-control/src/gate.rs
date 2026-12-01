//! The config gate (CTRL-GATE-001): the refusal of a start, restart, launch or delivery while the settings store cannot be used.

use cohost_store::error::StoreError;
use cohost_store::store::{StoreOptions, StoreProblem, check_store};

/// The refusal text for a list of store problems: `None` when there is none, otherwise one line naming the problem count and the first
/// problem (its path, or for a store or key problem its cause) and pointing at the dashboard's recovery screen and `mise run config:check`.
// @spec CTRL-GATE-001
pub fn config_refusal(problems: &[StoreProblem]) -> Option<String> {
    let first = problems.first()?;
    let n = problems.len();
    let what = [
        first.path.as_deref(),
        Some(first.cause.as_str()),
        Some(first.message.as_str()),
    ]
    .into_iter()
    .flatten()
    .find(|s| !s.is_empty())
    .unwrap_or("");
    Some(format!(
        "the settings store cannot be used ({n} problem{}; first: {what}): fix it on the dashboard's recovery screen (mise run dashboard) or with mise run config:check, then try again",
        if n == 1 { "" } else { "s" }
    ))
}

/// The refusal for the store `opts` names, read fresh by the store's own `check_store`; a failure the check itself hits is returned.
// @spec CTRL-GATE-001
pub fn check_refusal(opts: &StoreOptions) -> Result<Option<String>, StoreError> {
    Ok(config_refusal(&check_store(opts)?))
}
