//! Classification: TypeSafe's System One protocol, as TypeSafe, OpenRouter, Vercel AI Gateway,
//! OpenCode and Cloudflare Workers AI serve it.

use crate::typed::ClassifierAnswer;
use crate::typed::ClassifierContext;
use crate::typed::ClassifierQuestion;
use crate::typed::ClassifierResult;
use crate::typed::Ordered;
use crate::typed::PricedUsage;
use micro_models::token_usage;
use micro_models::ModelDef;
use micro_models::WireApi;
use serde_json::json;
use serde_json::Map;
use serde_json::Value;

/// Answer every question about the state. A failure is reported in the result, never as an error.
pub async fn classify(
    http: &reqwest::Client,
    model: &ModelDef,
    context: &ClassifierContext,
    api_key: Option<&str>,
) -> ClassifierResult {
    let result = ClassifierResult::empty(model);
    if !context.state.is_object() {
        return result.failed("the state to classify must be a JSON object");
    }
    match model.api {
        WireApi::TypesafeSystemOne | WireApi::CloudflareWorkersAiSystemOne => {
            system_one(http, model, context, api_key, result).await
        }
        _ => result.failed(format!(
            "{} is not a classifier model",
            model.qualified_id()
        )),
    }
}

async fn system_one(
    http: &reqwest::Client,
    model: &ModelDef,
    context: &ClassifierContext,
    api_key: Option<&str>,
    mut result: ClassifierResult,
) -> ClassifierResult {
    let Some(api_key) = api_key.filter(|key| !key.trim().is_empty()) else {
        return result.failed(format!("No API key for provider: {}", model.provider));
    };
    let cloudflare = model.api == WireApi::CloudflareWorkersAiSystemOne;
    let base = match crate::request::expand_placeholders(&model.base_url) {
        Ok(base) => base,
        Err(error) => return result.failed(error),
    };
    let base = base.trim_end_matches('/');

    let request = wire_request(context);
    let (url, payload) = match cloudflare {
        true => (
            format!("{base}/run"),
            json!({ "model": model.id, "input": request }),
        ),
        false => {
            let mut payload = json!({ "model": model.id });
            payload["state"] = request["state"].clone();
            payload["questions"] = request["questions"].clone();
            (format!("{base}/systemone"), payload)
        }
    };
    let label = match cloudflare {
        true => "Cloudflare Workers AI",
        false => "System One API",
    };

    let body = match crate::request::post_json(http, model, &url, Some(api_key), &payload).await {
        Ok(body) => body,
        Err(error) => return result.failed(format!("{label} error: {error}")),
    };
    let output = match cloudflare {
        true => cloudflare_output(&body),
        false => match body.is_object() {
            true => Ok(body),
            false => Err(format!("{label} returned an unexpected response")),
        },
    };
    let output = match output {
        Ok(output) => output,
        Err(error) => return result.failed(error),
    };

    // Read before the answers: a request whose answers cannot be read was still billed.
    result.usage = system_one_usage(model, output.get("usage"));
    match system_one_answers(label, output.get("answers"), context) {
        Ok(answers) => {
            result.answers = answers;
            result
        }
        Err(error) => {
            let usage = result.usage;
            let mut failed = result.failed(error);
            failed.usage = usage;
            failed
        }
    }
}

/// The public questions in System One's own spelling, where a yes-or-no question is a `noul`.
fn wire_request(context: &ClassifierContext) -> Value {
    let mut questions = Map::new();
    for (id, question) in context.questions.iter() {
        let mut wire = serde_json::to_value(question).unwrap_or(Value::Null);
        if matches!(question, ClassifierQuestion::Bool { .. }) {
            wire["type"] = json!("noul");
        }
        questions.insert(id.to_string(), wire);
    }
    json!({ "state": context.state, "questions": questions })
}

/// Workers AI wraps the answer in its API envelope and a run record.
fn cloudflare_output(body: &Value) -> Result<Value, String> {
    const LABEL: &str = "Cloudflare Workers AI";
    if body.get("success") == Some(&Value::Bool(false)) {
        let messages: Vec<&str> = body
            .get("errors")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|error| error.get("message").and_then(Value::as_str))
            .collect();
        return Err(match messages.is_empty() {
            true => format!("{LABEL} request failed"),
            false => format!("{LABEL} error: {}", messages.join("; ")),
        });
    }
    let run = body
        .get("result")
        .filter(|run| run.is_object())
        .ok_or_else(|| format!("{LABEL} returned an unexpected response"))?;
    let state = run
        .get("state")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    if state != "Completed" {
        return Err(format!("{LABEL} run did not complete (state: {state})"));
    }
    run.get("result")
        .filter(|output| output.is_object())
        .cloned()
        .ok_or_else(|| format!("{LABEL} returned an unexpected response"))
}

