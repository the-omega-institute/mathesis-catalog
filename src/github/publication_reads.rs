//! A publication reads one immutable state tree. Previously published check
//! fields can supply a blob only when its complete Git hash matches that tree.
use super::*;

impl Ledger<'_> {
    pub(super) fn publication_state(&mut self) -> Result<State> {
        match &self.prepared_read_snapshot {
            Some(state) => Ok(state.clone()),
            None => self.api.state("production-state"),
        }
    }

    pub(super) fn publication_blob(&mut self, row: &Value) -> Result<Vec<u8>> {
        let sha = s(&row["sha"]);
        if self.prepared_read_snapshot.is_some() || self.local_source {
            if let Some(bytes) = self.publication_blobs.get(sha) {
                return Ok(bytes.clone());
            }
        }
        let bytes = self.api.blob("production-state", row)?;
        if self.prepared_read_snapshot.is_some() || self.local_source {
            if self.local_source {
                ensure(blob_sha(&bytes) == sha, "ledger blob differs from Git tree")?;
            }
            self.publication_blobs.insert(sha.into(), bytes.clone());
        }
        Ok(bytes)
    }

    #[cfg(feature = "pipeline")]
    pub(crate) fn seed_prepared_checks(&mut self, feed: &Value) -> Result<usize> {
        use crate::paper_pipeline::whole::publication::lean_check;
        ensure(
            self.prepared_read_snapshot.is_some(),
            "check reuse needs an immutable publication pin",
        )?;
        let mut prototypes: BTreeMap<String, Value> = BTreeMap::new();
        let mut reused = 0;
        for target in arr(&feed["targets"]) {
            let check = &target["template"]["lean_check"];
            let digest = s(&target["target"]["sha256"]);
            if check["state"] != "passed"
                || check["checker"] != lean_check::CHECKER
                || check["closed_prop_guard"] != true
                || check["target_sha256"] != digest
            {
                continue;
            }
            let environment = &target["target"]["environment"];
            let key = lean_check::key(digest, environment);
            let path = format!("prepared-checks/{key}.json");
            let Some(row) = self
                .prepared_read_snapshot
                .as_ref()
                .unwrap()
                .entries
                .get(&path)
                .cloned()
            else {
                continue;
            };
            let environment_key = sha(&packed(environment));
            if !prototypes.contains_key(&environment_key) {
                let bytes = self.publication_blob(&row)?;
                let original: Value = serde_json::from_slice(&bytes)?;
                if original["schema"] != lean_check::SCHEMA
                    || original["checker"] != lean_check::CHECKER
                    || original["environment"] != *environment
                    || original["state"] != "passed"
                    || original["closed_prop_guard"] != true
                {
                    continue;
                }
                prototypes.insert(environment_key.clone(), original);
            }
            let mut candidate = prototypes[&environment_key].clone();
            candidate["key"] = json!(key);
            candidate["target_sha256"] = json!(digest);
            candidate["state"] = check["state"].clone();
            candidate["closed_prop_guard"] = check["closed_prop_guard"].clone();
            candidate["checked_at"] = check["checked_at"].clone();
            let bytes = packed(&candidate);
            if blob_sha(&bytes) == row["sha"] {
                self.publication_blobs.insert(s(&row["sha"]).into(), bytes);
                reused += 1;
            }
        }
        Ok(reused)
    }
}

#[cfg(all(test, feature = "pipeline"))]
mod tests {
    use super::*;
    use crate::github::ledger_tests::Git;
    use crate::paper_pipeline::whole::publication::lean_check;

