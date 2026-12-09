use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};

fn fixture() -> (Value, PreparationInput, Vec<u8>) {
    let f: Value = serde_json::from_str(include_str!(
        "../../tests/fixtures/preprint-preparation-input.json"
    ))
    .unwrap();
    (
        f["release"].clone(),
        serde_json::from_value(f["input"].clone()).unwrap(),
        STANDARD.decode(s(&f["archive_base64"])).unwrap(),
    )
}
fn resign(input: &mut PreparationInput) {
    input.selection.package_sha256 = digest(&input.package());
}
struct Public(BTreeMap<String, Vec<u8>>);
impl Fetch for Public {
    fn fetch(&self, url: &str, _: usize) -> Result<Vec<u8>> {
        self.0
            .get(url)
            .cloned()
            .ok_or_else(|| Error::Dependency("fixture route missing".into()))
    }
}
#[test]
fn exact_public_preprint_uses_the_same_source_first_plan_and_retains_origin() {
    let (release, input, bytes) = fixture();
    let work = work(&release, &input).unwrap();
    let package = package(&work, &bytes).unwrap();
    assert_eq!(package.members.len(), 2);
    let prior = crate::whole_paper::tests::source_first_fixture_in("mathesis-papers/fixture");
    let mut context = prior.source_preparation.unwrap();
    let repository = format!("mathesis-papers/paper-{}", input.release.paper);
    context.work = work.clone();
    context.current_repository = repository.clone();
    context.archive_format = "zip".into();
    let revision = "b".repeat(40);
    context.archive_members = package
        .members
        .iter()
        .map(|(p, b)| {
            (
                p.clone(),
                crate::whole_paper::Member {
                    revision: revision.clone(),
                    path: format!("preprints/v1/manuscript/{p}"),
                    sha256: sha(b),
                },
            )
        })
        .collect();
    context.member_kinds = package
        .members
        .keys()
        .map(|p| (p.clone(), crate::whole_paper::member_kind(p).into()))
        .collect();
    let sources = context
        .archive_members
        .iter()
        .map(|(p, m)| (m.path.clone(), package.members[p].clone()))
        .collect();
    let selection = crate::whole_paper::Input {
        schema: crate::whole_paper::INPUT_SCHEMA.into(),
        repository,
        branch: "main".into(),
        base_revision: revision,
        members: context.archive_members.values().cloned().collect(),
        authors: vec!["Wenlin Zhang".into(), "Haobo Ma".into()],
        prior_credit: serde_json::to_string(&work["preprint"]).unwrap(),
    };
    let plan = crate::whole_paper::source_first_plan(
        &selection,
        &sources,
        &BTreeMap::new(),
        context,
        &crate::paper_pipeline::resources(),
    )
    .unwrap();
    crate::whole_paper::validate_plan(&plan).unwrap();
    let run = crate::paper_pipeline::whole::start(plan).unwrap();
    assert_eq!(run["proof_credit"], false);
    let identity = crate::paper_pipeline::reconcile::source_identity(&work).unwrap();
    assert_eq!(
        identity["preprint"],
        serde_json::to_value(input.release).unwrap()
    );
    assert!(!identity["preparation_sha256"].is_null());
}
#[test]
fn author_selection_is_separate_from_doi_and_refuses_unauthorized_or_changed_context() {
    let (release, input, bytes) = fixture();
    assert!(release["doi"].is_null());
    for mutation in 0..9 {
        let mut r = release.clone();
        let mut i = input.clone();
        match mutation {
            0 => i.kind = "note".into(),
            1 => i.selection.marker = crate::archive::preprints::CONSENT.into(),
            2 => r["resources"][0]["rights"] = json!("reference"),
            3 => i.media[0].version += 1,
            4 => i.source.url = "/api/v1/research/private/file".into(),
            5 => i.release.version += 1,
            6 => i.context.clear(),
            7 => r["authors"] = json!(["Substituted Author"]),
            _ => r["license"] = json!("private"),
        }
        resign(&mut i);
        assert!(
            work(&r, &i).and_then(|w| package(&w, &bytes)).is_err(),
            "mutation {mutation}"
        );
    }
    let mut bytes = bytes;
    bytes[50] ^= 1;
    assert!(package(&work(&release, &input).unwrap(), &bytes).is_err());
    let mut json = serde_json::to_value(input).unwrap();
    json["private_project"] = json!("not allowed");
    assert!(serde_json::from_value::<PreparationInput>(json).is_err());
    let (release, input, _) = fixture();
    let mut private = work(&release, &input).unwrap();
    private["private_project"] = json!("must never enter a source prompt");
    assert!(binding(&private).is_err());
}
#[test]
fn live_source_rechecks_each_selected_file_and_selection_and_does_not_search_private_apis() {
    let (release, input, bytes) = fixture();
    let work = work(&release, &input).unwrap();
    let base = format!("{APP}/api/v1/preprints/{}", input.release.id);
    let package = package(&work, &bytes).unwrap();
    let mut public = Public(BTreeMap::from([
        (base.clone(), serde_json::to_vec(&release).unwrap()),
        (
            format!("{base}/preparation"),
            serde_json::to_vec(&PreparationState {
                schema: STATE_SCHEMA.into(),
                input: input.clone(),
                eligible: true,
            })
            .unwrap(),
        ),
        (format!("{APP}{}", input.source.url), bytes),
        (
            format!("{APP}{}", input.manuscript.url),
            package.members["source.md"].clone(),
        ),
        (
            format!("{APP}{}", input.media[0].file.url),
            package.members[&format!("media/{}-1", input.media[0].resource)].clone(),
        ),
    ]));
    assert!(current(&work, &public).unwrap());
    public.0.insert(
        format!("{base}/preparation"),
        serde_json::to_vec(&PreparationState {
            schema: STATE_SCHEMA.into(),
            input: input.clone(),
            eligible: false,
        })
        .unwrap(),
    );
    assert!(!current(&work, &public).unwrap());
    public.0.insert(
        format!("{base}/preparation"),
        serde_json::to_vec(&PreparationState {
            schema: STATE_SCHEMA.into(),
            input: input.clone(),
            eligible: true,
        })
        .unwrap(),
    );
    public.0.insert(
        format!("{APP}{}", input.media[0].file.url),
        b"changed".to_vec(),
    );
    assert!(!current(&work, &public).unwrap());
    public.0.remove(&format!("{base}/preparation"));
    assert!(current(&work, &public).is_err());
}
#[test]
fn short_notes_and_overlapping_context_do_not_enter_preparation_even_with_selection() {
    let (release, mut input, _) = fixture();
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    use std::io::Write;
    let text = b"One line proposing a new question without an argument.";
    zip.start_file("source.md", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(text).unwrap();
    input.media.clear();
    let mut release = release;
    release["resources"] = json!([]);
    input.manuscript.sha256 = sha(text);
    input.manuscript.bytes = text.len() as u64;
    let bytes = zip.finish().unwrap().into_inner();
    input.source.sha256 = sha(&bytes);
    input.source.bytes = bytes.len() as u64;
    release["digest"] = json!(digest(&crate::archive::preprints::release_manifest(
        &release
    )));
    input.release.sha256 = s(&release["digest"]).into();
    input.selection.release_sha256 = input.release.sha256.clone();
    resign(&mut input);
    assert!(package(&work(&release, &input).unwrap(), &bytes).is_err());
    let (release, mut input, bytes) = fixture();
    let anchor = input.context["argument"].clone();
    input.context.insert("question".into(), anchor);
    resign(&mut input);
    assert!(package(&work(&release, &input).unwrap(), &bytes).is_err());
}

#[test]
fn discovery_reuses_the_sealed_publication_stage_and_new_releases_keep_one_repository() {
    use crate::paper_pipeline::reconcile::Sources;
    let (release, input, bytes) = fixture();
    let row = work(&release, &input).unwrap();
    let stage = tempfile::tempdir().unwrap();
    let repository = format!("paper-{}", input.release.paper);
    let dir = stage
        .path()
        .join("preprints")
        .join(&repository)
        .join("preprints/v1");
    std::fs::create_dir_all(&dir).unwrap();
    write(&dir.join("preparation.json"), &row["preprint"]).unwrap();
    write(&dir.join("manifest.json"),&json!({"manifest":crate::archive::preprints::release_manifest(&release),"sha256":input.release.sha256})).unwrap();
    std::fs::write(dir.join("source.archive"), &bytes).unwrap();
    for (path, bytes) in package(&row, &bytes).unwrap().members {
        let path = dir.join("manuscript").join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }
    write(&stage.path().join("preprints/index.json"),&json!({"schema":"mathesis.preprint-repositories.v1","repositories":[{"paper":input.release.paper,"repository":repository,"releases":[{"id":input.release.id,"version":1,"sha256":input.release.sha256}]}]})).unwrap();
    write(
        &stage.path().join("plan.json"),
        &json!({"config":{"preprint_publication":true},"allow_list":[],"mapping":{}}),
    )
    .unwrap();
    write(
        &stage.path().join("output/catalog/works.json"),
        &json!({"works":[]}),
    )
    .unwrap();
    write(
        &stage.path().join("seal.json"),
        &crate::publisher::seal_files(stage.path()).unwrap(),
    )
    .unwrap();
    let mut sources = crate::paper_targets::whole_source::PublishedSources::new(
        stage.path(),
        json!({}),
        crate::github::Http::new().unwrap(),
    )
    .unwrap()
    .prepare_sources();
    let candidates = sources.candidates().unwrap();
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0]["preprint"], row["preprint"]);
    let mut next_release = release.clone();
    let mut next_input = input.clone();
    next_release["id"] = json!("44444444-4444-4444-8444-444444444444");
    next_release["version"] = json!(2);
    next_release["digest"] = json!(digest(&crate::archive::preprints::release_manifest(
        &next_release
    )));
    next_input.release.id = s(&next_release["id"]).into();
    next_input.release.version = 2;
    next_input.release.sha256 = s(&next_release["digest"]).into();
    next_input.selection.release_sha256 = next_input.release.sha256.clone();
    next_input.source.url = next_input
        .source
        .url
        .replace(&input.release.id, &next_input.release.id);
    next_input.manuscript.url = next_input
        .manuscript
        .url
        .replace(&input.release.id, &next_input.release.id);
    for media in &mut next_input.media {
        media.file.url = media
            .file
            .url
            .replace(&input.release.id, &next_input.release.id);
    }
    resign(&mut next_input);
    let next = work(&next_release, &next_input).unwrap();
    assert_eq!(next["repository_url"], row["repository_url"]);
    assert_ne!(next["work"], row["work"]);
    let original = json!({"published_source":crate::paper_pipeline::reconcile::source_identity(&row).unwrap()});
    assert!(sources.same_source(&candidates[0], &original).unwrap());
    assert!(!sources.same_source(&next, &original).unwrap());
    std::fs::write(dir.join("source.archive"), b"stale source").unwrap();
    assert!(sources.candidates().is_err());
}

#[test]
fn a_signed_package_cannot_smuggle_unselected_members() {
    let (release, mut input, bytes) = fixture();
    let row = work(&release, &input).unwrap();
    let old = package(&row, &bytes).unwrap();
    use std::io::Write;
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (path, bytes) in old.members {
        zip.start_file(path, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&bytes).unwrap();
    }
    zip.start_file("private-note.md", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(b"unselected private material").unwrap();
    let bytes = zip.finish().unwrap().into_inner();
    input.source.bytes = bytes.len() as u64;
    input.source.sha256 = sha(&bytes);
    resign(&mut input);
    assert!(package(&work(&release, &input).unwrap(), &bytes).is_err());
}
