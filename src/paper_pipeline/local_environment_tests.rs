//! Real process-boundary checks using only synthetic credentials and a fake CLI.
use super::*;
use std::{collections::BTreeSet, os::unix::fs::PermissionsExt};

const CHILD: &str = "MATHESIS_LOCAL_CODEX_ENVIRONMENT_FIXTURE";
const FORBIDDEN: [&str; 18] = [
    "PUBLISHER_TOKEN",
    "GH_TOKEN",
    "GITHUB_TOKEN",
    "GITHUB_APP_PRIVATE_KEY",
    "CMA_ACCESS_TOKEN",
    "CMA_TOKEN",
    "NYXID_ACCESS_TOKEN",
    "ZENODO_ACCESS_TOKEN",
    "MATHESIS_PAPER_SOURCE_TOKEN",
    "MATHESIS_PUBLISHER_APP_PRIVATE_KEY",
    "MATHESIS_CORE_PUBLISHER_APP_PRIVATE_KEY",
    "MATHESIS_CORE_PUBLISHER_TOKEN",
    "WISHPOOL_MONGODB_URI",
    "KUBECONFIG",
    "DEPLOYMENT_TOKEN",
    "AWS_SECRET_ACCESS_KEY",
    "UNLISTED_PROVIDER_CREDENTIAL",
    CHILD,
];

fn runtime(root: &Path) -> BTreeMap<String, String> {
    let marker = sha(root.to_string_lossy().as_bytes());
    BTreeMap::from(
        [
            ("HOME", root.join("home").to_string_lossy().into_owned()),
            (
                "CODEX_HOME",
                root.join("codex-home").to_string_lossy().into_owned(),
            ),
            (
                "PATH",
                format!("{}:/usr/bin:/bin", root.join("bin").display()),
            ),
            ("USER", "fixture-user".into()),
            ("LOGNAME", "fixture-user".into()),
            ("LANG", "C".into()),
            ("LANGUAGE", "C".into()),
            ("LC_ALL", "C".into()),
            ("LC_CTYPE", "C".into()),
            ("TMPDIR", root.join("temp").to_string_lossy().into_owned()),
            ("TMP", root.join("temp").to_string_lossy().into_owned()),
            ("TEMP", root.join("temp").to_string_lossy().into_owned()),
            ("OPENAI_API_KEY", format!("synthetic-openai-{marker}")),
            ("CODEX_API_KEY", format!("synthetic-codex-{marker}")),
            ("OPENAI_BASE_URL", "https://model.fixture.invalid/v1".into()),
        ]
        .map(|(key, value)| (key.into(), value)),
    )
}

struct LoseTerminal<'a>(&'a mut Rehearsal);
impl Checkpoints for LoseTerminal<'_> {
    fn get(&mut self, key: &str) -> Result<Option<Value>> {
        self.0.get(key)
    }
    fn jobs(&mut self) -> Result<Vec<Value>> {
        self.0.jobs()
    }
    fn create(&mut self, state: &Value) -> Result<()> {
        self.0.create(state)
    }
    fn save(&mut self, state: &Value) -> Result<()> {
        if state["local_exit_success"] == true {
            return Err(Error::Uncertain(
                "synthetic lost terminal checkpoint; original child already completed".into(),
            ));
        }
        self.0.save(state)
    }
    fn bytes(&mut self, path: &str) -> Result<Option<Vec<u8>>> {
        self.0.bytes(path)
    }
    fn preserve(&mut self, state: &Value, path: &str, bytes: &[u8]) -> Result<()> {
        self.0.preserve(state, path, bytes)
    }
}

