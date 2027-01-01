//! Proposals: what an agent suggests (how to file an item, a data format, a
//! sync source) and what the user decided about it.
//!
//! Reserved by `docs/extension-plan.md` (workstream "proposals").

use crate::sources::Source;

/// `raw_objects.kind` of a stored proposal.
pub const KIND_PROPOSAL: &str = "agent_proposal";
/// `raw_objects.kind` of the user's decision on one.
pub const KIND_DECISION: &str = "proposal_decision";

pub static SOURCE: Source = Source::empty("proposals");
