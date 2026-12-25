use crate::*;
use std::collections::HashMap;
use std::fs;
use std::sync::atomic::AtomicU32;
use std::sync::atomic::Ordering;

fn names(entries: &[&str]) -> Vec<String> {
    entries.iter().map(|entry| entry.to_string()).collect()
}

#[test]
fn thinking_xhigh_serializes_as_xhigh_and_accepts_legacy_alias() {
    assert_eq!(
        serde_json::to_string(&Thinking::XHigh).unwrap(),
        r#""xhigh""#
    );
    assert_eq!(
        serde_json::from_str::<Thinking>(r#""xhigh""#).unwrap(),
        Thinking::XHigh
    );
    assert_eq!(
        serde_json::from_str::<Thinking>(r#""x_high""#).unwrap(),
        Thinking::XHigh
    );
    assert_eq!(parse_thinking("xhigh").unwrap(), Thinking::XHigh);
    assert_eq!(parse_thinking("x_high").unwrap(), Thinking::XHigh);
    assert_eq!(Thinking::XHigh.as_str(), "xhigh");
}

#[test]
fn compaction_settings_convert_to_shared_budgets_and_accept_models_alias() {
    let settings: CompactionSettings = serde_json::from_str(
        r#"{"reserve_tokens": 16384, "models": {"acme/big": {"keep_recent_tokens": 4096}}}"#,
    )
    .unwrap();
    let budgets = settings.to_budgets();
    let resolved = budgets.for_model("acme/big");
    assert_eq!(resolved.reserve_tokens, Some(16_384));
    assert_eq!(resolved.keep_recent_tokens, Some(4_096));
}

#[test]
fn compaction_and_image_limits_are_read_with_their_model_overrides() {
    let directory = scratch("budgets");
    let path = directory.join(FILE_NAME);
    fs::write(
        &path,
        r#"{
            "compaction": {
                "reserve_tokens": 16384,
                "model_overrides": { "acme/big-model": { "reserve_tokens": 400000 } }
            },
            "image_limits": {
                "max_width": 1568,
                "model_overrides": { "acme/vision": { "max_bytes": 524288 } }
            }
        }"#,
    )
    .unwrap();

    let settings = Config::load_from(&path)
        .unwrap()
        .resolve(&Overrides::default(), no_environment)
        .unwrap();
    assert_eq!(settings.compaction.reserve_tokens, Some(16_384));
    assert_eq!(
        settings.compaction.model_overrides["acme/big-model"].reserve_tokens,
        Some(400_000)
    );
    assert_eq!(settings.image_limits.limits.max_width, Some(1568));
    assert_eq!(
        settings.image_limits.model_overrides["acme/vision"].or(settings.image_limits.limits),
        ImageLimitValues {
            max_width: Some(1568),
            max_bytes: Some(524_288),
            ..ImageLimitValues::default()
        }
    );
}

#[test]
fn cache_warming_runs_during_streaming_unless_told_otherwise() {
    assert_eq!(Settings::default().cache_warming, CacheWarming::Streaming);

    let directory = scratch("cache-warming");
    let path = directory.join(FILE_NAME);
    fs::write(
        &path,
        r#"{"cache_warming":"idle","prompt_cache_lifetimes":{"openai":600}}"#,
    )
    .unwrap();
    let settings = Config::load_from(&path)
        .unwrap()
        .resolve(&Overrides::default(), no_environment)
        .unwrap();
    assert_eq!(settings.cache_warming, CacheWarming::Idle);
    assert_eq!(settings.prompt_cache_lifetimes["openai"], 600);
}

#[test]
fn a_negative_budget_is_refused() {
    let directory = scratch("negative-budget");
    let path = directory.join(FILE_NAME);
    fs::write(&path, r#"{"compaction":{"reserve_tokens":-1}}"#).unwrap();
    assert!(Config::load_from(&path).is_err());
}

#[test]
fn plain_tool_names_replace_the_defaults() {
    let defaults = names(&["read", "bash", "edit"]);
    assert_eq!(
        resolve_default_tools(&names(&["read", "grep"]), &defaults),
        names(&["read", "grep"])
    );
    assert!(resolve_default_tools(&[], &defaults).is_empty());
}

#[test]
fn modifiers_change_the_defaults_in_order() {
    let defaults = names(&["read", "bash", "edit"]);
    assert_eq!(
        resolve_default_tools(&names(&["-bash", "+find", "+read"]), &defaults),
        names(&["read", "edit", "find"])
    );
    assert_eq!(
        resolve_default_tools(&names(&["read", "+ls", "-read"]), &defaults),
        names(&["ls"])
    );
}

#[test]
fn a_project_list_of_modifiers_applies_on_top_of_the_user_list() {
    let merged = merge_default_tools(Some(names(&["read", "bash"])), Some(names(&["-bash"])));
    assert_eq!(merged, Some(names(&["read", "bash", "-bash"])));

    let replaced = merge_default_tools(Some(names(&["read", "bash"])), Some(names(&["ls"])));
    assert_eq!(replaced, Some(names(&["ls"])));

    assert_eq!(
        merge_default_tools(None, Some(names(&["+ls"]))),
        Some(names(&["+ls"]))
    );
    assert_eq!(
        merge_default_tools(Some(names(&["ls"])), None),
        Some(names(&["ls"]))
    );
}

#[test]
fn a_configured_proxy_fills_both_schemes() {
    let variables = proxy_variables(Some(" http://proxy:8080 "), |_| None);
    assert_eq!(
        variables,
        vec![
            ("HTTP_PROXY", "http://proxy:8080".to_string()),
            ("HTTPS_PROXY", "http://proxy:8080".to_string()),
        ]
    );
}

#[test]
fn a_proxy_the_environment_names_is_left_alone() {
    let variables = proxy_variables(Some("http://proxy:8080"), |name| {
        (name == "https_proxy").then(|| "http://elsewhere:3128".to_string())
    });
    assert_eq!(
        variables,
        vec![("HTTP_PROXY", "http://proxy:8080".to_string())]
    );
}

#[test]
fn no_configured_proxy_sets_nothing() {
    assert!(proxy_variables(None, |_| None).is_empty());
    assert!(proxy_variables(Some("  "), |_| None).is_empty());
}

/// A directory of this process's own, so no test reads or writes a real config.
fn scratch(label: &str) -> PathBuf {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let directory = std::env::temp_dir().join(format!(
        "micro-config-{label}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&directory).unwrap();
    directory
}

fn environment(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let map: HashMap<String, String> = pairs
        .iter()
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect();
    move |variable: &str| map.get(variable).cloned()
}

fn no_environment(_: &str) -> Option<String> {
    None
}

#[test]
fn the_device_id_is_made_once_and_kept_beside_the_other_settings() {
    let path = scratch("device-id").join("config.json");
    fs::write(&path, r#"{ "theme": "dark" }"#).unwrap();

    let first =
        Config::device_id_at(&path, || "0f8fad5b-d9cb-469f-a165-70867728950e".into()).unwrap();
    let second = Config::device_id_at(&path, || panic!("an id already exists")).unwrap();

    assert_eq!(first, second);
    let saved = Config::load_from(&path).unwrap();
    assert_eq!(saved.device_id.as_deref(), Some(first.as_str()));
    assert_eq!(saved.theme.as_deref(), Some("dark"));
}

#[test]
fn the_settings_file_sits_in_the_configuration_directory() {
    let directory = config_dir().expect("a home directory");
    assert_eq!(default_path().unwrap(), directory.join(FILE_NAME));
}

#[test]
fn a_missing_or_empty_file_is_the_default_config() {
    let directory = scratch("absent");
    assert_eq!(
        Config::load_from(directory.join("config.json")).unwrap(),
        Config::default()
    );

    let blank = directory.join("blank.json");
    fs::write(&blank, "   \n").unwrap();
    assert_eq!(Config::load_from(&blank).unwrap(), Config::default());
}

#[test]
fn every_field_is_read() {
    let path = scratch("full").join("config.json");
    fs::write(
        &path,
        r#"{
            "model": "opus",
            "provider": "openrouter",
            "thinking": "high",
            "theme": "light",
            "live_models": true
        }"#,
    )
    .unwrap();

    let config = Config::load_from(&path).unwrap();
    assert_eq!(config.model.as_deref(), Some("opus"));
    assert_eq!(config.provider.as_deref(), Some("openrouter"));
    assert_eq!(config.thinking, Some(Thinking::High));
    assert_eq!(config.theme.as_deref(), Some("light"));
    assert_eq!(config.live_models, Some(true));
    assert!(config.extra.is_empty());
}

#[test]
fn codemode_settings_are_read_and_default_when_absent() {
    let defaults = Config::default()
        .resolve(&Overrides::default(), |_| None)
        .unwrap();
    assert_eq!(defaults.codemode_mode, CodemodeMode::On);
    assert_eq!(
        defaults.codemode_inline_budget,
        DEFAULT_CODEMODE_INLINE_BUDGET
    );

    let path = scratch("codemode").join("config.json");
    fs::write(
        &path,
        r#"{"codemode": {"mode": "only", "inline_budget": 500}}"#,
    )
    .unwrap();
    let settings = Config::load_from(&path)
        .unwrap()
        .resolve(&Overrides::default(), |_| None)
        .unwrap();
    assert_eq!(settings.codemode_mode, CodemodeMode::Only);
    assert_eq!(settings.codemode_inline_budget, 500);

    fs::write(&path, r#"{"codemode": {"mode": "sometimes"}}"#).unwrap();
    assert!(Config::load_from(&path).is_err());
}

#[test]
fn a_field_of_the_wrong_type_is_named() {
    let path = scratch("bad-type").join("config.json");
    fs::write(&path, r#"{"model": 7}"#).unwrap();

    let error = Config::load_from(&path).unwrap_err().to_string();
    assert!(error.contains("field `model`"), "{error}");
    assert!(error.contains("config.json"), "{error}");
}

#[test]
fn an_unknown_setting_value_names_the_field_that_holds_it() {
    let path = scratch("bad-variant").join("config.json");
    fs::write(&path, r#"{"thinking": "extreme"}"#).unwrap();

    let error = Config::load_from(&path).unwrap_err().to_string();
    assert!(error.contains("field `thinking`"), "{error}");
    assert!(error.contains("extreme"), "{error}");
}

#[test]
fn a_file_that_is_not_json_reports_where_it_broke() {
    let path = scratch("broken").join("config.json");
    fs::write(&path, "{ not json").unwrap();

    let error = Config::load_from(&path).unwrap_err();
    assert!(matches!(error, ConfigError::Malformed { .. }), "{error}");
    assert!(error.to_string().contains("line 1"), "{error}");
}

#[test]
fn a_file_holding_something_other_than_an_object_is_rejected() {
    let path = scratch("array").join("config.json");
    fs::write(&path, "[1, 2]").unwrap();

    assert!(matches!(
        Config::load_from(&path).unwrap_err(),
        ConfigError::NotAnObject { .. }
    ));
}

#[test]
fn a_null_field_reads_as_unset() {
    let path = scratch("null").join("config.json");
    fs::write(&path, r#"{"model": null, "thinking": "low"}"#).unwrap();

    let config = Config::load_from(&path).unwrap();
    assert_eq!(config.model, None);
    assert_eq!(config.thinking, Some(Thinking::Low));
}

#[test]
fn a_key_from_a_later_version_survives_a_save() {
    let path = scratch("forward").join("config.json");
    fs::write(
        &path,
        r#"{"model": "opus", "telepathy": {"enabled": true}}"#,
    )
    .unwrap();

    let mut config = Config::load_from(&path).unwrap();
    assert_eq!(config.extra["telepathy"]["enabled"], Value::Bool(true));

    config.model = Some("sonnet".into());
    config.save_to(&path).unwrap();

    let reloaded = Config::load_from(&path).unwrap();
    assert_eq!(reloaded.model.as_deref(), Some("sonnet"));
    assert_eq!(reloaded.extra["telepathy"]["enabled"], Value::Bool(true));
}

#[test]
fn saving_creates_the_directory_and_round_trips() {
    let path = scratch("save").join("nested").join("config.json");
    let config = Config {
        model: Some("opus".into()),
        ..Config::default()
    };
    config.save_to(&path).unwrap();

    assert_eq!(Config::load_from(&path).unwrap(), config);
    let written = fs::read_to_string(&path).unwrap();
    assert!(written.contains("\"model\": \"opus\""), "{written}");

    assert!(!written.contains("theme"), "{written}");
}

#[test]
fn an_argument_beats_the_environment_which_beats_the_file() {
    let config = Config {
        model: Some("from-file".into()),
        ..Config::default()
    };
    let environment = environment(&[(MODEL_ENV, "from-env")]);

    let arguments = Overrides {
        model: Some("from-argument".into()),
        ..Overrides::default()
    };
    assert_eq!(
        config.resolve(&arguments, &environment).unwrap().model,
        Some("from-argument".into())
    );

    assert_eq!(
        config
            .resolve(&Overrides::default(), &environment)
            .unwrap()
            .model,
        Some("from-env".into())
    );

    assert_eq!(
        config
            .resolve(&Overrides::default(), no_environment)
            .unwrap()
            .model,
        Some("from-file".into())
    );
}

#[test]
fn precedence_holds_for_every_setting() {
    let config = Config {
        thinking: Some(Thinking::Low),
        theme: Some("light".into()),
        provider: Some("anthropic".into()),
        live_models: Some(false),
        ..Config::default()
    };
    let environment = environment(&[
        (THINKING_ENV, "medium"),
        (THEME_ENV, "dark"),
        (PROVIDER_ENV, "openrouter"),
        (LIVE_MODELS_ENV, "true"),
    ]);

    let from_env = config.resolve(&Overrides::default(), &environment).unwrap();
    assert_eq!(from_env.thinking, Thinking::Medium);
    assert_eq!(from_env.theme, "dark");
    assert_eq!(from_env.provider.as_deref(), Some("openrouter"));
    assert!(from_env.live_models);

    let arguments = Overrides {
        thinking: Some(Thinking::High),
        theme: Some("light".into()),
        provider: Some("gemini".into()),
        live_models: Some(false),
        ..Overrides::default()
    };
    let from_arguments = config.resolve(&arguments, &environment).unwrap();
    assert_eq!(from_arguments.thinking, Thinking::High);
    assert_eq!(from_arguments.theme, "light");
    assert_eq!(from_arguments.provider.as_deref(), Some("gemini"));
    assert!(!from_arguments.live_models);
}

#[test]
fn an_empty_environment_variable_counts_as_unset() {
    let config = Config {
        model: Some("from-file".into()),
        ..Config::default()
    };
    let settings = config
        .resolve(&Overrides::default(), environment(&[(MODEL_ENV, "  ")]))
        .unwrap();

    assert_eq!(settings.model, Some("from-file".into()));
}

#[test]
fn defaults_apply_when_nothing_says_otherwise() {
    let settings = Config::default()
        .resolve(&Overrides::default(), no_environment)
        .unwrap();

    assert_eq!(settings, Settings::default());
    assert_eq!(settings.thinking, Thinking::Off);
    assert_eq!(settings.theme, "system");
    assert!(!settings.live_models);
    assert_eq!(settings.model, None);
}

#[test]
fn update_settings_default_to_a_daily_automatic_check() {
    let settings = Config::default()
        .resolve(&Overrides::default(), no_environment)
        .unwrap();
    assert!(settings.auto_update);
    assert_eq!(settings.update_check_interval_hours, 24);

    let configured = Config {
        auto_update: Some(false),
        update_check_interval_hours: Some(0),
        ..Config::default()
    }
    .resolve(&Overrides::default(), no_environment)
    .unwrap();
    assert!(!configured.auto_update);
    assert_eq!(configured.update_check_interval_hours, 1);
}

#[test]
fn ultra_effort_survives_configuration_and_environment_selection() {
    assert_eq!(
        serde_json::from_str::<Thinking>(r#""ultra""#).unwrap(),
        Thinking::Ultra
    );
    let config = Config::default()
        .resolve(
            &Overrides::default(),
            environment(&[(THINKING_ENV, "ultra")]),
        )
        .unwrap();
    assert_eq!(config.thinking, Thinking::Ultra);
    assert_eq!(config.thinking.as_str(), "ultra");
}

#[test]
fn an_unreadable_environment_variable_names_itself() {
    let error = Config::default()
        .resolve(
            &Overrides::default(),
            environment(&[(THINKING_ENV, "extreme")]),
        )
        .unwrap_err()
        .to_string();

    assert!(error.contains(THINKING_ENV), "{error}");
    assert!(
        error.contains("off, minimal, low, medium, high, xhigh, max, or ultra"),
        "{error}"
    );
}

#[test]
fn settings_are_written_the_way_a_shell_writes_them() {
    assert_eq!(parse_thinking("HIGH").unwrap(), Thinking::High);
    assert_eq!(parse_thinking("none").unwrap(), Thinking::Off);
    assert!(parse_thinking("extreme").is_err());

    for yes in ["1", "true", "YES", "on"] {
        assert_eq!(yes.parse::<BoolSetting>().unwrap(), BoolSetting(true));
    }
    for no in ["0", "false", "NO", "off"] {
        assert_eq!(no.parse::<BoolSetting>().unwrap(), BoolSetting(false));
    }
    assert!("maybe".parse::<BoolSetting>().is_err());
}

#[test]
fn a_setting_reads_back_as_it_is_written() {
    assert_eq!(Thinking::Medium.as_str(), "medium");
    assert_eq!(
        parse_thinking(Thinking::Medium.as_str()).unwrap(),
        Thinking::Medium
    );
}

#[test]
fn quiet_startup_takes_a_flag_or_the_header_only_form() {
    let path = scratch("quiet").join("config.json");
    for (written, read) in [
        ("true", QuietStartup::On),
        ("false", QuietStartup::Off),
        ("\"header\"", QuietStartup::Header),
    ] {
        fs::write(&path, format!("{{\"quiet_startup\": {written}}}")).unwrap();
        let config = Config::load_from(&path).unwrap();
        assert_eq!(config.quiet_startup, Some(read), "{written}");

        config.save_to(&path).unwrap();
        let saved = fs::read_to_string(&path).unwrap();
        assert!(
            saved.contains(&format!("\"quiet_startup\": {written}")),
            "{saved}"
        );
    }

    assert!(QuietStartup::Header.shows_header());
    assert!(!QuietStartup::Header.lists_resources());
    assert!(!QuietStartup::On.shows_header());
    assert!(QuietStartup::Off.lists_resources());
    assert_eq!("header".parse::<QuietStartup>(), Ok(QuietStartup::Header));
    assert_eq!("on".parse::<QuietStartup>(), Ok(QuietStartup::On));
    assert!("sometimes".parse::<QuietStartup>().is_err());
}

#[test]
fn transcript_padding_is_zero_or_one() {
    let resolved = |pad: u16| {
        Config {
            output_pad: Some(pad),
            ..Config::default()
        }
        .resolve(&Overrides::default(), no_environment)
        .unwrap()
        .output_pad
    };
    assert_eq!(Settings::default().output_pad, 1);
    assert_eq!(resolved(0), 0);
    assert_eq!(resolved(4), 1);
}

#[test]
fn terminal_capabilities_are_detected_or_forced() {
    let path = scratch("capabilities").join("config.json");
    fs::write(
        &path,
        r#"{"terminal_hyperlinks": false, "terminal_images": "iterm2", "terminal_true_color": "auto"}"#,
    )
    .unwrap();

    let settings = Config::load_from(&path)
        .unwrap()
        .resolve(&Overrides::default(), no_environment)
        .unwrap();
    assert_eq!(settings.terminal_hyperlinks, Capability::Off);
    assert_eq!(settings.terminal_images, ImageProtocolSetting::ITerm2);
    assert_eq!(settings.terminal_true_color, Capability::Auto);
    assert!(!settings.terminal_hyperlinks.applied_to(true));
    assert!(settings.terminal_true_color.applied_to(true));

    fs::write(&path, r#"{"terminal_images": false}"#).unwrap();
    assert_eq!(
        Config::load_from(&path).unwrap().terminal_images,
        Some(ImageProtocolSetting::Off)
    );

    fs::write(&path, r#"{"terminal_true_color": "sometimes"}"#).unwrap();
    let error = Config::load_from(&path).unwrap_err().to_string();
    assert!(error.contains("field `terminal_true_color`"), "{error}");
}

#[test]
fn a_forced_capability_is_written_the_way_it_is_read() {
    let path = scratch("capabilities-save").join("config.json");
    let config = Config {
        terminal_hyperlinks: Some(Capability::On),
        terminal_images: Some(ImageProtocolSetting::Off),
        ..Config::default()
    };
    config.save_to(&path).unwrap();
    let written = fs::read_to_string(&path).unwrap();
    assert!(
        written.contains(r#""terminal_hyperlinks": true"#),
        "{written}"
    );
    assert!(written.contains(r#""terminal_images": false"#), "{written}");
    assert_eq!(Config::load_from(&path).unwrap(), config);
}

#[test]
fn layering_prefers_the_nearest_source() {
    assert_eq!(layered(Some(1), Some(2), Some(3)), Some(1));
    assert_eq!(layered(None, Some(2), Some(3)), Some(2));
    assert_eq!(layered(None, None, Some(3)), Some(3));
    assert_eq!(layered::<u8>(None, None, None), None);
}

#[test]
fn a_config_that_lists_extensions_still_loads() {
    let path = scratch("extensions-key").join("config.json");
    fs::write(
        &path,
        r#"{"model": "anthropic/claude-opus-5", "extensions": ["./x.ts"], "budget": 2.5}"#,
    )
    .unwrap();

    let config = Config::load_from(&path).unwrap();
    assert_eq!(config.extra["extensions"], serde_json::json!(["./x.ts"]));

    config.save_to(&path).unwrap();
    let saved = Config::load_from(&path).unwrap();
    assert_eq!(saved, config);
    assert_eq!(saved.model.as_deref(), Some("anthropic/claude-opus-5"));
    assert_eq!(saved.budget, Some(2.5));
}

#[test]
fn a_config_that_sets_a_tool_search_threshold_still_loads() {
    let path = scratch("tool-search-key").join("config.json");
    fs::write(
        &path,
        r#"{"model": "anthropic/claude-opus-5", "tool_search_threshold": 40, "budget": 2.5}"#,
    )
    .unwrap();

    let config = Config::load_from(&path).unwrap();
    config.resolve(&Overrides::default(), |_| None).unwrap();
    assert_eq!(config.model.as_deref(), Some("anthropic/claude-opus-5"));
    assert_eq!(config.budget, Some(2.5));
}

#[test]
fn a_config_that_names_a_sandbox_still_loads() {
    let path = scratch("sandbox-key").join("config.json");
    for sandbox in [
        serde_json::json!("full"),
        serde_json::json!({ "mode": "workspace-write", "allow_network": true }),
    ] {
        let written = serde_json::json!({
            "model": "anthropic/claude-opus-5",
            "sandbox": sandbox,
            "budget": 2.5,
        });
        fs::write(&path, written.to_string()).unwrap();

        let config = Config::load_from(&path).unwrap();
        config.resolve(&Overrides::default(), |_| None).unwrap();
        config.save_to(&path).unwrap();

        let saved: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        for key in ["model", "sandbox", "budget"] {
            assert_eq!(saved[key], written[key], "{key}");
        }
    }
}

#[test]
fn a_project_that_names_a_sandbox_still_loads() {
    let workspace = scratch("project-sandbox-key");
    let path = ProjectConfig::path(&workspace);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(
        &path,
        r#"{"sandbox": "read-only", "default_tools": ["read"]}"#,
    )
    .unwrap();

    let project = ProjectConfig::load(&workspace, true).unwrap();
    assert_eq!(project.default_tools, Some(vec!["read".to_string()]));
}
