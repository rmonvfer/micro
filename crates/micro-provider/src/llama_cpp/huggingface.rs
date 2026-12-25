//! Hugging Face Hub client for discovering GGUF models and quantizations.

use super::encode;
use super::REQUEST_TIMEOUT;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::SystemTime;

pub const DEFAULT_URL: &str = "https://huggingface.co";

/// A repository a search found.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub id: String,
    pub downloads: u64,
}

/// One quantization a repository offers, and its size when every file of it says.
#[derive(Debug, Clone, PartialEq)]
pub struct Quantization {
    pub name: String,
    pub size: Option<u64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Details {
    pub id: String,
    /// `None` when anyone may download it, otherwise how access is granted.
    pub gated: Option<String>,
    /// The usual choice, `Q4_K_M`, first, then smallest first.
    pub quantizations: Vec<Quantization>,
}

/// The token to search with: `HF_TOKEN`, then the files the Hugging Face tools write.
pub fn find_token() -> Option<String> {
    if let Some(token) = std::env::var("HF_TOKEN")
        .ok()
        .map(|token| token.trim().to_string())
        .filter(|token| !token.is_empty())
    {
        return Some(token);
    }
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let candidates = [
        std::env::var_os("HF_TOKEN_PATH").map(PathBuf::from),
        std::env::var_os("HF_HOME").map(|home| PathBuf::from(home).join("token")),
        std::env::var_os("XDG_CACHE_HOME")
            .map(|cache| PathBuf::from(cache).join("huggingface").join("token")),
        home.map(|home| home.join(".cache").join("huggingface").join("token")),
    ];
    candidates.into_iter().flatten().find_map(|path| {
        std::fs::read_to_string(path)
            .ok()
            .map(|token| token.trim().to_string())
            .filter(|token| !token.is_empty())
    })
}

pub struct HuggingFace {
    base_url: String,
    token: Option<String>,
    http: reqwest::Client,
}

impl HuggingFace {
    pub fn new(base_url: &str, token: Option<String>) -> HuggingFace {
        HuggingFace {
            base_url: base_url.trim_end_matches('/').to_string(),
            token,
            http: crate::http_client(),
        }
    }

    async fn get(&self, path: &str) -> Result<Value, String> {
        let mut request = self
            .http
            .get(format!("{}{path}", self.base_url))
            .timeout(REQUEST_TIMEOUT);
        if let Some(token) = &self.token {
            request = request.bearer_auth(token);
        }
        let response = request
            .send()
            .await
            .map_err(|error| format!("cannot reach Hugging Face: {error}"))?;
        let status = response.status();
        let retry_after = crate::retry::retry_after(response.headers(), SystemTime::now())
            .map(|wait| wait.as_secs());
        let payload: Value = response.json().await.unwrap_or(Value::Null);
        if status.as_u16() == 429 {
            return Err(match retry_after {
                Some(seconds) => {
                    format!("Hugging Face rate limit reached; retry in {seconds}s")
                }
                None => "Hugging Face rate limit reached".to_string(),
            });
        }
        if !status.is_success() {
            return Err(payload
                .get("error")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| format!("Hugging Face returned HTTP {}", status.as_u16())));
        }
        Ok(payload)
    }

    /// GGUF repositories matching `query`, most downloaded first.
    pub async fn search(&self, query: &str) -> Result<Vec<Found>, String> {
        let payload = self
            .get(&format!(
                "/api/models?search={}&filter=gguf&sort=downloads&direction=-1&limit=20",
                encode(query)
            ))
            .await?;
        let listed = payload
            .as_array()
            .ok_or("Hugging Face returned invalid search results")?;
        Ok(listed
            .iter()
            .filter_map(|model| {
                Some(Found {
                    id: model.get("id")?.as_str()?.to_string(),
                    downloads: model.get("downloads").and_then(Value::as_u64).unwrap_or(0),
                })
            })
            .collect())
    }

