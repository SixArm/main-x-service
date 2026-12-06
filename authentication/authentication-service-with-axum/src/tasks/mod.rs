//! axa CLI tasks.
//!
//! axa [`Task`](axa::task::Task) implementations, registered in
//! `App::register_tasks` (see [`crate::app`]).
//!
//! - [`attributes::UserAttributes`](crate::tasks::attributes::UserAttributes) (`user_attributes`) — the operator
//!   surface for ABAC attribute assignment
//!   (`agents/share/authorization-attributes.md` §6).

pub mod attributes;