fn check_audit_schema(original: &Value, directory: &Path, path: &str) {
    assert!(!Path::new(path).exists(), "temporary schema retained");
    let schema = read(&directory.join("schema-copy.json")).unwrap();
    let properties = &schema["properties"];
    let clause = &properties["clauses"]["items"];
    for object_schema in [&schema, clause] {
        assert_eq!(object_schema["type"], "object");
        assert_eq!(object_schema["additionalProperties"], false);
        assert_eq!(
            object_schema["required"],
            json!(object(&object_schema["properties"])
                .unwrap()
                .keys()
                .collect::<Vec<_>>())
        );
    }
    let (_, packet) = s(&original["request"]["initial_message"])
        .rsplit_once("\n\nComplete host packet:\n")
        .unwrap();
    let packet: Value = serde_json::from_str(packet).unwrap();
    let binding = &packet["audit_binding"];
    assert_eq!(object(binding).unwrap().len(), 6);
    assert_eq!(binding["reviewer_operation"], original["key"]);
    for (field, value) in object(binding).unwrap() {
        assert_eq!(properties[field], json!({"type":"string","enum":[value]}));
    }
    assert_eq!(
        properties["disposition"]["enum"],
        json!(["supported", "revise"])
    );
    assert_eq!(
        properties["omitted_source_clauses"],
        json!({"type":"array","items":{"type":"string"}})
    );
    assert_eq!(
        properties["source_completeness_argument"],
        json!({"type":"string"})
    );
    assert_eq!(properties["clauses"]["type"], "array");
    assert_eq!(
        clause["properties"]["verdict"]["enum"],
        json!(["matches", "gap"])
    );
    for field in [
        "clause",
        "quantifiers",
        "definitions",
        "hypotheses",
        "conclusion",
        "boundary_cases",
        "nonvacuity",
        "dependencies",
        "scope_and_credit",
    ] {
        assert_eq!(clause["properties"][field], json!({"type":"string"}));
    }
}