    /// The quantizations a repository offers, and whether it is gated.
    pub async fn details(&self, id: &str) -> Result<Details, String> {
        let path: Vec<String> = id.split('/').map(encode).collect();
        let payload = self
            .get(&format!("/api/models/{}?blobs=true", path.join("/")))
            .await?;
        let mut sizes: BTreeMap<String, (u64, bool)> = BTreeMap::new();
        for file in payload
            .get("siblings")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(name) = file.get("rfilename").and_then(Value::as_str) else {
                continue;
            };
            let Some(quantization) = quantization_of(name) else {
                continue;
            };
            let entry = sizes.entry(quantization).or_insert((0, true));
            match file.get("size").and_then(Value::as_u64) {
                Some(size) => entry.0 += size,
                None => entry.1 = false,
            }
        }
        let mut quantizations: Vec<Quantization> = sizes
            .into_iter()
            .map(|(name, (size, complete))| Quantization {
                name,
                size: complete.then_some(size),
            })
            .collect();
        quantizations.sort_by(|left, right| {
            (left.name != "Q4_K_M")
                .cmp(&(right.name != "Q4_K_M"))
                .then(
                    left.size
                        .unwrap_or(u64::MAX)
                        .cmp(&right.size.unwrap_or(u64::MAX)),
                )
                .then(left.name.cmp(&right.name))
        });
        let gated = match payload.get("gated") {
            Some(Value::String(how)) => Some(how.clone()),
            _ => None,
        };
        Ok(Details {
            id: payload
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or(id)
                .to_string(),
            gated,
            quantizations,
        })
    }
}

/// The quantization a GGUF file is, read from its name; projector files and other files are
/// none.
pub fn quantization_of(path: &str) -> Option<String> {
    let file = path.rsplit('/').next()?;
    let lower = file.to_ascii_lowercase();
    if !lower.ends_with(".gguf") || lower.starts_with("mmproj") {
        return None;
    }
    let mut stem = &file[..file.len() - 5];
    // `-00001-of-00003` marks one shard of a split file.
    if let Some(at) = stem.rfind("-of-") {
        let (head, tail) = stem.split_at(at);
        let shard = head.rsplit('-').next().unwrap_or_default();
        if tail.len() == 9
            && tail[4..].bytes().all(|byte| byte.is_ascii_digit())
            && shard.len() == 5
            && shard.bytes().all(|byte| byte.is_ascii_digit())
        {
            stem = &head[..head.len() - 6];
        }
    }
    let tail = stem.rsplit(['-', '_', '.']).collect::<Vec<_>>();
    // The quantization is the stem's last separated parts, read back to front until a part
    // starts one: `Q4_K_M` spans three parts, `UD-Q4_K_XL` four.
    for take in 1..=tail.len().min(5) {
        let candidate = tail[..take]
            .iter()
            .rev()
            .copied()
            .collect::<Vec<_>>()
            .join("_");
        let upper = candidate.to_ascii_uppercase();
        if is_quantization(&upper) {
            let with_ud = tail
                .get(take)
                .is_some_and(|part| part.eq_ignore_ascii_case("ud"));
            return Some(match with_ud {
                true => format!("UD-{upper}"),
                false => upper,
            });
        }
    }
    None
}

/// `Q4_K_M`, `IQ2_XXS`, `BF16`, `F16`, `F32`, `MXFP4` and their kind.
fn is_quantization(name: &str) -> bool {
    let mut parts = name.split('_');
    let Some(head) = parts.next() else {
        return false;
    };
    let rest: Vec<&str> = parts.collect();
    let alnum = |part: &&str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric());
    let numbered = |prefix: &str| {
        head.strip_prefix(prefix)
            .is_some_and(|digits| digits.len() == 1 && digits.bytes().all(|b| b.is_ascii_digit()))
    };
    if numbered("Q") || numbered("IQ") {
        return !rest.is_empty() && rest.iter().all(alnum);
    }
    if numbered("MXFP") {
        return rest.iter().all(alnum);
    }
    matches!(head, "BF16" | "F16" | "F32") && rest.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quantization_is_read_from_a_file_name() {
        assert_eq!(
            quantization_of("gemma-3-4b-it-Q4_K_M.gguf").as_deref(),
            Some("Q4_K_M")
        );
        assert_eq!(
            quantization_of("sub/Model.IQ2_XXS.gguf").as_deref(),
            Some("IQ2_XXS")
        );
        assert_eq!(quantization_of("model-BF16.gguf").as_deref(), Some("BF16"));
        assert_eq!(
            quantization_of("large-Q4_K_M-00002-of-00003.gguf").as_deref(),
            Some("Q4_K_M")
        );
        assert_eq!(
            quantization_of("model-UD-Q4_K_XL.gguf").as_deref(),
            Some("UD-Q4_K_XL")
        );
        assert_eq!(quantization_of("mmproj-F16.gguf"), None);
        assert_eq!(quantization_of("README.md"), None);
        assert_eq!(quantization_of("plain-model.gguf"), None);
    }
}
