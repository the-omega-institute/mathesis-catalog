use super::*;

pub(super) struct Publisher {
    client: Client,
    public: Http,
    subject: String,
    client_id: String,
    client_secret: String,
    token: Option<(String, i64)>,
}
impl Publisher {
    pub(super) fn environment(subject: &str) -> Result<Self> {
        let required = |name: &str| {
            std::env::var(name)
                .ok()
                .filter(|v| !v.is_empty())
                .ok_or_else(|| Error::Dependency(format!("{name} required")))
        };
        Ok(Self {
            client: Client::builder()
                .redirect(Policy::none())
                .timeout(Duration::from_secs(60))
                .user_agent("mathesis-catalog-control")
                .build()
                .map_err(|_| Error::Dependency("sync HTTP unavailable".into()))?,
            public: Http::new()?,
            subject: subject.into(),
            client_id: required("MATHESIS_LEAN4HUMAN_SYNC_CLIENT_ID")?,
            client_secret: required("MATHESIS_LEAN4HUMAN_SYNC_CLIENT_SECRET")?,
            token: None,
        })
    }
    fn token(&mut self) -> Result<String> {
        let clock = chrono::Utc::now().timestamp();
        if let Some((token, expiry)) = &self.token {
            if *expiry > clock + 300 {
                return Ok(token.clone());
            }
        }
        self.token = None;
        let response = self
            .client
            .post("https://api.nyxid.ai/oauth/token")
            .form(&[
                ("grant_type", "client_credentials"),
                ("client_id", self.client_id.as_str()),
                ("client_secret", self.client_secret.as_str()),
                ("scope", "lean4human:problem.publish"),
            ])
            .send()
            .map_err(|_| Error::Dependency("machine token request unavailable".into()))?;
        ensure(
            response.status().is_success(),
            "machine token request rejected",
        )?;
        let bytes = bounded(response, 64 * 1024)?;
        let response: Value = serde_json::from_slice(&bytes)
            .map_err(|_| Error::Invalid("invalid machine token response".into()))?;
        let token = s(&response["access_token"]);
        ensure(
            response["token_type"]
                .as_str()
                .is_some_and(|v| v.eq_ignore_ascii_case("Bearer"))
                && token.len() <= 16 * 1024
                && token
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-._~+/=".contains(&c)),
            "invalid machine token",
        )?;
        // The server verifies the signature and organization policy. This local
        // comparison prevents accidental caller rotation changing idempotency scope.
        let claims = token
            .split('.')
            .nth(1)
            .and_then(|p| URL_SAFE_NO_PAD.decode(p).ok())
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .ok_or_else(|| Error::Invalid("machine token has no subject".into()))?;
        ensure(
            claims["sub"] == self.subject,
            "machine token subject differs from saved publisher",
        )?;
        let expiry = response["expires_in"]
            .as_i64()
            .filter(|v| *v > 300 && *v <= 86400)
            .and_then(|v| clock.checked_add(v))
            .ok_or_else(|| Error::Invalid("invalid machine token expiry".into()))?;
        self.token = Some((token.into(), expiry));
        Ok(token.into())
    }
}
fn bounded(response: reqwest::blocking::Response, cap: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    response
        .take(cap as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Error::Uncertain("sync response interrupted".into()))?;
    ensure(bytes.len() <= cap, "sync response exceeds bound")?;
    Ok(bytes)
}
impl Receiver for Publisher {
    fn source(&mut self, identity: &str) -> Result<Option<Value>> {
        source(&self.public, identity)
    }
    fn publish(&mut self, key: &str, request: &[u8], recover: Option<&str>) -> Result<Reply> {
        let token = self.token().map_err(|_| {
            Error::Dependency("publisher machine authentication unavailable".into())
        })?;
        let path = match recover {
            Some(id) => {
                ensure(matches(r"^[a-f0-9]{24}$", id), "invalid recovery ID")?;
                format!("/api/v1/admin/problems/{id}/recover")
            }
            None => "/api/v1/problems/publications".into(),
        };
        let mut call = self
            .client
            .post(format!("{DESTINATION}{path}"))
            .bearer_auth(token)
            .header("Accept", "application/json");
        if recover.is_none() {
            call = call
                .header("Idempotency-Key", key)
                .header("Content-Type", "application/json")
                .body(request.to_vec());
        }
        let response = call
            .send()
            .map_err(|_| Error::Uncertain("Lean4Human publication response unavailable".into()))?;
        let status = response.status().as_u16();
        let clock = chrono::Utc::now().timestamp();
        let retry_at = retry_at(response.headers(), clock);
        let bytes = bounded(response, MAX_RESPONSE).map_err(|_| {
            Error::Uncertain("Lean4Human publication response incomplete or oversized".into())
        })?;
        Ok(Reply {
            status,
            bytes,
            retry_at,
        })
    }
    fn ready(&mut self, receipt: &Value, candidate: &Candidate) -> Result<Value> {
        let id = s(&receipt["problemId"]);
        let problem = self
            .public
            .json(&format!("{DESTINATION}/api/v1/problems/{id}"), MAX_RESPONSE)?;
        let repository = format!("https://github.com/lean4human/{id}");
        ensure(
            problem["problemId"] == id
                && problem["target"]["digest"] == candidate.target_sha256
                && sha(s(&problem["leanStatement"]).as_bytes()) == candidate.target_sha256
                && problem["repository"]["id"] == receipt["repository"]["id"]
                && problem["repository"]["url"] == repository,
            "public target binding differs",
        )?;
        let baseline = s(&problem["target"]["baselineSha"]);
        full_sha(baseline)?;
        let prefix = format!("https://raw.githubusercontent.com/lean4human/{id}/{baseline}");
        let registry = self
            .public
            .json(&format!("{prefix}/lean/targets.json"), MAX_RESPONSE)?;
        let target_id = s(&problem["target"]["id"]);
        check_registry(&registry, candidate, target_id)?;
        let path = s(&problem["target"]["sourcePath"]);
        safe_path(path)?;
        ensure(
            path == format!("lean/targets/{target_id}/Target.lean"),
            "unexpected public target path",
        )?;
        let lean = self.public.get(&format!("{prefix}/{path}"), 65536)?;
        ensure(
            sha(&lean) == candidate.target_sha256,
            "frozen Target.lean differs",
        )?;
        Ok(
            json!({"schema":"mathesis.lean4human-ready-readback.v1","identity":candidate.identity,
            "problemId":id,"repositoryId":problem["repository"]["id"],"baselineSha":baseline,
            "target_sha256":candidate.target_sha256,"environment":candidate.environment,"target_url":format!("{repository}/blob/{baseline}/{path}")}),
        )
    }
}
pub(super) fn source(http: &Http, identity: &str) -> Result<Option<Value>> {
    http.request(
        "Mathesis source",
        "GET",
        &format!("{APP}/api/v1/prepared-targets/{}", urlpart(identity)),
        None,
        None,
        None,
        MAX_RESPONSE,
        true,
    )?
    .map(|b| Ok(serde_json::from_slice(&b)?))
    .transpose()
}
fn check_registry(registry: &Value, candidate: &Candidate, target_id: &str) -> Result<()> {
    ensure(
        registry["environment"] == candidate.environment
            && registry["targets"][target_id]["target_digest"] == candidate.target_sha256
            && registry["targets"][target_id]["state"] == "ready",
        "admitted target environment differs",
    )
}
fn retry_at(headers: &reqwest::header::HeaderMap, clock: i64) -> Option<i64> {
    let retry = headers
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| {
            v.parse::<i64>()
                .ok()
                .filter(|s| *s >= 0)
                .and_then(|s| clock.checked_add(s))
                .or_else(|| {
                    chrono::DateTime::parse_from_rfc2822(v)
                        .ok()
                        .map(|d| d.timestamp())
                })
        });
    let reset = headers
        .get("x-ratelimit-remaining")
        .filter(|v| v.as_bytes() == b"0")
        .and_then(|_| headers.get("x-ratelimit-reset"))
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<i64>().ok());
    retry
        .into_iter()
        .chain(reset)
        .filter(|v| *v >= clock && *v <= clock + 7 * 24 * HOUR)
        .max()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_deadlines_and_invalid_headers() {
        let mut h = reqwest::header::HeaderMap::new();
        h.insert("retry-after", "120".parse().unwrap());
        h.insert("x-ratelimit-remaining", "0".parse().unwrap());
        h.insert("x-ratelimit-reset", "1600".parse().unwrap());
        assert_eq!(retry_at(&h, 1000), Some(1600));
        h.insert("retry-after", "-1".parse().unwrap());
        h.insert("x-ratelimit-reset", "999".parse().unwrap());
        assert_eq!(retry_at(&h, 1000), None);
    }
    #[test]
    fn registry_readback_refuses_different_environment_target_or_preparing_state() {
        let candidate = Candidate {
            identity: "fixture".into(),
            fingerprint: String::new(),
            package_sha256: String::new(),
            target_sha256: "a".repeat(64),
            environment: json!({"lean_toolchain":"v4.35.0","mathlib_revision":"b".repeat(40)}),
            priority: 0,
            needs_source_form: false,
            request: vec![],
            package: vec![],
            catalog_revision: None,
        };
        let registry = json!({"environment":candidate.environment,"targets":{"proposition":{"state":"ready","target_digest":candidate.target_sha256}}});
        check_registry(&registry, &candidate, "proposition").unwrap();
        let mut changed = registry.clone();
        changed["environment"]["mathlib_revision"] = json!("c".repeat(40));
        assert!(check_registry(&changed, &candidate, "proposition").is_err());
        let mut changed = registry.clone();
        changed["targets"]["proposition"]["target_digest"] = json!("d".repeat(64));
        assert!(check_registry(&changed, &candidate, "proposition").is_err());
        let mut changed = registry;
        changed["targets"]["proposition"]["state"] = json!("preparing");
        assert!(check_registry(&changed, &candidate, "proposition").is_err());
    }
    #[test]
    #[ignore = "caller-selected real Catalog snapshot and public Mathesis read; no credentials or mutations"]
    fn actual_published_entry_matches_the_planned_source_gate() {
        let root =
            std::env::var("MATHESIS_SYNC_ACTUAL_CATALOG").expect("select actual Catalog snapshot");
        let inv = inventory(Path::new(&root)).unwrap();
        let candidate = inv
            .candidates
            .values()
            .min_by_key(|c| (c.priority, &c.identity))
            .expect("published candidate");
        let live = source(&Http::new().unwrap(), &candidate.identity)
            .unwrap()
            .expect("currently public source");
        assert_eq!(
            entry_fingerprint(&live).unwrap(),
            candidate.fingerprint,
            "published Mathesis entry differs from selected Catalog snapshot"
        );
        println!(
            "Read-only source gate matched {} ({})",
            candidate.identity, candidate.target_sha256
        );
    }
}
