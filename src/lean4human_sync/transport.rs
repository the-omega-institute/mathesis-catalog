use super::*;

pub(super) struct Publisher {
    client: Client,
    public: Http,
    subject: String,
    client_id: String,
    client_secret: String,
    token: Option<(String, i64)>,
    proxy: Option<Proxy>,
    nyxid_origin: String,
    disclosure_profile: Option<String>,
}
struct Proxy {
    key: String,
    slug: String,
    connection: String,
}
impl Proxy {
    fn new(key: String, slug: String, connection: String) -> Result<Self> {
        ensure(
            !key.is_empty()
                && key.len() <= 4096
                && key
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-._~+/=".contains(&c)),
            "invalid NyxID proxy credential",
        )?;
        ensure(
            matches(r"^[a-z0-9][a-z0-9-]{0,99}$", &slug),
            "invalid NyxID service slug",
        )?;
        ensure(
            matches(r"^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$", &connection),
            "invalid NyxID connection ID",
        )?;
        Ok(Self {
            key,
            slug,
            connection,
        })
    }
}
impl Publisher {
    pub(super) fn environment(subject: &str) -> Result<Self> {
        let required = |name: &str| {
            std::env::var(name)
                .ok()
                .filter(|v| !v.is_empty())
                .ok_or_else(|| Error::Dependency(format!("{name} required")))
        };
        let mode = std::env::var("MATHESIS_LEAN4HUMAN_SYNC_AUTH")
            .unwrap_or_else(|_| "service-account".into());
        let proxy = match mode.as_str() {
            "service-account" => None,
            "nyxid-proxy" => Some(Proxy::new(
                required("MATHESIS_LEAN4HUMAN_SYNC_NYXID_KEY")?,
                required("MATHESIS_LEAN4HUMAN_SYNC_SERVICE_SLUG")?,
                required("MATHESIS_LEAN4HUMAN_SYNC_CONNECTION_ID")?,
            )?),
            _ => {
                return Err(Error::Invalid(
                    "unknown Lean4Human authentication mode".into(),
                ))
            }
        };
        let (client_id, client_secret) = if proxy.is_none() {
            (
                required("MATHESIS_LEAN4HUMAN_SYNC_CLIENT_ID")?,
                required("MATHESIS_LEAN4HUMAN_SYNC_CLIENT_SECRET")?,
            )
        } else {
            (String::new(), String::new())
        };
        let mut publisher = Self {
            client: Client::builder()
                .redirect(Policy::none())
                .timeout(Duration::from_secs(60))
                .user_agent("mathesis-catalog-control")
                .build()
                .map_err(|_| Error::Dependency("sync HTTP unavailable".into()))?,
            public: Http::new()?,
            subject: subject.into(),
            client_id,
            client_secret,
            token: None,
            proxy,
            nyxid_origin: "https://api.nyxid.ai".into(),
            disclosure_profile: std::env::var(disclosures::CONFIG)
                .ok()
                .filter(|raw| !raw.trim().is_empty()),
        };
        publisher.verify_proxy()?;
        Ok(publisher)
    }
    fn verify_proxy(&mut self) -> Result<()> {
        if self.proxy.is_none() {
            return Ok(());
        }
        let reply = self.request("GET", "/api/v1/me", None, None)?;
        ensure(
            reply.status == 200,
            "registered NyxID connection identity read failed",
        )?;
        let identity: Value = serde_json::from_slice(&reply.bytes)
            .map_err(|_| Error::Invalid("invalid proxy identity response".into()))?;
        ensure(
            identity["subject"] == self.subject
                && identity["serviceId"] == self.proxy.as_ref().unwrap().connection,
            "NyxID connection or publisher subject differs",
        )
    }
    pub(super) fn request(
        &mut self,
        method: &str,
        path: &str,
        key: Option<&str>,
        body: Option<&[u8]>,
    ) -> Result<Reply> {
        let submission = if matches!(method, "POST" | "PUT" | "PATCH" | "DELETE") {
            let raw = self.disclosure_profile.as_ref().ok_or_else(|| {
                Error::Dependency(format!(
                    "{} with runtime-confirmed participants required before writing",
                    disclosures::CONFIG
                ))
            })?;
            let roster = disclosures::configuration(raw)?;
            let (wire, business) = disclosures::wire(body, &roster)?;
            Some((wire, business, roster))
        } else {
            None
        };
        let verb = reqwest::Method::from_bytes(method.as_bytes())
            .map_err(|_| Error::Invalid("invalid publication method".into()))?;
        let mut call = if let Some(proxy) = &self.proxy {
            self.client
                .request(
                    verb,
                    format!(
                        "{}/api/v1/proxy/s/{}{}?_nyxid_via={}",
                        self.nyxid_origin, proxy.slug, path, proxy.connection
                    ),
                )
                .header("X-Api-Key", &proxy.key)
                .header("X-NyxID-Approval-Mode", "async")
        } else {
            let token = self
                .token()
                .map_err(|_| Error::Dependency("publisher authentication unavailable".into()))?;
            self.client
                .request(verb, format!("{DESTINATION}{path}"))
                .bearer_auth(token)
        };
        call = call
            .header("Accept", "application/json")
            .header("X-Chrono-Expected-Subject", &self.subject);
        if let Some(key) = key {
            call = call.header("Idempotency-Key", key);
        }
        if let Some(body) = submission
            .as_ref()
            .map(|(wire, _, _)| wire.as_slice())
            .or(body)
        {
            call = call
                .header("Content-Type", "application/json")
                .body(body.to_vec());
        }
        let response = call
            .send()
            .map_err(|_| Error::Uncertain("Lean4Human publication response unavailable".into()))?;
        let status = response.status().as_u16();
        let retry_at = retry_at(response.headers(), chrono::Utc::now().timestamp());
        let disclosure_id = response
            .headers()
            .get("x-agent-disclosure-id")
            .or_else(|| response.headers().get("x-request-id"))
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let bytes = bounded(response, MAX_RESPONSE).map_err(|_| {
            Error::Uncertain("Lean4Human publication response incomplete or oversized".into())
        })?;
        let disclosure = if let Some((wire, business, roster)) = submission {
            let mut observation = disclosures::start(
                method,
                path,
                &roster,
                &business,
                &wire,
                &bytes,
                status,
                disclosure_id.as_deref(),
            );
            observation["frozenRequestSha256"] = json!(body.map(sha));
            match self.disclosure(&observation) {
                Ok(updated) => observation = updated,
                Err(error) => observation["error"] = json!(error.to_string()),
            }
            Some(observation)
        } else {
            None
        };
        Ok(Reply {
            status,
            bytes,
            retry_at,
            disclosure,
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
    fn disclosure(&mut self, observation: &Value) -> Result<Value> {
        let id = disclosures::receipt_id(observation).ok_or_else(|| {
            Error::Invalid("agent disclosure receipt ID missing or invalid".into())
        })?;
        let reply = self.request(
            "GET",
            &format!("/api/v1/account/agent-disclosures/{id}"),
            None,
            None,
        )?;
        let mut updated = observation.clone();
        disclosures::readback(&mut updated, reply.status, &reply.bytes);
        Ok(updated)
    }
    fn source(&mut self, identity: &str) -> Result<Option<Value>> {
        source(&self.public, identity)
    }
    fn publish(&mut self, key: &str, request: &[u8], recover: Option<&str>) -> Result<Reply> {
        let path = match recover {
            Some(id) => {
                ensure(matches(r"^[a-f0-9]{24}$", id), "invalid recovery ID")?;
                format!("/api/v1/admin/problems/{id}/recover")
            }
            None => "/api/v1/problems/publications".into(),
        };
        self.request(
            "POST",
            &path,
            recover.is_none().then_some(key),
            recover.is_none().then_some(request),
        )
    }
    fn publication(&mut self, id: &str) -> Result<Reply> {
        ensure(matches(r"^[a-f0-9]{24}$", id), "invalid publication ID")?;
        self.request("GET", &format!("/api/v1/admin/problems/{id}"), None, None)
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
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::thread;

    const CONNECTION: &str = "72d0877c-ebca-475a-ba9e-bab5883cd5d3";
    const PERSON: &str = "fixture-person";

    fn proxy_fixture(
        answers: Vec<(u16, Value)>,
    ) -> (
        Publisher,
        thread::JoinHandle<Vec<(String, String, Vec<u8>)>>,
    ) {
        proxy_fixture_headers(
            answers
                .into_iter()
                .map(|(status, body)| (status, body, None))
                .collect(),
        )
    }
    fn proxy_fixture_headers(
        answers: Vec<(u16, Value, Option<&'static str>)>,
    ) -> (
        Publisher,
        thread::JoinHandle<Vec<(String, String, Vec<u8>)>>,
    ) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let worker = thread::spawn(move || {
            let mut seen = Vec::new();
            for (status, body, receipt_id) in answers {
                let (mut socket, _) = listener.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut reader = BufReader::new(socket.try_clone().unwrap());
                let mut first = String::new();
                reader.read_line(&mut first).unwrap();
                let mut headers = String::new();
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if line == "\r\n" {
                        break;
                    }
                    headers.push_str(&line.to_ascii_lowercase());
                }
                let len = headers
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length: "))
                    .map(|n| n.trim().parse::<usize>().unwrap())
                    .unwrap_or(0);
                let mut bytes = vec![0; len];
                reader.read_exact(&mut bytes).unwrap();
                seen.push((first.trim().to_owned(), headers, bytes));
                let body = serde_json::to_vec(&body).unwrap();
                let receipt_header = receipt_id
                    .map(|id| format!("x-request-id: {id}\r\n"))
                    .unwrap_or_default();
                write!(socket, "HTTP/1.1 {status} Test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nRetry-After: 120\r\n{receipt_header}Connection: close\r\n\r\n", body.len()).unwrap();
                socket.write_all(&body).unwrap();
            }
            seen
        });
        let publisher = Publisher {
            client: Client::builder()
                .redirect(Policy::none())
                .timeout(Duration::from_secs(5))
                .build()
                .unwrap(),
            public: Http::new().unwrap(),
            subject: PERSON.into(),
            client_id: String::new(),
            client_secret: String::new(),
            token: None,
            proxy: Some(
                Proxy::new(
                    "fixture-proxy-key".into(),
                    "lean4human-api-service".into(),
                    CONNECTION.into(),
                )
                .unwrap(),
            ),
            nyxid_origin: origin,
            disclosure_profile: Some(
                json!({"agents":[{"tool":"fixture","model":"fixture-model","role":"Forward the saved source review."}]}).to_string(),
            ),
        };
        (publisher, worker)
    }

    #[test]
    fn proxy_binds_original_business_identity_and_propagates_throttle_once() {
        let (mut publisher, worker) = proxy_fixture(vec![
            (200, json!({"subject":PERSON,"serviceId":CONNECTION})),
            (429, json!({"error":"rate_limited"})),
            (200, json!({"id":"a".repeat(24)})),
            (200, json!({"stage":"provisioning"})),
        ]);
        publisher.verify_proxy().unwrap();
        let before = chrono::Utc::now().timestamp();
        let body = b"{\"original\":true}";
        let reply = publisher.publish("fixed-original-key", body, None).unwrap();
        assert_eq!(reply.status, 429);
        assert!(reply.retry_at.unwrap() >= before + 120);
        publisher.publication(&"a".repeat(24)).unwrap();
        publisher
            .publish("fixed-original-key", body, Some(&"a".repeat(24)))
            .unwrap();
        let requests = worker.join().unwrap();
        assert_eq!(requests.len(), 4);
        for (_, headers, _) in &requests {
            assert!(headers.contains("x-api-key: fixture-proxy-key\r\n"));
            assert!(headers.contains(&format!("x-chrono-expected-subject: {PERSON}\r\n")));
            assert!(!headers.contains("authorization:"));
        }
        assert!(requests[0].0.contains(&format!(
            "GET /api/v1/proxy/s/lean4human-api-service/api/v1/me?_nyxid_via={CONNECTION}"
        )));
        assert!(requests[1].0.contains("/api/v1/problems/publications?"));
        assert!(requests[1].1.contains("content-type: application/json\r\n"));
        assert!(requests[1]
            .1
            .contains("idempotency-key: fixed-original-key\r\n"));
        let mut sent: Value = serde_json::from_slice(&requests[1].2).unwrap();
        assert!(sent
            .as_object_mut()
            .unwrap()
            .remove("agentDisclosure")
            .is_some());
        assert_eq!(sent, serde_json::from_slice::<Value>(body).unwrap());
        assert!(requests[2].0.starts_with("GET "));
        assert!(requests[3].0.contains("/recover?"));
        assert!(!requests[3].1.contains("idempotency-key:"));
        let recovered: Value = serde_json::from_slice(&requests[3].2).unwrap();
        assert_eq!(recovered.as_object().unwrap().len(), 1);
        assert!(recovered["agentDisclosure"]["agents"].is_array());
    }

    #[test]
    fn inline_disclosure_is_read_back_on_the_same_connection_without_replaying_the_post() {
        const ID: &str = "01234567-89ab-4cde-8fab-0123456789ab";
        let original = br#"{ "original":true, "statement":"unchanged" }"#;
        let result = json!({"id":"a".repeat(24),"stage":"provisioning"});
        let roster = json!({"agents":[{"tool":"fixture","model":"fixture-model","role":"Forward the saved source review."}]});
        let receipt = json!({"id":ID,"agents":roster["agents"],"reference":"/api/v1/problems/publications",
            "outcome":"accepted","httpStatus":200,"objectId":"a".repeat(24),
            "requestDigest":sha(&serde_json::to_vec(&sorted(&serde_json::from_slice::<Value>(original).unwrap())).unwrap()),
            "responseDigest":sha(&serde_json::to_vec(&result).unwrap())});
        let (mut publisher, worker) =
            proxy_fixture_headers(vec![(200, result, Some(ID)), (200, receipt, None)]);
        let reply = publisher.publish("frozen-key", original, None).unwrap();
        assert_eq!(reply.status, 200);
        let observation = reply.disclosure.unwrap();
        assert_eq!(observation["verified"], true);
        assert_eq!(observation["frozenRequestSha256"], sha(original));
        let requests = worker.join().unwrap();
        assert_eq!(requests.len(), 2);
        assert!(requests[0].1.contains("idempotency-key: frozen-key\r\n"));
        assert!(requests[1]
            .0
            .contains(&format!("/api/v1/account/agent-disclosures/{ID}?")));
        assert!(requests[1].0.starts_with("GET "));
        assert!(requests[1].2.is_empty());
    }

    #[test]
    fn disclosure_readback_failure_keeps_the_original_business_result_and_missing_roster_never_posts(
    ) {
        const ID: &str = "01234567-89ab-4cde-8fab-0123456789ab";
        let result = json!({"id":"a".repeat(24),"stage":"provisioning"});
        let (mut publisher, worker) = proxy_fixture_headers(vec![
            (200, result.clone(), Some(ID)),
            (503, json!({"error":"unavailable"}), None),
        ]);
        let reply = publisher
            .publish("frozen-key", b"{\"original\":true}", None)
            .unwrap();
        assert_eq!(reply.status, 200);
        assert_eq!(
            serde_json::from_slice::<Value>(&reply.bytes).unwrap(),
            result
        );
        assert_eq!(reply.disclosure.unwrap()["verified"], false);
        assert_eq!(worker.join().unwrap().len(), 2);
        let (mut publisher, worker) = proxy_fixture(vec![]);
        publisher.disclosure_profile = None;
        assert!(publisher.publish("frozen-key", b"{}", None).is_err());
        assert!(worker.join().unwrap().is_empty());
        let (mut publisher, worker) = proxy_fixture(vec![(200, json!({"id":"a".repeat(24)}))]);
        publisher.disclosure_profile = Some("invalid roster".into());
        assert!(publisher.publish("frozen-key", b"{}", None).is_err());
        assert_eq!(publisher.publication(&"a".repeat(24)).unwrap().status, 200);
        assert!(worker.join().unwrap()[0].0.starts_with("GET "));
    }

    #[test]
    fn proxy_identity_mismatch_or_invalid_configuration_is_rejected_before_publication() {
        for identity in [
            json!({"subject":"other","serviceId":CONNECTION}),
            json!({"subject":PERSON,"serviceId":"other"}),
        ] {
            let (mut publisher, worker) = proxy_fixture(vec![(200, identity)]);
            assert!(publisher.verify_proxy().is_err());
            assert_eq!(worker.join().unwrap().len(), 1);
        }
        assert!(Proxy::new("secret\nheader".into(), "service".into(), CONNECTION.into()).is_err());
        assert!(Proxy::new("secret".into(), "service/other".into(), CONNECTION.into()).is_err());
        assert!(Proxy::new("secret".into(), "service".into(), "id?other".into()).is_err());
    }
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
            publication_hold: None,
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
