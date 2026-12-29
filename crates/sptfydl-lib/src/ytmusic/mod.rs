//! Contains authentication and search utilities for the youtube music api.
//!
//! Since the api is undocumented, this may stop working at any time.

/// Utilities for preparing authentication for youtube music api requests.
pub mod auth;

pub mod search;
pub use search::{
    parsing::{SearchResult, parse_results},
    raw_search, search, search_retrying,
};
