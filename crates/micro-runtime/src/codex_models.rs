use std::{
    hash::{DefaultHasher, Hash, Hasher},
    sync::Arc,
    time::{Duration, Instant},
};

use micro_auth::{AuthStore, OPENAI_CODEX};
use micro_models::{Catalog, ModelDef};
use tokio::sync::Mutex;

const TTL: Duration = Duration::from_secs(600);

struct AccountCatalog {
    account: String,
    token_fingerprint: u64,
    fetched: Instant,
    models: Arc<[ModelDef]>,
}

static ACCOUNT_CATALOG: Mutex<Option<AccountCatalog>> = Mutex::const_new(None);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Freshness {
    Current,
    Stale,
}

async fn account_listing(
    cached: &mut Option<AccountCatalog>,
    account: &str,
    token: &str,
    fetch: impl Future<Output = micro_models::Result<Vec<ModelDef>>>,
) -> anyhow::Result<(Arc<[ModelDef]>, Freshness)> {
    let mut hasher = DefaultHasher::new();
    token.hash(&mut hasher);
    let fingerprint = hasher.finish();
    let previous = cached.as_ref().filter(|entry| entry.account == account);
    if let Some(entry) = previous
        .filter(|entry| entry.token_fingerprint == fingerprint && entry.fetched.elapsed() < TTL)
    {
        return Ok((entry.models.clone(), Freshness::Current));
    }
    let models: Arc<[ModelDef]> = match fetch.await {
        Ok(models) => models.into(),
        Err(error) => {
            let transient = match &error {
                micro_models::Error::Http { .. } => true,
                micro_models::Error::ListingStatus { status, .. } => {
                    *status == 408 || *status == 429 || *status >= 500
                }
                _ => false,
            };
            if transient && let Some(entry) = previous {
                return Ok((entry.models.clone(), Freshness::Stale));
            }
            if !transient {
                *cached = None;
            }
            return Err(error.into());
        }
    };
    *cached = Some(AccountCatalog {
        account: account.to_owned(),
        token_fingerprint: fingerprint,
        fetched: Instant::now(),
        models: models.clone(),
    });
    Ok((models, Freshness::Current))
}

/// Refresh the signed-in account's catalog independently of environment-wide model discovery.
pub async fn apply(catalog: &mut Catalog, store: &AuthStore) -> anyhow::Result<Freshness> {
    if !store.status_of(OPENAI_CODEX).is_authenticated() {
        *ACCOUNT_CATALOG.lock().await = None;
        return Ok(Freshness::Current);
    }
    let credential = store.resolve(OPENAI_CODEX).await?;
    let token = credential.token();
    let account = micro_auth::codex::account_id(token)
        .ok_or_else(|| anyhow::anyhow!("Codex sign-in has no account identifier"))?;
    let client = reqwest::Client::new();
    let mut cached = ACCOUNT_CATALOG.lock().await;
    let (models, freshness) = account_listing(
        &mut cached,
        &account,
        token,
        micro_models::fetch_codex(&client, token, &account),
    )
    .await?;
    drop(cached);
    catalog.apply_codex_listing(&models);
    Ok(freshness)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::ready;

    fn failure(status: u16) -> micro_models::Error {
        micro_models::Error::ListingStatus {
            provider: OPENAI_CODEX,
            status,
        }
    }

    #[tokio::test]
    async fn a_failed_first_listing_retries_and_only_the_same_account_can_use_stale_models() {
        let mut cached = None;
        let catalog = Catalog::bundled();
        let models = vec![catalog.by_provider(OPENAI_CODEX).next().unwrap().clone()];
        let first = account_listing(
            &mut cached,
            "account-a",
            "credential",
            ready(Err(failure(503))),
        )
        .await;
        assert!(first.unwrap_err().to_string().contains("503"));
        assert!(cached.is_none());
        let (actual, freshness) = account_listing(
            &mut cached,
            "account-a",
            "credential",
            ready(Ok(models.clone())),
        )
        .await
        .unwrap();
        assert_eq!(actual[0].id, models[0].id);
        assert_eq!(freshness, Freshness::Current);
        let fresh = account_listing(&mut cached, "account-a", "credential", async {
            panic!("fresh snapshot should skip the request")
        })
        .await
        .unwrap();
        assert_eq!(fresh.1, Freshness::Current);
        let changed_account = account_listing(
            &mut cached,
            "account-b",
            "credential-b",
            ready(Err(failure(503))),
        )
        .await;
        assert!(changed_account.is_err());
        let old = account_listing(
            &mut cached,
            "account-a",
            "renewed",
            ready(Err(failure(429))),
        )
        .await
        .unwrap();
        assert_eq!(old.0[0].id, models[0].id);
        assert_eq!(old.1, Freshness::Stale);
        let refreshed = account_listing(&mut cached, "account-a", "renewed", ready(Ok(vec![])))
            .await
            .unwrap();
        assert!(refreshed.0.is_empty());
        assert_eq!(refreshed.1, Freshness::Current);
        cached.as_mut().unwrap().fetched = Instant::now() - TTL;
        assert!(account_listing(
            &mut cached,
            "account-a",
            "renewed",
            ready(Err(failure(403)))
        )
        .await
        .is_err());
        assert!(cached.is_none());
    }
}