    struct Counted {
        git: Git,
        trees: usize,
        blobs: usize,
    }
    impl Api for Counted {
        fn call(
            &mut self,
            method: &str,
            path: &str,
            body: Option<&Value>,
            missing: bool,
        ) -> Result<Option<Value>> {
            if method == "GET" && path.contains("/trees/") {
                self.trees += 1;
            }
            if method == "GET" && path.contains("/blobs/") {
                self.blobs += 1;
            }
            self.git.call(method, path, body, missing)
        }
    }
    fn record(digest: char) -> Value {
        let environment =
            json!({"lean_toolchain":"fixture-pinned","mathlib_revision":"a".repeat(40)});
        let target = digest.to_string().repeat(64);
        json!({"schema":lean_check::SCHEMA,"key":lean_check::key(&target,&environment),
            "checker":lean_check::CHECKER,"target_sha256":target,"environment":environment,
            "environment_files":{"lean-toolchain":"a".repeat(64),"lakefile.toml":"b".repeat(64),"lake-manifest.json":"c".repeat(64)},
            "state":"passed","closed_prop_guard":true,"checked_at":"2026-12-08T00:00:00Z",
            "scope":"statement elaboration only; no proof, owner admission, receipt or credit"})
    }
    fn feed(records: &[Value]) -> Value {
        json!({"targets":records.iter().map(|r| json!({
            "target":{"sha256":r["target_sha256"],"environment":r["environment"]},
            "template":{"lean_check":{"state":r["state"],"checker":r["checker"],
                "closed_prop_guard":r["closed_prop_guard"],"checked_at":r["checked_at"],"target_sha256":r["target_sha256"]}}
        })).collect::<Vec<_>>()})
    }
    fn api(records: &[Value]) -> Counted {
        Counted {
            git: Git::new(
                &records
                    .iter()
                    .map(|r| (format!("prepared-checks/{}.json", s(&r["key"])), packed(r)))
                    .collect(),
            ),
            trees: 0,
            blobs: 0,
        }
    }

    #[test]
    fn published_checks_reuse_only_identical_private_git_objects() {
        let records = [record('a'), record('b')];
        let mut api = api(&records);
        let mut reader = Ledger::new(&mut api, "production-state").unwrap();
        reader.pin_prepared_checks().unwrap();
        assert_eq!(reader.seed_prepared_checks(&feed(&records)).unwrap(), 2);
        for record in &records {
            assert_eq!(
                reader.prepared_check(s(&record["key"])).unwrap().as_ref(),
                Some(record)
            );
        }
        assert!(reader
            .save_prepared_check(s(&records[0]["key"]), &records[0])
            .is_err());
        drop(reader);
        assert_eq!(api.trees, 1);
        assert_eq!(api.blobs,1,"one original record supplies the environment; every reuse still matches its complete Git hash");
    }

    #[test]
    fn changed_receipts_and_incomplete_public_fields_fall_back_to_original_blobs() {
        for extra_private_field in [false, true] {
            let public_records = [record('a'), record('b')];
            let mut private_records = public_records.clone();
            if extra_private_field {
                private_records[1]["opaque_original_evidence"] = json!([3, 7, 11]);
            } else {
                private_records[1]["checked_at"] = json!("2026-12-08T01:00:00Z");
            }
            let mut api = api(&private_records);
            let mut reader = Ledger::new(&mut api, "production-state").unwrap();
            reader.pin_prepared_checks().unwrap();
            assert_eq!(
                reader.seed_prepared_checks(&feed(&public_records)).unwrap(),
                1
            );
            assert_eq!(
                reader
                    .prepared_check(s(&private_records[1]["key"]))
                    .unwrap(),
                Some(private_records[1].clone())
            );
            drop(reader);
            assert_eq!(
                api.blobs, 2,
                "a mismatched candidate never replaces the original record"
            );
        }
    }

    #[test]
    fn publication_job_reads_share_one_pin_and_preserve_original_bytes_under_a_writer() {
        let key = "a".repeat(64);
        let old = json!({"key":key,"phase":"prepared","opaque":[1,2]});
        let mut api = Counted {
            git: Git::new(&BTreeMap::from([(
                format!("jobs/{key}.json"),
                packed(&old),
            )])),
            trees: 0,
            blobs: 0,
        };
        let mut peer = api.git.peer();
        let mut reader = Ledger::new(&mut api, "production-state").unwrap();
        reader.pin_prepared_checks().unwrap();
        assert_eq!(reader.get(&key).unwrap(), Some(old.clone()));
        let mut writer = Ledger::new(&mut peer, "production-state").unwrap();
        writer.get(&key).unwrap();
        let newer = json!({"key":key,"phase":"published","opaque":[1,2,3]});
        writer.save(&newer).unwrap();
        assert_eq!(reader.jobs().unwrap(), vec![old.clone()]);
        assert_eq!(reader.get(&key).unwrap(), Some(old.clone()));
        assert!(reader.save(&old).is_err());
        assert!(reader
            .admit(&json!({"key":"b".repeat(64),"phase":"intent"}), 4)
            .is_err());
        assert_eq!(writer.get(&key).unwrap(), Some(newer));
        drop(reader);
        assert_eq!(api.trees, 1);
        assert_eq!(api.blobs, 1);
    }
}
