//! The assistant's notifications sent on to the user's phone by a push service, for a
//! desktop they are away from: ntfy (ntfy.sh or their own server) or a Telegram bot.
//! Both follow `notify.sent`; neither writes anything of its own.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// `{}` → `{}`: sends a test notification, or says why it could not.
pub const NTFY_TEST: &str = "ntfy.test";
/// `{}` → `{}`: the same, through the Telegram bot.
pub const TELEGRAM_TEST: &str = "telegram.test";
/// `{}` → `Vec<Chat>`: the chats that wrote to the bot lately, for finding the user's.
pub const TELEGRAM_CHATS: &str = "telegram.chats";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Chat {
    pub id: String,
    /// The person's or group's name, as Telegram shows it.
    pub name: String,
}