fn exercise(root: &Path) {
    let expected_runtime = runtime(root);
    for partial in [false, true] {
        let case = root.join(if partial {
            "deadline-partial"
        } else {
            "deadline-empty"
        });
        let mut store = Rehearsal::open(&case).unwrap();
        let mut op = intent_tests::original_intent(true, false);
        op.as_object_mut().unwrap().remove("local_receipt");
        store.create(&op).unwrap();
        let key = s(&op["key"]).to_owned();
        let dir = case.join(&key);
        assert!(matches!(
            local_codex(&mut op, &mut store, &case, &json!({"deadline_seconds":2})),
            Err(Error::Uncertain(_))
        ));
        let saved = store.get(&key).unwrap().unwrap();
        assert_eq!(
            saved["phase"],
            if partial {
                "authoring"
            } else {
                "needs_attention"
            }
        );
        assert_eq!(saved["local_timeout"].is_object(), !partial);
        assert!(saved["local_receipt"].is_null() && saved["output_saved"].is_null());
        assert_eq!(dir.join("response.json").exists(), partial);
        assert!(matches!(
            intent_tests::ordinary_stage(true, false, &mut store, &case, None),
            Err(Error::Uncertain(_))
        ));
        assert_eq!(fs::read(dir.join("launches")).unwrap(), b"launch\n");
    }
    for whole in [false, true] {
        for audit in [false, true] {
            let case = root.join(format!("work-{whole}-{audit}"));
            let mut original = intent_tests::original_intent(whole, audit);
            original.as_object_mut().unwrap().remove("local_receipt");
            let key = s(&original["key"]);
            let directory = case.join(key);
            let stage = s(&original["identity"]["stage"]);
            let mut store = Rehearsal::open(&case).unwrap();
            store.create(&original).unwrap();
            assert_eq!(
                intent_tests::ordinary_stage(whole, audit, &mut store, &case, None)
                    .unwrap()
                    .unwrap(),
                intent_tests::OUTPUT
            );
            let saved = store.get(key).unwrap().unwrap();
            for field in [
                "request",
                "request_serialized",
                "identity",
                "key",
                "idempotency_key",
                "cma_origin",
                "opaque_original_receipt",
            ] {
                assert_eq!(saved[field], original[field], "preserve {field}");
            }
            assert_eq!(
                fs::read(directory.join("prompt.txt")).unwrap(),
                s(&original["request"]["initial_message"]).as_bytes()
            );
            let argv = fs::read_to_string(directory.join("argv.txt")).unwrap();
            let output = directory.join("response.json");
            let mut expected = vec![
                "exec",
                "--ignore-rules",
                "--ephemeral",
                "--skip-git-repo-check",
                "--sandbox",
                "read-only",
                "--model",
                s(&original["request"]["profile"]["model"]),
                "-c",
                "model_reasoning_effort=\"high\"",
                "--json",
            ];
            if audit && !whole {
                let mut args = argv.lines().skip(expected.len());
                assert_eq!(args.next(), Some("--output-schema"));
                let path = args.next().unwrap();
                check_audit_schema(&original, &directory, path);
                expected.extend(["--output-schema", path]);
            }
            expected.extend(["--output-last-message", output.to_str().unwrap(), "-"]);
            assert_eq!(argv.lines().collect::<Vec<_>>(), expected);
            let keys: BTreeSet<_> = fs::read_to_string(directory.join("environment.keys"))
                .unwrap()
                .lines()
                .map(str::to_owned)
                .collect();
            for name in expected_runtime.keys() {
                assert!(keys.contains(name), "runtime key missing: {name}");
            }
            for name in FORBIDDEN {
                assert!(!keys.contains(name), "host key reached fake Codex: {name}");
            }
            for name in &keys {
                assert!(
                    expected_runtime.contains_key(name)
                        || ["PWD", "SHLVL", "_"].contains(&name.as_str()),
                    "unexpected child environment key: {name}"
                );
            }
            assert_eq!(
                fs::read(directory.join("events.jsonl")).unwrap(),
                intent_tests::EVENTS
            );
            assert_eq!(
                fs::read(directory.join("stderr.log")).unwrap(),
                intent_tests::ERRORS
            );
            assert_eq!(saved["local_receipt"]["thread_id"], "original-thread");
            assert_eq!(
                saved["local_receipt"]["events_sha256"],
                sha(intent_tests::EVENTS)
            );
            assert_eq!(
                saved["local_receipt"]["stderr_sha256"],
                sha(intent_tests::ERRORS)
            );
            assert_eq!(
                store.bytes(&output_path(&saved, stage)).unwrap().unwrap(),
                intent_tests::OUTPUT
            );
            for name in ["OPENAI_API_KEY", "CODEX_API_KEY"] {
                assert!(
                    !serde_json::to_string(&saved)
                        .unwrap()
                        .contains(&expected_runtime[name]),
                    "model credential entered saved operation"
                );
            }
            for _ in 0..2 {
                assert_eq!(
                    intent_tests::ordinary_stage(whole, audit, &mut store, &case, None)
                        .unwrap()
                        .unwrap(),
                    intent_tests::OUTPUT
                );
                assert_eq!(store.get(key).unwrap().unwrap(), saved);
            }
            assert_eq!(fs::read(directory.join("launches")).unwrap(), b"launch\n");

            // A completed original child whose final checkpoint was lost is
            // recovered from its original events/output, without another spawn.
            let completed_case = root.join(format!("completed-{whole}-{audit}"));
            let mut completed_store = Rehearsal::open(&completed_case).unwrap();
            completed_store.create(&original).unwrap();
            let mut completed = original.clone();
            assert!(matches!(
                local_codex(
                    &mut completed,
                    &mut LoseTerminal(&mut completed_store),
                    &completed_case,
                    &resources()
                ),
                Err(Error::Uncertain(_))
            ));
            let started = completed_store.get(key).unwrap().unwrap();
            assert_eq!(started["local_started"], true);
            assert_eq!(started["phase"], "authoring");
            assert!(started["local_exit_code"].is_null());
            for _ in 0..2 {
                assert_eq!(
                    intent_tests::ordinary_stage(
                        whole,
                        audit,
                        &mut completed_store,
                        &completed_case,
                        None
                    )
                    .unwrap()
                    .unwrap(),
                    intent_tests::OUTPUT
                );
            }
            assert_eq!(
                fs::read(completed_case.join(key).join("launches")).unwrap(),
                b"launch\n"
            );
            assert_eq!(
                fs::read(completed_case.join(key).join("events.jsonl")).unwrap(),
                intent_tests::EVENTS
            );
            let recovered = completed_store.get(key).unwrap().unwrap();
            for field in [
                "request",
                "request_serialized",
                "identity",
                "key",
                "idempotency_key",
                "cma_origin",
                "opaque_original_receipt",
            ] {
                assert_eq!(
                    recovered[field], original[field],
                    "recover original {field}"
                );
            }

            // An admitted started operation without completed output remains
            // uncertain even though the same fake executable is available.
            let missing = root.join(format!("missing-{whole}-{audit}"));
            let mut missing_store = Rehearsal::open(&missing).unwrap();
            let mut started = original.clone();
            started["local_started"] = json!(true);
            started["phase"] = json!("authoring");
            missing_store.create(&started).unwrap();
            for _ in 0..2 {
                assert!(matches!(
                    intent_tests::ordinary_stage(whole, audit, &mut missing_store, &missing, None),
                    Err(Error::Uncertain(_))
                ));
                assert_eq!(missing_store.get(key).unwrap().unwrap(), started);
            }
            assert!(!missing.join(key).join("launches").exists());
        }
    }
}

