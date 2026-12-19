//! qurir-core: everything except the UI.
//!
//! The flow of a send:
//! `Workspace::resolve` (inheritance) -> `request::prepare` (variables, auth)
//! -> `script::run_before` -> `HttpClient::send` -> `script::run_after`.
//! `runner::execute` does all of it.
//!
//! Words used here and in the UI: a *workspace* holds requests, environments
//! and *chains* (requests run in order that *capture* values for the next
//! ones). A *sample* is a saved request with its response.

pub mod chain;
pub mod cookie_vault;
pub mod curl;
pub mod env;
pub mod highlight;
pub mod history;
pub mod http;
pub mod json_at;
pub mod model;
pub mod postman;
pub mod pretty;
pub mod request;
pub mod runner;
pub mod script;
pub mod vars;
pub mod workspace;

pub use workspace::Workspace;
