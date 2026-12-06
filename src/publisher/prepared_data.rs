//! Publish the existing source-bound proposition projection without changing
//! manuscript repositories, repository policy, or downstream proof workflows.
use super::*;
use crate::paper_pipeline::whole::publication as prepared;

pub(super) fn project(
    api: &mut dyn Api,
    source: &Path,
    output: &Path,
    plan: &Value,
    production: &Value,
    source_reader: &Http,
    receipts: &mut Value,
) -> Result<BTreeMap<String, Vec<u8>>> {
    let works = read(&output.join("catalog/works.json"))?;
    let (works, eligible) = select_works(&plan["config"], &plan["allow_list"], &works["works"])?;
    let public_works = eligible
        .into_iter()
        .filter_map(|key| works.get(&key).cloned().map(|work| (key, work)))
        .filter(|(_, work)| work["source"].is_object())
        .collect();
    let mut ledger = crate::github::Ledger::new(api, s(&production["state_repository"]))?;
    receipts["prepared_statement_checks_revision"] = json!(ledger.pin_prepared_checks()?);
    let mut files = prepared::project_with(
        &mut ledger,
        &public_works,
        &plan["mapping"],
        source_reader,
        production["whole_paper"]["template_projection"] == true,
        &prepared::bank::load(source)?,
        production["whole_paper"]["prepared_feed_max_bytes"]
            .as_u64()
            .map_or(8 * 1024 * 1024, |b| b as usize),
    )?;
    crate::paper_targets::prepared_lifecycle::filter(
        &mut files,
        &output.join("catalog").join(crate::paper_targets::FEED),
        source_reader,
    )?;
    Ok(files)
}

fn sync_projection(
    api: &mut dyn Api,
    files: &BTreeMap<String, Vec<u8>>,
    mut states: BTreeMap<&str, State>,
    receipts: &mut Value,
) -> Result<()> {
    ensure(
        files.contains_key(prepared::FEED) && files.keys().all(|path| prepared::managed(path)),
        "prepared publication contains missing or unmanaged data",
    )?;
    ensure(
        states.keys().copied().collect::<BTreeSet<_>>()
            == BTreeSet::from(["catalog", "mathesis-papers.github.io"]),
        "prepared publication destinations differ",
    )?;
    for repo in ["mathesis-papers.github.io", "catalog"] {
        // Permit only unrelated descendant code changes after the initial
        // preflight. Generated data and publication controls remain fenced.
        let state = if repo == "catalog" {
            Some(catalog_state::refresh(api, states.remove(repo))?)
        } else {
            states.remove(repo)
        };
        receipts[repo] = api.sync(
            repo,
            files,
            &prepared::managed,
            "Refresh source-bound Mathesis proposition data",
            state,
            &BTreeMap::new(),
        )?;
    }
    Ok(())
}