#[test]
fn local_codex_runtime_and_model_auth_are_kept_without_host_authority() {
    if let Some(root) = std::env::var_os(CHILD) {
        exercise(Path::new(&root));
        return;
    }
    // The parent test process and its real credentials are untouched. This
    // filtered child receives only fixture runtime values and fake authority.
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path();
    for directory in ["bin", "home", "codex-home", "temp"] {
        fs::create_dir(root.join(directory)).unwrap();
    }
    let runtime = runtime(root);
    let quote = |text: &str| format!("'{}'", text.replace('\'', "'\\''"));
    let mut script = "#!/bin/sh\nset -eu\n".to_owned();
    for (name, value) in &runtime {
        script.push_str(&format!("if [ \"${{{name}+x}}\" != x ] || [ \"${name}\" != {} ]; then printf 'runtime mismatch: {name}\\n' >&2; exit 86; fi\n",quote(value)));
    }
    script.push_str(r#"/usr/bin/env | /usr/bin/sed 's/=.*//' > environment.keys
printf '%s\n' "$@" > argv.txt
while [ "$1" != '--output-last-message' ]; do
    if [ "$1" = '--output-schema' ]; then cat "$2" > schema-copy.json; fi
    shift
done
shift
output=$1
cat > prompt.txt
case "$output" in
  */deadline-*/*/response.json)
    printf 'launch\n' >> launches
    printf '%s\n' '{"type":"thread.started","thread_id":"fixture"}' '{"type":"turn.started"}'
    : > "$output"
    case "$output" in */deadline-partial/*) printf 'partial' > "$output" ;; esac
    exec sleep 20
    ;;
esac
printf 'Original opaque output bytes.\n' > "$output"
printf '%s\n' '{"type":"thread.started","thread_id":"original-thread","opaque":{"z":2,"a":1}}' '{"type":"turn.completed"}'
printf 'Original opaque stderr.\n' >&2
printf 'launch\n' >> launches
"#);
    let executable = root.join("bin/codex");
    fs::write(&executable, script).unwrap();
    fs::set_permissions(executable, fs::Permissions::from_mode(0o700)).unwrap();
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.args(["--exact","paper_pipeline::tests::local_environment_tests::local_codex_runtime_and_model_auth_are_kept_without_host_authority","--nocapture"])
        .env_clear().envs(runtime).env(CHILD,root);
    for name in FORBIDDEN.into_iter().filter(|name| *name != CHILD) {
        command.env(
            name,
            format!(
                "synthetic-forbidden-{}",
                sha(format!("{}{name}", root.display()).as_bytes())
            ),
        );
    }
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
