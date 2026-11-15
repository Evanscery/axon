//! Messages in Project Fluent. The kernel and the UI read the same `.ftl` files, because
//! a notification raised while the UI is not running still has to be in the user's
//! language. A plugin ships its own messages and adds them at start.

use crate::error::{Error, Result};
use fluent_bundle::concurrent::FluentBundle;
use fluent_bundle::{FluentArgs, FluentResource, FluentValue};
use std::collections::HashMap;
use std::sync::RwLock;
use unic_langid::LanguageIdentifier;

pub const FALLBACK_LOCALE: &str = "en";

pub struct I18n {
    bundles: RwLock<HashMap<String, FluentBundle<FluentResource>>>,
    locale: RwLock<String>,
    loaded: std::sync::Mutex<std::collections::HashSet<String>>,
}

impl Default for I18n {
    fn default() -> Self {
        I18n {
            bundles: RwLock::new(HashMap::new()),
            locale: RwLock::new(FALLBACK_LOCALE.to_string()),
            loaded: Default::default(),
        }
    }
}

impl I18n {
    pub fn new(locale: &str) -> Self {
        let i = I18n::default();
        i.set_locale(locale);
        i
    }

    /// Adds messages for a locale. Later additions may not redefine a message.
    pub fn add(&self, locale: &str, ftl: &str) -> Result<()> {
        let langid: LanguageIdentifier = locale
            .parse()
            .map_err(|e| Error::Config(format!("locale {locale}: {e}")))?;
        let resource = FluentResource::try_new(ftl.to_string())
            .map_err(|(_, errs)| Error::Config(format!("messages for {locale}: {errs:?}")))?;
        let mut bundles = self.bundles.write().unwrap();
        let bundle = bundles.entry(locale.to_string()).or_insert_with(|| {
            let mut b = FluentBundle::new_concurrent(vec![langid]);
            // No bidi isolation marks: the text goes into notifications and prompts.
            b.set_use_isolating(false);
            b
        });
        bundle
            .add_resource(resource)
            .map_err(|errs| Error::Config(format!("messages for {locale}: {errs:?}")))
    }

    /// Adds a plugin's messages, once: starting the plugin again adds nothing.
    /// `files` pairs a locale with the text of its `.ftl` file.
    pub fn load(&self, tag: &str, files: &[(&str, &str)]) -> Result<()> {
        if !self.loaded.lock().unwrap().insert(tag.to_string()) {
            return Ok(());
        }
        for (locale, ftl) in files {
            self.add(locale, ftl)?;
        }
        Ok(())
    }

    pub fn locales(&self) -> Vec<String> {
        let mut v: Vec<String> = self.bundles.read().unwrap().keys().cloned().collect();
        v.sort();
        v
    }

    pub fn set_locale(&self, locale: &str) {
        *self.locale.write().unwrap() = locale.to_string();
    }

    pub fn locale(&self) -> String {
        self.locale.read().unwrap().clone()
    }

    /// The message in the current locale.
    pub fn t(&self, key: &str, args: &[(&str, FluentValue<'_>)]) -> String {
        let locale = self.locale();
        self.t_in(&locale, key, args)
    }

    /// The message in `locale`, else in its language without region, else in English,
    /// else the key itself (so a missing message is visible, not blank).
    pub fn t_in(&self, locale: &str, key: &str, args: &[(&str, FluentValue<'_>)]) -> String {
        let bundles = self.bundles.read().unwrap();
        let language = locale.split('-').next().unwrap_or(locale);
        let mut tried: Vec<&str> = vec![locale];
        if let Some(same_language) = bundles
            .keys()
            .find(|k| k.as_str() != locale && k.split('-').next() == Some(language))
        {
            tried.push(same_language);
        }
        tried.push(FALLBACK_LOCALE);

        let mut fargs = FluentArgs::new();
        for (k, v) in args {
            fargs.set(*k, v.clone());
        }
        for loc in tried {
            let Some(bundle) = bundles.get(loc) else {
                continue;
            };
            let Some(pattern) = bundle.get_message(key).and_then(|m| m.value()) else {
                continue;
            };
            let mut errors = vec![];
            return bundle
                .format_pattern(pattern, Some(&fargs), &mut errors)
                .into_owned();
        }
        key.to_string()
    }
}