pub fn apply(api: &mut dyn Api, source: &Path, stage: &Path, receipts: &mut Value) -> Result<()> {
    let plan = checked_stage_plan(source, stage)?;
    ensure(
        arr(&plan["new_works"]).is_empty() && plan["mapping"] == plan["original_mapping"],
        "publish new manuscript repositories through the ordinary publisher first",
    )?;
    let production = read(&source.join("production.json"))?;
    ensure(
        production["whole_paper"]["prepared_publication"] == true,
        "prepared data publication is disabled",
    )?;
    let source_reader = Http::new()?.paper_source_reader()?;
    let output = stage.join("output");
    let archives = stage.join("archive-publications.json");
    if archives.is_file() {
        crate::archive::guard_report(&output, &read(&archives)?, None, &source_reader)?;
    }
    let mut states = BTreeMap::new();
    for repo in ["catalog", "mathesis-papers.github.io"] {
        states.insert(repo, api.state(repo)?);
    }
    for name in [
        "repositories.json",
        "publish.json",
        "publisher.json",
        "production.json",
    ] {
        let entry = states["catalog"].entries.get(name).ok_or_else(|| {
            Error::Conflict(format!("remote publication control missing: {name}"))
        })?;
        let remote: Value = serde_json::from_slice(&api.blob("catalog", entry)?)?;
        ensure(
            remote == read(&source.join(name))?,
            "remote controls changed since checkout",
        )?;
    }
    let projection = project(
        api,
        source,
        &output,
        &plan,
        &production,
        &source_reader,
        receipts,
    )?;
    sync_projection(api, &projection, states, receipts)?;
    let digests: BTreeMap<_, _> = projection
        .into_iter()
        .map(|(name, bytes)| (name, sha(&bytes)))
        .collect();
    write(
        &stage.join("applied-prepared-targets.json"),
        &json!(digests),
    )?;
    receipts["scope"] = json!("prepared_data");
    receipts["prepared_files"] = json!(digests.len());
    receipts["prepared_index_sha256"] = json!(digests[prepared::FEED]);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Destinations(Vec<String>);
    fn state() -> State {
        State {
            branch: "main".into(),
            parent: "a".repeat(40),
            tree: "b".repeat(40),
            entries: BTreeMap::new(),
        }
    }
    impl Api for Destinations {
        fn call(&mut self, _: &str, _: &str, _: Option<&Value>, _: bool) -> Result<Option<Value>> {
            panic!("data publication must not configure repositories or downstream tasks")
        }
        fn state(&mut self, name: &str) -> Result<State> {
            assert_eq!(name, "catalog");
            Ok(state())
        }
        fn sync(
            &mut self,
            repo: &str,
            files: &BTreeMap<String, Vec<u8>>,
            managed: &dyn Fn(&str) -> bool,
            _: &str,
            saved: Option<State>,
            modes: &BTreeMap<String, String>,
        ) -> Result<Value> {
            assert!(saved.is_some());
            assert!(modes.is_empty());
            assert!(files.keys().all(|path| managed(path)));
            for untouched in [
                "CNAME",
                "index.html",
                "works.json",
                "production.json",
                "paper-targets-index.json",
                "src/main.rs",
                "prepared-paper-targets/unknown.json",
            ] {
                assert!(!managed(untouched), "must preserve {untouched}");
            }
            self.0.push(repo.into());
            Ok(json!({"after":"c".repeat(40)}))
        }
    }
    fn destinations() -> BTreeMap<&'static str, State> {
        BTreeMap::from([("catalog", state()), ("mathesis-papers.github.io", state())])
    }
    #[test]
    fn data_publication_only_updates_both_prepared_destinations() {
        let mut api = Destinations::default();
        let files = BTreeMap::from([
            (prepared::FEED.into(), b"{}".to_vec()),
            (
                format!("prepared-paper-targets/{}.json", "a".repeat(64)),
                b"{}".to_vec(),
            ),
        ]);
        let mut receipts = json!({});
        sync_projection(&mut api, &files, destinations(), &mut receipts).unwrap();
        assert_eq!(api.0, ["mathesis-papers.github.io", "catalog"]);
        assert_eq!(receipts.as_object().unwrap().len(), 2);
    }
    #[test]
    fn foreign_files_missing_index_or_extra_destinations_refuse_all_writes() {
        let mut api = Destinations::default();
        let mut files = BTreeMap::from([(prepared::FEED.into(), b"{}".to_vec())]);
        files.insert("works.json".into(), b"{}".to_vec());
        assert!(sync_projection(&mut api, &files, destinations(), &mut json!({})).is_err());
        files.remove("works.json");
        let mut extra = destinations();
        extra.insert("formalization", state());
        assert!(sync_projection(&mut api, &files, extra, &mut json!({})).is_err());
        files.clear();
        assert!(sync_projection(&mut api, &files, destinations(), &mut json!({})).is_err());
        assert!(api.0.is_empty());
    }
    #[test]
    fn changed_stage_or_controls_refuse_before_provider_access() {
        let source = tempfile::tempdir().unwrap();
        let stage = tempfile::tempdir().unwrap();
        for name in ["repositories.json", "publish.json", "publisher.json"] {
            write(&source.path().join(name), &json!({})).unwrap();
        }
        write(
            &stage.path().join("plan.json"),
            &json!({
                "original_mapping":{}, "allow_list":{}, "config":{}, "new_works":[], "mapping":{}
            }),
        )
        .unwrap();
        write(
            &stage.path().join("seal.json"),
            &seal_files(stage.path()).unwrap(),
        )
        .unwrap();
        write(&source.path().join("publish.json"), &json!(["changed"])).unwrap();
        assert!(apply(
            &mut Destinations::default(),
            source.path(),
            stage.path(),
            &mut json!({})
        )
        .is_err());
        write(&source.path().join("publish.json"), &json!({})).unwrap();
        write(&stage.path().join("unexpected.json"), &json!({})).unwrap();
        assert!(apply(
            &mut Destinations::default(),
            source.path(),
            stage.path(),
            &mut json!({})
        )
        .is_err());
    }
}