/// System One's `{ input_tokens, output_tokens }`, priced from the catalog like chat usage. A
/// missing or malformed usage object leaves the result without usage rather than failing it.
fn system_one_usage(model: &ModelDef, usage: Option<&Value>) -> Option<PricedUsage> {
    let usage = usage.filter(|usage| usage.is_object())?;
    if usage.get("input_tokens").is_none() && usage.get("output_tokens").is_none() {
        return None;
    }
    let count = |name: &str| {
        usage
            .get(name)
            .and_then(Value::as_f64)
            .filter(|count| count.is_finite() && *count > 0.0)
            .map(|count| count as u64)
            .unwrap_or(0)
    };
    Some(PricedUsage::priced(
        model,
        token_usage(count("input_tokens"), count("output_tokens")),
    ))
}

fn number(label: &str, value: Option<&Value>, field: &str) -> Result<f64, String> {
    value
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite())
        .ok_or_else(|| format!("{label} returned an invalid {field}"))
}

fn system_one_answers(
    label: &str,
    answers: Option<&Value>,
    context: &ClassifierContext,
) -> Result<Ordered<ClassifierAnswer>, String> {
    let answers = answers
        .and_then(Value::as_object)
        .ok_or_else(|| format!("{label} returned an unexpected response"))?;
    let mut read = Vec::new();
    for (id, question) in context.questions.iter() {
        let answer = answers
            .get(id)
            .filter(|answer| answer.is_object())
            .ok_or_else(|| format!("{label} did not return an answer for {id}"))?;
        let kind = answer.get("type").and_then(Value::as_str);
        let confidence = || {
            number(
                label,
                answer.get("confidence"),
                &format!("confidence for {id}"),
            )
        };
        let parsed = match question {
            ClassifierQuestion::Choice { .. } => {
                let (Some("choice"), Some(choice)) =
                    (kind, answer.get("choice").and_then(Value::as_str))
                else {
                    return Err(format!("{label} did not return a choice answer for {id}"));
                };
                let probabilities = answer
                    .get("probabilities")
                    .and_then(Value::as_object)
                    .ok_or_else(|| format!("{label} returned invalid probabilities for {id}"))?
                    .iter()
                    .map(|(key, probability)| {
                        number(
                            label,
                            Some(probability),
                            &format!("probability for {id}.{key}"),
                        )
                        .map(|probability| (key.clone(), probability))
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                ClassifierAnswer::Choice {
                    choice: choice.to_string(),
                    probabilities: Ordered(probabilities),
                    confidence: confidence()?,
                }
            }
            ClassifierQuestion::Score { .. } => {
                if kind != Some("score") {
                    return Err(format!("{label} did not return a score answer for {id}"));
                }
                ClassifierAnswer::Score {
                    score: number(label, answer.get("score"), &format!("score for {id}"))?,
                    confidence: confidence()?,
                }
            }
            ClassifierQuestion::Bool { .. } => {
                if kind != Some("noul") {
                    return Err(format!("{label} did not return a bool answer for {id}"));
                }
                ClassifierAnswer::Bool {
                    probability: number(
                        label,
                        answer.get("noul"),
                        &format!("probability for {id}"),
                    )?,
                }
            }
        };
        read.push((id.to_string(), parsed));
    }
    Ok(Ordered(read))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bool_question_is_sent_as_a_noul() {
        let context: ClassifierContext = serde_json::from_value(json!({
            "state": { "x": 1 },
            "questions": { "ok": { "type": "bool", "instructions": "?", "criteria": { "true": "y", "false": "n" } } },
        }))
        .unwrap();
        let wire = wire_request(&context);
        assert_eq!(wire["questions"]["ok"]["type"], "noul");
        assert_eq!(wire["state"], json!({ "x": 1 }));
    }

    #[test]
    fn a_cloudflare_run_that_did_not_complete_is_an_error() {
        let error = cloudflare_output(&json!({ "success": true, "result": { "state": "Queued" } }))
            .unwrap_err();
        assert!(error.contains("Queued"), "{error}");
        let error = cloudflare_output(
            &json!({ "success": false, "errors": [{ "message": "bad account" }] }),
        )
        .unwrap_err();
        assert!(error.contains("bad account"), "{error}");
        assert_eq!(
            cloudflare_output(&json!({ "success": true, "result": { "state": "Completed", "result": { "answers": {} } } }))
                .unwrap(),
            json!({ "answers": {} })
        );
    }
}
