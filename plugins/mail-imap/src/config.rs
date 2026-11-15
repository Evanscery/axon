use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct MailConfig {
    /// Mail accounts to watch and send from.
    #[schemars(extend("x-level" = "basic"))]
    pub accounts: Vec<Account>,
    /// Account used for new mail when none is named. Empty: the first account.
    #[schemars(extend("x-level" = "basic"))]
    pub default_account: String,
    /// At the very first connection of an account, hand over this many of its newest
    /// existing messages. 0: only mail that arrives from then on.
    #[schemars(extend("x-level" = "advanced"))]
    pub backfill: u32,
    /// Renew the IDLE command this often, in minutes. Servers drop an IDLE after 30.
    #[schemars(extend("x-level" = "advanced"))]
    pub idle_minutes: u32,
    /// Characters of a mail's text handed over with each new mail.
    #[schemars(extend("x-level" = "advanced"))]
    pub body_chars: usize,
    /// Read this many of the newest sent messages once, to learn whom the user writes to.
    /// 0: off.
    #[schemars(extend("x-level" = "advanced"))]
    pub learn_sent: u32,
    /// Keep a copy of sent mail in the Sent folder, when the server marks one.
    #[schemars(extend("x-level" = "advanced"))]
    pub save_sent: bool,
    /// Let the assistant send mail without the user confirming each draft.
    #[schemars(extend("x-level" = "advanced"))]
    pub model_may_send: bool,
}

impl Default for MailConfig {
    fn default() -> Self {
        MailConfig {
            accounts: Vec::new(),
            default_account: String::new(),
            backfill: 0,
            idle_minutes: 25,
            body_chars: 6000,
            learn_sent: 200,
            save_sent: true,
            model_may_send: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Security {
    /// TLS from the first byte (ports 993 and 465).
    #[default]
    Tls,
    /// Plain connection upgraded with STARTTLS (ports 143 and 587).
    Starttls,
    /// No encryption. Only for a server on this machine.
    None,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Account {
    /// Short name of the account, e.g. `work`.
    #[schemars(extend("x-level" = "basic"))]
    pub id: String,
    /// Mail address, e.g. `me@example.com`.
    #[schemars(extend("x-level" = "basic"))]
    pub address: String,
    /// Name shown to recipients.
    #[schemars(extend("x-level" = "basic"))]
    pub name: String,
    /// Login name. Empty: the address.
    #[schemars(extend("x-level" = "advanced"))]
    pub username: String,
    /// Password or app password. Kept in the secret store, never in the config.
    #[serde(skip_serializing)]
    #[schemars(extend("x-level" = "basic", "x-secret" = true))]
    pub password: String,
    #[schemars(extend("x-level" = "basic"))]
    pub imap_host: String,
    #[schemars(extend("x-level" = "advanced"))]
    pub imap_port: u16,
    #[schemars(extend("x-level" = "advanced"))]
    pub imap_security: Security,
    #[schemars(extend("x-level" = "basic"))]
    pub smtp_host: String,
    #[schemars(extend("x-level" = "advanced"))]
    pub smtp_port: u16,
    #[schemars(extend("x-level" = "advanced"))]
    pub smtp_security: Security,
    /// Folder watched for new mail.
    #[schemars(extend("x-level" = "advanced"))]
    pub folder: String,
}

impl Default for Account {
    fn default() -> Self {
        Account {
            id: String::new(),
            address: String::new(),
            name: String::new(),
            username: String::new(),
            password: String::new(),
            imap_host: String::new(),
            imap_port: 993,
            imap_security: Security::Tls,
            smtp_host: String::new(),
            smtp_port: 465,
            smtp_security: Security::Tls,
            folder: "INBOX".into(),
        }
    }
}

impl Account {
    pub fn login(&self) -> &str {
        if self.username.trim().is_empty() {
            &self.address
        } else {
            &self.username
        }
    }

    /// The secret field holding this account's password.
    pub fn secret_field(&self) -> String {
        format!("accounts.{}.password", self.id)
    }

    pub fn domain(&self) -> &str {
        self.address.rsplit_once('@').map(|(_, d)| d).unwrap_or("localhost")
    }
}

impl MailConfig {
    pub fn account(&self, id: &str) -> Option<&Account> {
        self.accounts.iter().find(|a| a.id == id)
    }

    pub fn default_account(&self) -> Option<&Account> {
        self.account(&self.default_account)
            .or_else(|| self.accounts.first())
    }
}
