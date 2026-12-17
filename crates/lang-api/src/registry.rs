//! [`ServiceRegistry`]: which language services serve which language.

use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::{App, Global};

use crate::{Capability, LanguageId, LanguageService};

/// Priority of a provider; higher wins. Native engines should outrank LSP,
/// which should outrank generic plugins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct ServicePriority(i32);

impl ServicePriority {
    pub const PLUGIN: Self = Self(-100);
    pub const LSP: Self = Self(0);
    pub const NATIVE: Self = Self(100);

    pub fn new(priority: i32) -> Self {
        Self(priority)
    }

    pub fn get(self) -> i32 {
        self.0
    }
}

struct Entry {
    priority: ServicePriority,
    service: Arc<dyn LanguageService>,
}

/// Maps each language to its services, ordered by priority. Several services
/// may serve one language (for example LSP plus a plugin); callers either ask
/// the best one that [supports](LanguageService::supports) a capability or
/// merge results from all of them. Stored as a GPUI global.
#[derive(Default)]
pub struct ServiceRegistry {
    services: HashMap<LanguageId, Vec<Entry>>,
}

impl Global for ServiceRegistry {}

impl std::fmt::Debug for ServiceRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut map = f.debug_map();
        for (language, entries) in &self.services {
            let ids: Vec<_> = entries.iter().map(|entry| entry.service.id()).collect();
            map.entry(language, &ids);
        }
        map.finish()
    }
}

impl ServiceRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// The registry global, created empty on first use.
    pub fn global_mut(cx: &mut App) -> &mut Self {
        cx.default_global::<Self>()
    }

    pub fn try_global(cx: &App) -> Option<&Self> {
        cx.try_global::<Self>()
    }

    /// Add `service` for `language`. A service with the same
    /// [id](LanguageService::id) for that language is replaced. Equal
    /// priorities keep registration order.
    pub fn register(
        &mut self,
        language: LanguageId,
        priority: ServicePriority,
        service: Arc<dyn LanguageService>,
    ) {
        let entries = self.services.entry(language).or_default();
        let id = service.id();
        entries.retain(|entry| entry.service.id() != id);
        let index = entries.partition_point(|entry| entry.priority >= priority);
        entries.insert(index, Entry { priority, service });
    }

    /// Remove the service with `id` from every language. Returns whether any
    /// was removed.
    pub fn unregister(&mut self, id: &str) -> bool {
        let mut removed = false;
        for entries in self.services.values_mut() {
            let before = entries.len();
            entries.retain(|entry| entry.service.id().as_ref() != id);
            removed |= entries.len() != before;
        }
        self.services.retain(|_, entries| !entries.is_empty());
        removed
    }

    /// All services for `language`, highest priority first.
    pub fn services(&self, language: &LanguageId) -> Vec<Arc<dyn LanguageService>> {
        self.services
            .get(language)
            .map(|entries| entries.iter().map(|entry| entry.service.clone()).collect())
            .unwrap_or_default()
    }

    /// The highest-priority service for `language` that supports `capability`.
    pub fn best(
        &self,
        language: &LanguageId,
        capability: Capability,
    ) -> Option<Arc<dyn LanguageService>> {
        self.services
            .get(language)?
            .iter()
            .find(|entry| entry.service.supports(capability))
            .map(|entry| entry.service.clone())
    }

    /// Every service for `language` that supports `capability`, highest
    /// priority first, for requests whose results are merged.
    pub fn all_supporting(
        &self,
        language: &LanguageId,
        capability: Capability,
    ) -> Vec<Arc<dyn LanguageService>> {
        self.services
            .get(language)
            .into_iter()
            .flatten()
            .filter(|entry| entry.service.supports(capability))
            .map(|entry| entry.service.clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DocumentChange, DocumentId, DocumentSnapshot};
    use gpui_kit::SharedString;

    struct Fake {
        id: &'static str,
        caps: Vec<Capability>,
    }

    impl LanguageService for Fake {
        fn id(&self) -> SharedString {
            self.id.into()
        }
        fn supports(&self, capability: Capability) -> bool {
            self.caps.contains(&capability)
        }
        fn open_document(&self, _: &DocumentSnapshot) -> anyhow::Result<()> {
            Ok(())
        }
        fn change_document(&self, _: &DocumentId, _: &DocumentChange) -> anyhow::Result<()> {
            Ok(())
        }
        fn close_document(&self, _: &DocumentId) -> anyhow::Result<()> {
            Ok(())
        }
    }

    fn fake(id: &'static str, caps: &[Capability]) -> Arc<dyn LanguageService> {
        Arc::new(Fake {
            id,
            caps: caps.to_vec(),
        })
    }

    #[test]
    fn orders_by_priority_and_capability() {
        let rust = LanguageId::from("rust");
        let mut registry = ServiceRegistry::new();
        registry.register(
            rust.clone(),
            ServicePriority::LSP,
            fake("lsp", &[Capability::Completion, Capability::Hover]),
        );
        registry.register(
            rust.clone(),
            ServicePriority::NATIVE,
            fake("native", &[Capability::Hover]),
        );
        registry.register(
            rust.clone(),
            ServicePriority::PLUGIN,
            fake("plugin", &[Capability::Completion]),
        );

        let ids = |services: Vec<Arc<dyn LanguageService>>| {
            services
                .iter()
                .map(|service| service.id().to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(registry.services(&rust)), ["native", "lsp", "plugin"]);
        assert_eq!(
            registry
                .best(&rust, Capability::Hover)
                .unwrap()
                .id()
                .as_ref(),
            "native"
        );
        assert_eq!(
            registry
                .best(&rust, Capability::Completion)
                .unwrap()
                .id()
                .as_ref(),
            "lsp"
        );
        assert_eq!(
            ids(registry.all_supporting(&rust, Capability::Completion)),
            ["lsp", "plugin"]
        );
        assert!(registry.best(&rust, Capability::Rename).is_none());
        assert!(registry.services(&"java".into()).is_empty());

        registry.register(rust.clone(), ServicePriority::LSP, fake("native", &[]));
        assert_eq!(ids(registry.services(&rust)), ["lsp", "native", "plugin"]);

        assert!(registry.unregister("lsp"));
        assert!(!registry.unregister("lsp"));
        assert_eq!(ids(registry.services(&rust)), ["native", "plugin"]);
    }

    #[gpui_kit::test]
    fn lives_in_a_global(cx: &mut gpui_kit::TestAppContext) {
        cx.update(|cx| {
            ServiceRegistry::global_mut(cx).register(
                "rust".into(),
                ServicePriority::LSP,
                fake("lsp", &[Capability::Hover]),
            );
            let registry = ServiceRegistry::try_global(cx).unwrap();
            assert_eq!(registry.services(&"rust".into()).len(), 1);
        });
    }
}
