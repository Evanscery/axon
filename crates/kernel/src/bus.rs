use crate::envelope::Event;
use std::sync::Arc;
use tokio::sync::broadcast;

/// In-process event bus. Cheap to clone; every clone publishes to the same channel.
#[derive(Clone)]
pub struct Bus {
    tx: broadcast::Sender<Arc<Event>>,
}

impl Default for Bus {
    fn default() -> Self {
        Bus::new(1024)
    }
}

impl Bus {
    pub fn new(capacity: usize) -> Self {
        let (tx, _) = broadcast::channel(capacity);
        Bus { tx }
    }

    /// Publishes to whoever is subscribed right now. Events are not stored here: a plugin
    /// that must not miss one (mail arriving while the gate restarts) keeps its own queue
    /// in the store and uses the event only as a nudge.
    pub fn publish(&self, event: Event) -> Arc<Event> {
        let event = Arc::new(event);
        let _ = self.tx.send(event.clone());
        event
    }

    /// `pattern` is a topic, a prefix ending in `.*` (`mail.*`), or `*`.
    pub fn subscribe(&self, pattern: &str) -> Subscription {
        Subscription {
            rx: self.tx.subscribe(),
            pattern: pattern.to_string(),
        }
    }
}

pub struct Subscription {
    rx: broadcast::Receiver<Arc<Event>>,
    pattern: String,
}

impl Subscription {
    /// The next matching event; `None` once the bus is gone.
    pub async fn recv(&mut self) -> Option<Arc<Event>> {
        loop {
            match self.rx.recv().await {
                Ok(ev) if topic_matches(&self.pattern, &ev.topic) => return Some(ev),
                Ok(_) => continue,
                Err(broadcast::error::RecvError::Lagged(n)) => {
                    tracing::warn!(pattern = %self.pattern, missed = n, "bus subscriber lagged");
                    continue;
                }
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    }
}

pub fn topic_matches(pattern: &str, topic: &str) -> bool {
    if pattern == "*" {
        return true;
    }
    match pattern.strip_suffix(".*") {
        Some(prefix) => topic
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('.')),
        None => pattern == topic,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns() {
        assert!(topic_matches("*", "mail.received"));
        assert!(topic_matches("mail.*", "mail.received"));
        assert!(topic_matches("mail.received", "mail.received"));
        assert!(!topic_matches("mail.*", "mailbox.received"));
        assert!(!topic_matches("mail.*", "mail"));
        assert!(!topic_matches("mail.received", "mail.sent"));
    }
}
