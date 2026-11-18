//! Signing the user in to a service in their browser (OAuth). Each plugin that does it
//! offers its own `*.sign_in` capability; they all answer with this.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SignInPage {
    /// The service's own sign-in page, to open in a browser.
    pub url: String,
}
