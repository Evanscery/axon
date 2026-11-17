//! What the model is told on a call, and the mark it ends a call with.

use crate::config::VoiceConfig;
use axon_contracts::call::{Call, Direction};
use axon_kernel::{FluentValue, I18n};

/// The model puts this at the end of its last line; it ends the call and is never spoken.
pub const BYE: &str = "[end]";
/// The languages the prompt is written in.
const WRITTEN: [&str; 3] = ["en", "zh-CN", "ja"];

/// Takes `BYE` out of an answer that arrives in pieces: text is passed on as soon as it
/// cannot be the start of the mark, and nothing after the mark is passed on.
#[derive(Default)]
pub struct Cut {
    held: String,
    pub ended: bool,
}

impl Cut {
    pub fn feed(&mut self, text: &str) -> String {
        if self.ended {
            return String::new();
        }
        self.held.push_str(text);
        if let Some(at) = self.held.find(BYE) {
            self.ended = true;
            let mut out = std::mem::take(&mut self.held);
            out.truncate(at);
            return out;
        }
        // Keep what could still become the mark.
        let keep = (1..BYE.len())
            .rev()
            .find(|n| self.held.ends_with(&BYE[..*n]))
            .unwrap_or(0);
        let rest = self.held.split_off(self.held.len() - keep);
        std::mem::replace(&mut self.held, rest)
    }

    /// What was held back, when the answer is complete.
    pub fn rest(&mut self) -> String {
        std::mem::take(&mut self.held)
    }
}

/// The locale the prompt for a call in `language` is written in.
fn written(language: &str) -> Option<&'static str> {
    let primary = language.split('-').next().unwrap_or(language);
    WRITTEN
        .iter()
        .copied()
        .find(|l| l.eq_ignore_ascii_case(language))
        .or_else(|| WRITTEN.iter().copied().find(|l| l.split('-').next() == Some(primary)))
}

pub struct Texts {
    pub system: String,
    pub connected: String,
    pub quiet: String,
}

pub fn texts(i18n: &I18n, cfg: &VoiceConfig, call: &Call, profile: &[String], now: &str) -> Texts {
    let locale = written(&call.language).unwrap_or("en");
    let t = |key: &str, args: &[(&str, FluentValue)]| i18n.t_in(locale, key, args);
    let user = match cfg.on_behalf_of.trim() {
        "" => t("voice-user-unnamed", &[]),
        name => name.to_string(),
    };
    let peer = match &call.peer_name {
        Some(name) if !name.is_empty() => format!("{name} ({})", call.peer),
        _ => call.peer.clone(),
    };
    let user_arg = || ("user", FluentValue::from(user.clone()));
    let out = call.direction == Direction::Out;
    let mut parts = vec![t(if out { "voice-role-out" } else { "voice-role-in" }, &[user_arg(), ("peer", peer.into())])];
    parts.push(if out {
        t("voice-goal", &[("goal", call.goal.clone().into())])
    } else {
        t("voice-goal-in", &[user_arg()])
    });
    parts.push(match (cfg.announce, out) {
        (true, true) => t("voice-announce-out", &[user_arg()]),
        (true, false) => t("voice-announce-in", &[user_arg()]),
        (false, _) => t("voice-no-announce", &[]),
    });
    parts.push(match written(&call.language) {
        Some(_) => t("voice-language", &[]),
        None => t("voice-language-other", &[("code", call.language.clone().into())]),
    });
    parts.push(t("voice-now", &[("now", now.to_string().into())]));
    if !profile.is_empty() {
        let lines: Vec<String> = profile.iter().map(|p| format!("- {p}")).collect();
        parts.push(format!("{}\n{}", t("voice-profile", &[user_arg()]), lines.join("\n")));
    }
    parts.push(t("voice-rules", &[user_arg(), ("bye", BYE.into())]));
    if !cfg.instructions.trim().is_empty() {
        parts.push(cfg.instructions.trim().to_string());
    }
    Texts {
        system: parts.join("\n\n"),
        connected: t("voice-connected", &[]),
        quiet: t("voice-quiet", &[]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn through(pieces: &[&str]) -> (String, bool) {
        let mut cut = Cut::default();
        let mut out: String = pieces.iter().map(|p| cut.feed(p)).collect();
        out.push_str(&cut.rest());
        (out, cut.ended)
    }

    #[test]
    fn the_mark_is_taken_out_however_the_answer_is_cut_up() {
        assert_eq!(through(&["Thank you. Goodbye. [end]"]), ("Thank you. Goodbye. ".into(), true));
        assert_eq!(through(&["Goodbye.", " [", "en", "d]", " and more"]), ("Goodbye. ".into(), true));
        assert_eq!(through(&["Good", "bye.[e", "nd]"]), ("Goodbye.".into(), true));
    }

    #[test]
    fn what_only_looks_like_the_mark_is_spoken() {
        assert_eq!(through(&["Press [", "1] to go on."]), ("Press [1] to go on.".into(), false));
        assert_eq!(through(&["It ends with [en"]), ("It ends with [en".into(), false));
        assert_eq!(through(&["こんにちは。", "[", "はい]"]), ("こんにちは。[はい]".into(), false));
    }

    #[test]
    fn text_is_not_held_longer_than_it_has_to_be() {
        let mut cut = Cut::default();
        assert_eq!(cut.feed("Hello, "), "Hello, ");
        assert_eq!(cut.feed("one moment ["), "one moment ");
        assert_eq!(cut.feed("x"), "[x");
    }
}
