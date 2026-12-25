//! Every model micro knows, of every type, and the operations each type accepts, with the
//! credential each request needs resolved at the time it is made.
//!
//! This is what a script runtime calls for `models.generateImages()` and `models.classify()`.

use crate::typed::AssistantImages;
use crate::typed::ClassifierContext;
use crate::typed::ClassifierResult;
use crate::typed::ImagesContext;
use micro_auth::AuthStore;
use micro_models::Catalog;
use micro_models::ModelDef;
use micro_models::ModelType;
use std::sync::Arc;

/// The catalog and the credentials, shared by everything in a run that calls a model.
#[derive(Clone)]
pub struct ModelRuntime {
    catalog: Arc<Catalog>,
    store: Arc<AuthStore>,
    http: reqwest::Client,
}

impl std::fmt::Debug for ModelRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModelRuntime").finish_non_exhaustive()
    }
}

/// The ledger entry that bills one image or classifier request to the session, at the rates of
/// the model that served it.
pub fn model_call_event(
    operation: &str,
    requested_by: &str,
    model: &ModelDef,
    usage: &crate::typed::PricedUsage,
) -> micro_types::LedgerEvent {
    micro_types::LedgerEvent::ModelCall {
        operation: operation.to_string(),
        requested_by: requested_by.to_string(),
        provider: model.provider.clone(),
        model: model.id.clone(),
        usage: micro_types::Usage {
            input: usage.input,
            output: usage.output,
            cache_read: usage.cache_read,
            cache_write: usage.cache_write,
        },
        pricing: Some(model.cost.clone()),
    }
}

impl ModelRuntime {
    pub fn new(catalog: Catalog, store: Arc<AuthStore>) -> ModelRuntime {
        ModelRuntime {
            catalog: Arc::new(catalog),
            store,
            http: crate::http_client(),
        }
    }

    /// The models of one type.
    pub fn models_of_type(&self, kind: ModelType) -> Vec<ModelDef> {
        self.catalog
            .models_of_type(kind)
            .into_iter()
            .cloned()
            .collect()
    }

    /// One model of one type.
    pub fn find_of_type(&self, kind: ModelType, provider: &str, id: &str) -> Option<ModelDef> {
        self.catalog.get_of_type(kind, provider, id).cloned()
    }

    /// The models of one type whose provider has a credential.
    pub fn available_of_type(&self, kind: ModelType) -> Vec<ModelDef> {
        self.models_of_type(kind)
            .into_iter()
            .filter(|model| self.has_credential(&model.provider))
            .collect()
    }

    /// Whether a request to `provider` has something to authenticate it with, without asking the
    /// network.
    pub fn has_credential(&self, provider: &str) -> bool {
        self.store.get(provider).is_some()
            || micro_auth::env_names(provider).iter().any(|name| {
                std::env::var(name)
                    .ok()
                    .is_some_and(|value| !value.trim().is_empty())
            })
    }

    /// The credential to send to `provider` now, refreshed if it has expired.
    pub async fn credential(&self, provider: &str) -> Result<String, String> {
        self.store
            .resolve(provider)
            .await
            .map(|credential| credential.token().to_string())
            .map_err(|error| error.to_string())
    }

    /// Generate images with an image model, authenticated as its provider.
    pub async fn generate_images(
        &self,
        model: &ModelDef,
        context: &ImagesContext,
    ) -> AssistantImages {
        match self.credential(&model.provider).await {
            Ok(key) => crate::images::generate_images(&self.http, model, context, &key).await,
            Err(error) => AssistantImages::empty(model).failed(error),
        }
    }

    /// Answer typed questions with a classifier model, authenticated as its provider.
    pub async fn classify(
        &self,
        model: &ModelDef,
        context: &ClassifierContext,
    ) -> ClassifierResult {
        match self.credential(&model.provider).await {
            Ok(key) => crate::classify::classify(&self.http, model, context, &key).await,
            Err(error) => ClassifierResult::empty(model).failed(error),
        }
    }
}
