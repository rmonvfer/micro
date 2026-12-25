use crate::oauth::testing::TestServer;
use crate::providers::env_value;
use crate::providers::expand;
use crate::providers::from_env;
use crate::storage::FILE_NAME;
use crate::store::needs_refresh;
use crate::store::EXPIRY_SKEW_MS;
use crate::*;
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::AtomicU32;
use std::sync::atomic::Ordering;

/// A directory of this process's own, so tests never touch a real credential file.
fn scratch(label: &str) -> PathBuf {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let directory = std::env::temp_dir().join(format!(
        "micro-auth-{label}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&directory).unwrap();
    directory
}

fn oauth(access: &str, expires: i64) -> Credential {
    Credential::OAuth(OAuthCredential {
        access_token: access.into(),
        refresh_token: "gho_github".into(),
        expires,
        client_id: None,
    })
}

#[test]
fn open_browser_with_rejects_non_http_schemes_and_invokes_opener_for_https() {
    let mut called = Vec::new();
    assert!(!oauth::open_browser_with("file:///etc/passwd", |url| {
        called.push(url.to_string());
        true
    }));
    assert!(!oauth::open_browser_with("javascript:alert(1)", |url| {
        called.push(url.to_string());
        true
    }));
    assert!(!oauth::open_browser_with("not a url", |url| {
        called.push(url.to_string());
        true
    }));
    assert!(called.is_empty());

    assert!(oauth::open_browser_with(
        "https://example.com/auth",
        |url| {
            called.push(url.to_string());
            true
        }
    ));
    assert_eq!(called, vec!["https://example.com/auth"]);
}

#[tokio::test]
async fn concurrent_refreshes_for_the_same_provider_coalesce_single_flight() {
    let server = TestServer::start(vec![(
        200,
        r#"{"access_token":"sk-ant-oat01-single","refresh_token":"rotated","expires_in":3600}"#
            .into(),
    )])
    .await;
    let path = scratch("single-flight").join("auth.json");
    let store = std::sync::Arc::new(
        AuthStore::open_at(&path)
            .unwrap()
            .with_endpoints(Endpoints {
                anthropic_token: server.url("/v1/oauth/token"),
                ..Endpoints::default()
            }),
    );
    store.set(ANTHROPIC, oauth("sk-ant-oat01-old", 1)).unwrap();

    let (a, b) = tokio::join!(store.resolve(ANTHROPIC), store.resolve(ANTHROPIC));
    assert_eq!(a.unwrap().token(), "sk-ant-oat01-single");
    assert_eq!(b.unwrap().token(), "sk-ant-oat01-single");
    assert_eq!(
        server.requests().len(),
        1,
        "concurrent refreshes must coalesce to one HTTP exchange"
    );
}

/// Two processes writing different providers both keep their work.
#[test]
fn a_write_carries_forward_what_another_store_wrote() {
    let path = scratch("concurrent").join("auth.json");

    let session = AuthStore::open_at(&path).unwrap();
    let login = AuthStore::open_at(&path).unwrap();

    session
        .set("anthropic", Credential::api_key("from-session"))
        .unwrap();
    login
        .set("openai", Credential::api_key("from-login"))
        .unwrap();

    let read_back = AuthStore::open_at(&path).unwrap();
    assert_eq!(
        read_back.get("anthropic"),
        Some(Credential::api_key("from-session")),
        "the first write survived the second",
    );
    assert_eq!(
        read_back.get("openai"),
        Some(Credential::api_key("from-login")),
    );
}

/// A store that has been open a while notices a credential stored beside it.
#[test]
fn a_read_sees_what_another_store_wrote() {
    let path = scratch("reload").join("auth.json");

    let session = AuthStore::open_at(&path).unwrap();
    assert_eq!(session.get("anthropic"), None);

    AuthStore::open_at(&path)
        .unwrap()
        .set("anthropic", Credential::api_key("signed-in"))
        .unwrap();

    assert_eq!(
        session.get("anthropic"),
        Some(Credential::api_key("signed-in")),
        "credential store should reload",
    );
}

/// A credential is something the user put there, so it travels with the settings and not with
/// what micro produced.
#[test]
fn credentials_sit_in_the_configuration_directory() {
    assert_eq!(
        default_path().unwrap(),
        micro_dirs::config_dir().unwrap().join(FILE_NAME)
    );
}

#[test]
fn credentials_use_the_documented_on_disk_shape() {
    let encoded = serde_json::to_value(oauth("copilot-token", 42)).unwrap();
    assert_eq!(encoded["type"], "oauth");
    assert_eq!(encoded["accessToken"], "copilot-token");
    assert_eq!(encoded["refreshToken"], "gho_github");
    assert_eq!(encoded["expires"], 42);

    let encoded = serde_json::to_value(Credential::api_key("sk-test")).unwrap();
    assert_eq!(encoded["type"], "api_key");
    assert_eq!(encoded["key"], "sk-test");
}

#[test]
fn unknown_credential_fields_are_ignored_and_broken_entries_skipped() {
    let directory = scratch("mixed");
    let path = directory.join("auth.json");
    fs::write(
        &path,
        r#"{
            "openrouter": { "type": "api_key", "key": "sk-or", "note": "extra" },
            "mystery": { "type": "totally-unknown" }
        }"#,
    )
    .unwrap();

    let store = AuthStore::open_at(&path).unwrap();
    assert_eq!(store.providers(), vec!["openrouter".to_string()]);
    assert_eq!(store.get(OPENROUTER).unwrap().token(), "sk-or");
}

#[test]
fn a_missing_file_is_an_empty_store() {
    let store = AuthStore::open_at(scratch("absent").join("auth.json")).unwrap();
    assert!(store.providers().is_empty());
}

#[test]
fn stored_credentials_survive_a_reopen() {
    let path = scratch("round-trip").join("auth.json");
    let store = AuthStore::open_at(&path).unwrap();
    store.set(OPENROUTER, Credential::api_key("sk-or")).unwrap();
    store
        .set(GITHUB_COPILOT, oauth("copilot-token", 99))
        .unwrap();
    store.remove(OPENROUTER).unwrap();

    let reopened = AuthStore::open_at(&path).unwrap();
    assert_eq!(reopened.providers(), vec![GITHUB_COPILOT.to_string()]);
    assert_eq!(
        reopened.get(GITHUB_COPILOT),
        Some(oauth("copilot-token", 99))
    );
}

#[cfg(unix)]
#[test]
fn the_credential_file_is_owner_only() {
    use std::os::unix::fs::PermissionsExt as _;

    let directory = scratch("permissions");
    let path = directory.join("auth.json");
    let store = AuthStore::open_at(&path).unwrap();
    store.set(OPENROUTER, Credential::api_key("sk-or")).unwrap();

    let file = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    let parent = fs::metadata(&directory).unwrap().permissions().mode() & 0o777;
    assert_eq!(file, 0o600);
    assert_eq!(parent, 0o700);
}

#[test]
fn copilot_credentials_expire_even_without_a_recorded_expiry() {
    let now = 1_000_000;
    let stale = OAuthCredential {
        access_token: "old".into(),
        refresh_token: "gho".into(),
        expires: 0,
        client_id: None,
    };
    assert!(needs_refresh(GITHUB_COPILOT, &stale, now, 0));
    assert!(!needs_refresh(ANTHROPIC, &stale, now, 0));
}

#[test]
fn a_token_is_refreshed_once_it_is_inside_the_skew_window() {
    let now = 1_000_000;
    let expiring = |expires| OAuthCredential {
        access_token: "token".into(),
        refresh_token: "gho".into(),
        expires,
        client_id: None,
    };

    assert!(needs_refresh(GITHUB_COPILOT, &expiring(now - 1), now, 0));
    assert!(needs_refresh(
        GITHUB_COPILOT,
        &expiring(now + EXPIRY_SKEW_MS - 1),
        now,
        0
    ));
    assert!(!needs_refresh(
        GITHUB_COPILOT,
        &expiring(now + EXPIRY_SKEW_MS + 1),
        now,
        0
    ));
    assert!(!needs_refresh(
        ANTHROPIC,
        &expiring(now + EXPIRY_SKEW_MS + 1),
        now,
        0
    ));
}

#[test]
fn each_provider_has_its_conventional_environment_variables() {
    assert_eq!(env_names(OPENROUTER), vec!["OPENROUTER_API_KEY"]);
    assert_eq!(env_names(GOOGLE), vec!["GEMINI_API_KEY"]);
    assert_eq!(env_names(GITHUB_COPILOT), vec!["COPILOT_GITHUB_TOKEN"]);

    assert_eq!(
        env_names(ANTHROPIC),
        vec![
            "ANTHROPIC_AUTH_TOKEN",
            "ANTHROPIC_OAUTH_TOKEN",
            "ANTHROPIC_API_KEY"
        ]
    );

    assert_eq!(env_names("z-ai"), vec!["Z_AI_API_KEY"]);
}

#[test]
fn spoken_names_fold_onto_the_canonical_id() {
    assert_eq!(canonical_provider("copilot"), GITHUB_COPILOT);
    assert_eq!(canonical_provider("Copilot"), GITHUB_COPILOT);
    assert_eq!(canonical_provider("gemini"), GOOGLE);
    assert_eq!(canonical_provider("claude"), ANTHROPIC);
    assert_eq!(canonical_provider(" google "), GOOGLE);
    assert_eq!(canonical_provider("cerebras"), "cerebras");
}

#[test]
fn a_provider_without_keys_logs_in_through_a_browser_first() {
    assert_eq!(auth_method(GITHUB_COPILOT), AuthMethod::OAuth);
    assert_eq!(auth_method("copilot"), AuthMethod::OAuth);
    assert_eq!(auth_method("codex"), AuthMethod::OAuth);
    for provider in [ANTHROPIC, OPENROUTER, GOOGLE, OPENAI, XAI, KIMI_CODING] {
        assert_eq!(auth_method(provider), AuthMethod::ApiKey);
    }
}

#[test]
fn a_sign_in_is_called_a_subscription_unless_the_account_is_not_one() {
    assert_eq!(credential_kind(ANTHROPIC, true), "subscription");
    assert_eq!(credential_kind(XAI, true), "subscription");
    assert_eq!(credential_kind(OPENROUTER, true), "account");
    assert_eq!(credential_kind(OPENROUTER, false), "API key");
    assert_eq!(credential_kind("a-proxy", true), "subscription");
}

#[tokio::test]
async fn a_provider_with_a_key_and_an_account_asks_which() {
    let store = AuthStore::open_at(scratch("choose").join("auth.json")).unwrap();
    let LoginFlow::Choose {
        provider, options, ..
    } = store.begin_login("claude").await.unwrap()
    else {
        panic!("expected a choice");
    };
    assert_eq!(provider, ANTHROPIC);
    let ids: Vec<&str> = options.iter().map(|option| option.id.as_str()).collect();
    assert_eq!(ids, vec![METHOD_OAUTH, METHOD_API_KEY]);

    let LoginFlow::Choose { options, .. } = store
        .begin_login_with(ANTHROPIC, Some(METHOD_OAUTH), &LoginOptions::default())
        .await
        .unwrap()
    else {
        panic!("expected the sign-in methods");
    };
    let ids: Vec<&str> = options.iter().map(|option| option.id.as_str()).collect();
    assert_eq!(ids, vec![METHOD_BROWSER, METHOD_COPY_CODE]);

    let LoginFlow::Choose { options, .. } = store.begin_login("codex").await.unwrap() else {
        panic!("codex has two sign-in methods and no key");
    };
    assert_eq!(options.len(), 2);

    let error = store
        .begin_login_with(OPENAI_CODEX, Some(METHOD_API_KEY), &LoginOptions::default())
        .await
        .err()
        .expect("codex takes no key");
    assert!(matches!(error, AuthError::UnknownMethod { .. }), "{error}");
}

#[tokio::test]
async fn sign_in_with_chatgpt_needs_the_device_id() {
    let store = AuthStore::open_at(scratch("chatgpt-device").join("auth.json")).unwrap();
    let error = store
        .begin_login_with(OPENAI, Some(METHOD_OAUTH), &LoginOptions::default())
        .await
        .err()
        .expect("no device id");
    assert!(error.to_string().contains("device id"), "{error}");
}

#[tokio::test]
async fn the_copy_code_login_redeems_the_pasted_code_and_stores_the_tokens() {
    let server = TestServer::start(vec![(
        200,
        r#"{"access_token":"sk-ant-oat01-x","refresh_token":"sk-ant-ort01-y","expires_in":28800}"#
            .into(),
    )])
    .await;
    let store = AuthStore::open_at(scratch("copy-code").join("auth.json"))
        .unwrap()
        .with_endpoints(Endpoints {
            anthropic_token: server.url("/v1/oauth/token"),
            ..Endpoints::default()
        });

    let LoginFlow::Browser(pending) = store
        .begin_login_with(ANTHROPIC, Some(METHOD_COPY_CODE), &LoginOptions::default())
        .await
        .unwrap()
    else {
        panic!("expected a browser login");
    };
    assert!(!pending.listens(), "the browser is elsewhere");
    let url = reqwest::Url::parse(pending.url()).unwrap();
    let state = url
        .query_pairs()
        .find(|(key, _)| key == "state")
        .unwrap()
        .1
        .to_string();

    let wrong = store
        .complete_browser_login(&pending, async { Some("code#another-state".to_string()) })
        .await
        .unwrap_err();
    assert!(wrong.to_string().contains("state mismatch"), "{wrong}");

    let pasted = format!("the-code#{state}");
    store
        .complete_browser_login(&pending, async move { Some(pasted) })
        .await
        .unwrap();

    assert_eq!(store.get(ANTHROPIC).unwrap().token(), "sk-ant-oat01-x");
    let sent = server.requests()[0].json();
    assert_eq!(sent["code"], "the-code");
    assert_eq!(sent["redirect_uri"], anthropic::copy_code_redirect_uri());
    assert_eq!(store.status_of(ANTHROPIC).method, AuthMethod::OAuth);
}

#[tokio::test]
async fn an_expired_stored_token_is_refreshed_and_written_back() {
    let server = TestServer::start(vec![(
        200,
        r#"{"access_token":"sk-ant-oat01-new","refresh_token":"rotated","expires_in":3600}"#.into(),
    )])
    .await;
    let path = scratch("refresh").join("auth.json");
    let store = AuthStore::open_at(&path)
        .unwrap()
        .with_endpoints(Endpoints {
            anthropic_token: server.url("/v1/oauth/token"),
            ..Endpoints::default()
        });
    store.set(ANTHROPIC, oauth("sk-ant-oat01-old", 1)).unwrap();

    let resolved = store.resolve(ANTHROPIC).await.unwrap();
    assert_eq!(resolved.token(), "sk-ant-oat01-new");
    assert_eq!(server.requests()[0].json()["refresh_token"], "gho_github");

    let Some(Credential::OAuth(written)) = AuthStore::open_at(&path).unwrap().get(ANTHROPIC) else {
        panic!("the refreshed credential was written");
    };
    assert_eq!(written.refresh_token, "rotated");
}

#[tokio::test]
async fn a_token_valid_long_enough_is_not_refreshed_but_a_shorter_one_is() {
    let server = TestServer::start(vec![(
        200,
        r#"{"access_token":"fresh","refresh_token":"r2","expires_in":7200}"#.into(),
    )])
    .await;
    let store = AuthStore::open_at(scratch("validity").join("auth.json"))
        .unwrap()
        .with_endpoints(Endpoints {
            anthropic_token: server.url("/v1/oauth/token"),
            ..Endpoints::default()
        });
    let ten_minutes = now_ms() + 10 * 60 * 1000;
    store.set(ANTHROPIC, oauth("current", ten_minutes)).unwrap();

    assert_eq!(store.resolve(ANTHROPIC).await.unwrap().token(), "current");
    let thirty_minutes = 30 * 60 * 1000;
    assert_eq!(
        store
            .resolve_valid_for(ANTHROPIC, thirty_minutes)
            .await
            .unwrap()
            .token(),
        "fresh"
    );
    assert_eq!(server.requests().len(), 1);
}

#[test]
fn an_alias_reaches_the_credential_stored_under_the_canonical_id() {
    let store = AuthStore::open_at(scratch("aliases").join("auth.json")).unwrap();
    store.store_api_key("Google", "gemini-key").unwrap();

    assert_eq!(store.providers(), vec![GOOGLE.to_string()]);
    assert_eq!(store.get("gemini").unwrap().token(), "gemini-key");
    assert_eq!(store.get("google").unwrap().token(), "gemini-key");
}

#[test]
fn a_blank_key_is_refused_rather_than_stored() {
    let store = AuthStore::open_at(scratch("blank").join("auth.json")).unwrap();
    let error = store.store_api_key(OPENROUTER, "   ").unwrap_err();

    assert!(matches!(error, AuthError::EmptyKey { .. }), "{error}");
    assert!(store.providers().is_empty());
}

#[test]
fn logging_out_forgets_only_the_stored_credential() {
    let store = AuthStore::open_at(scratch("logout").join("auth.json")).unwrap();
    store.store_api_key(OPENROUTER, "sk-or").unwrap();
    store.logout(OPENROUTER).unwrap();

    assert!(store.providers().is_empty());

    assert_ne!(store.status_of(OPENROUTER).source, CredentialSource::Stored);
}

#[test]
fn status_covers_every_known_provider_and_reports_where_its_credential_lives() {
    let store = AuthStore::open_at(scratch("status").join("auth.json")).unwrap();
    store.store_api_key(OPENROUTER, "sk-or").unwrap();
    store.set("a-proxy", Credential::api_key("sk-c")).unwrap();

    let status = store.status();
    let ids: Vec<&str> = status.iter().map(|entry| entry.provider.as_str()).collect();
    let mut expected = providers();

    expected.push("a-proxy");
    assert_eq!(ids, expected);

    let openrouter = status
        .iter()
        .find(|entry| entry.provider == OPENROUTER)
        .expect("openrouter is reported");
    assert_eq!(openrouter.source, CredentialSource::Stored);
    assert!(openrouter.is_authenticated());
    assert!(!openrouter.needs_refresh);
    assert_eq!(openrouter.method, AuthMethod::ApiKey);
}

#[test]
fn a_stored_copilot_token_reports_when_it_will_be_exchanged() {
    let store = AuthStore::open_at(scratch("copilot-status").join("auth.json")).unwrap();
    store.set(GITHUB_COPILOT, oauth("stale", 1)).unwrap();

    let status = store.status_of("copilot");
    assert_eq!(status.method, AuthMethod::OAuth);
    assert_eq!(status.source, CredentialSource::Stored);
    assert!(status.is_authenticated());
    assert!(status.needs_refresh);
    assert_eq!(status.expires, Some(1));
}

#[tokio::test]
async fn an_api_key_login_asks_for_a_key_without_touching_the_network() {
    let store = AuthStore::open_at(scratch("login").join("auth.json")).unwrap();
    let LoginFlow::ApiKey {
        provider,
        env_names,
    } = store.begin_login("google").await.unwrap()
    else {
        panic!("expected an api-key login");
    };

    assert_eq!(provider, GOOGLE);
    assert_eq!(env_names, vec!["GEMINI_API_KEY"]);
}

#[test]
fn the_environment_is_read_in_order_and_blanks_are_skipped() {
    let environment = HashMap::from([
        ("ANTHROPIC_OAUTH_TOKEN".to_string(), "  ".to_string()),
        (
            "ANTHROPIC_API_KEY".to_string(),
            "sk-ant-from-env".to_string(),
        ),
    ]);
    let get = |name: &str| environment.get(name).cloned();

    assert_eq!(env_value(ANTHROPIC, get), Some("sk-ant-from-env".into()));
    assert_eq!(env_value(OPENROUTER, get), None);
}

#[test]
fn an_environment_copilot_token_is_treated_as_a_refresh_token() {
    let Credential::OAuth(credential) = from_env(GITHUB_COPILOT, "gho_env".into()) else {
        panic!("expected an oauth credential");
    };
    assert_eq!(credential.refresh_token, "gho_env");
    assert!(credential.access_token.is_empty());
    assert_eq!(
        from_env(OPENROUTER, "sk-or".into()),
        Credential::api_key("sk-or")
    );
}

#[test]
fn a_key_written_as_a_variable_name_reads_the_environment() {
    let get = |name: &str| (name == "SET").then(|| "value".to_string());
    assert_eq!(expand("$SET", get), "value");
    assert_eq!(expand("$UNSET", get), "$UNSET");
    assert_eq!(expand("literal", get), "literal");
    assert_eq!(expand("$", get), "$");
}

#[tokio::test]
async fn resolving_a_stored_key_needs_no_network() {
    let store = AuthStore::open_at(scratch("resolve").join("auth.json")).unwrap();
    store.set(OPENROUTER, Credential::api_key("sk-or")).unwrap();

    let resolved = store.resolve(OPENROUTER).await.unwrap();
    assert_eq!(resolved.token(), "sk-or");
}

#[tokio::test]
async fn resolving_an_unconfigured_provider_names_its_variables() {
    let store = AuthStore::open_at(scratch("missing").join("auth.json")).unwrap();
    let error = store.resolve("nowhere").await.unwrap_err();
    assert!(error.to_string().contains("NOWHERE_API_KEY"), "{error}");
}

#[tokio::test]
async fn a_provider_without_a_refresh_grant_cannot_be_refreshed() {
    let store = AuthStore::open_at(scratch("no-refresh").join("auth.json")).unwrap();
    store.set("a-proxy", oauth("token", 1)).unwrap();

    let error = store.refresh("a-proxy").await.unwrap_err();
    assert!(matches!(error, AuthError::NoRefresh { .. }), "{error}");

    store.set(OPENROUTER, Credential::api_key("sk-or")).unwrap();
    let error = store.refresh(OPENROUTER).await.unwrap_err();
    assert!(matches!(error, AuthError::NoRefresh { .. }), "{error}");
}

/// The only test that sets the federation variables, so no other test sees them.
#[tokio::test]
async fn with_no_key_anthropic_federates_the_identity_token_and_caches_it() {
    let directory = scratch("federation");
    let token_file = directory.join("identity");
    fs::write(&token_file, "identity.jwt.token").unwrap();
    let server = TestServer::start(vec![(
        200,
        r#"{"access_token":"federated-token","expires_in":3600}"#.into(),
    )])
    .await;
    let store = AuthStore::open_at(directory.join("auth.json"))
        .unwrap()
        .with_endpoints(Endpoints {
            anthropic_api: server.base.clone(),
            ..Endpoints::default()
        });

    let keys: Vec<(String, Option<String>)> = env_names(ANTHROPIC)
        .into_iter()
        .map(|name| {
            let value = std::env::var(&name).ok();
            (name, value)
        })
        .collect();
    for (name, _) in &keys {
        std::env::remove_var(name);
    }
    std::env::set_var(anthropic::FEDERATION_RULE_ID_ENV, "fdrl_test");
    std::env::set_var(anthropic::ORGANIZATION_ID_ENV, "org_test");
    std::env::set_var(anthropic::IDENTITY_TOKEN_FILE_ENV, &token_file);

    let status = store.status_of(ANTHROPIC);
    let first = store.resolve(ANTHROPIC).await;
    let second = store.resolve(ANTHROPIC).await;

    for name in [
        anthropic::FEDERATION_RULE_ID_ENV,
        anthropic::ORGANIZATION_ID_ENV,
        anthropic::IDENTITY_TOKEN_FILE_ENV,
    ] {
        std::env::remove_var(name);
    }
    for (name, value) in keys {
        if let Some(value) = value {
            std::env::set_var(name, value);
        }
    }

    assert_eq!(status.source, CredentialSource::Federation);
    assert_eq!(first.unwrap().token(), "federated-token");
    assert_eq!(second.unwrap().token(), "federated-token");
    assert_eq!(
        server.requests().len(),
        1,
        "the token is reused while fresh"
    );
    assert!(anthropic::is_federated_token("federated-token"));
    assert_eq!(
        server.requests()[0].json()["assertion"],
        "identity.jwt.token"
    );
}
