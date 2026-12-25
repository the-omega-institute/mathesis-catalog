# Accepted-paper archives

The Catalog owns the archive producer for Mathesis publication submissions. It
uses the public accepted-paper archive projection and the existing private
production-state ledger. Catalog consumes the existing DOI and original receipt
for upstream-owned collected papers.

For new Outreach deliveries, the trusted operator can delegate registration
by providing a private `review.record.zenodo_consent` reference instead of
`paper.archive_doi`. Finish pending upstream deposits there and keep their
DOIs. Do not run a second deposit for an edition delegated to Catalog.
Only a live `outreach_archive` marker of `trureturing-outreach-zenodo-v1`
bound to the exact edition, authorization time and both file digests enables
registration. The configured Mathesis Zenodo account holds the deposit.
Creators follow the confirmed ordered delivery authors and affiliations.
There is no automatic community submission.

The initial published revision may have any positive version number. Each
successor needs fresh authorization and the exact previous published version,
its filed citation and the matching Mathesis-owned archive receipt. A foreign
or unverified lineage needs reconciliation before the next deposit. Never
create another concept for that work. Catalog publishes an exact `collected`
index entry and Mathesis verifies the files before returning the citation.
The operator should wait for that citation before delivering the next version.

### Community resolution notes

These rules apply to **new** Lean4Human first editions. Keep uncertain
authorship or consent in a private draft. Proof submission is independent.
Confirm the user's substantive research contribution, approval of this edition
and responsibility before listing them first. Identify who chose the problem,
developed the argument and verified the result from the actual work. Disclose
tool assistance separately, including automated selection if it occurred.
The first accepted Lean proof on this site does not establish priority.
Cite known earlier results and state precisely what this edition adds.
A request, login or ORCID alone cannot qualify an author. Joint authorship is the initial
proposal and requires substantive team work and independent approval for this
edition. An individual submission requires an explicit choice. Never switch
tracks when an approval or a citation is missing.

```text
author-approved paper + solver grant if delegated
  |-- individual -> author uploads from personal account -> verify version DOI and both files
  |-- joint      -> signed company approval on Catalog main -> verify exact edition
  +-- missing evidence -> stop before intake
verified edition -> Catalog index + immutable receipt -> Mathesis version 1
  |-- individual -> existing archive.doi only -> no company upload
  |-- joint + live permission -> human Organization handoff -> verify published citation
  +-- historical DOI -> read back the original facts only
```

Before public submission, confirm each person's substantive work, final review,
approval and responsibility. Record the actual uploader, rights holder,
publication and CC BY 4.0 permission separately from authorship. The submitter
must have rights and permission for the material supplied. Identify what Lean
and the other checks covered. Platform support implies no general endorsement.
Joint authors share academic responsibility and retain applicable statutory
duties. For disputes, preserve the exact edition, notify the authors and
uploader, investigate and seek a correction or withdrawal with the archive.
These are operating instructions, not legal terms.

#### Frozen submission

The participant prepares `paper/{paper.pdf,source.zip,paper.json}`
at a fixed commit on the writer's public fork. The production root is
`lean4human/<problem>`. The separately controlled staging route is below.
The ZIP contains only a regular UTF-8 `note.tex`. Both files are limited to
30 MiB each. Include Lean4Human, The Omega Institute, ChronoAI Pte. Ltd.,
CC BY 4.0, the actual writing Agent label and the writer's GitHub login in
the manuscript. Review the rendered PDF and author order. The receiver
checks literal TeX disclosures and file digests without executing TeX.
Keep private evidence and account settings out of the paper.

The fork owner opens a Catalog issue titled `[lean4human-paper] <problem>`
with first line `CC-BY-4.0 + Zenodo: <40-character commit>`. This routes
both tracks and confers no permission. Never open a real issue for a preview.
Use the existing `resolution-notes receive --event <local-event.json>` command
without `--apply` for read-only verification of a public package.

The manifest has exactly these fields.

- `problem`, `proof_sha`, `merge_sha`, `target_sha256` identify the verified
  first solution. Supply `title`, `abstract`, `agent`, `pdf_sha256` and
  `source_sha256` for the exact edition.
- `license` is `CC-BY-4.0`. Set `checked_proof`, `checked_render` and
  `authorize_publication` to true after review. `authorize_zenodo` is false for
  individual and true for joint, consistently across manifest, grant and receipt.
- `authors` is ordered. Each item has `name` and optionally `affiliation`
  and `orcid`. Omit absent fields. Verify each personal ORCID against the
  author and account before including it. Catalog checks format, check digit
  and uniqueness. A project, platform or company cannot be a personal author.
- `authorship` is a closed object. Its eight common fields are `track`,
  `platform` (`Lean4Human`), `project` (`The Omega Institute`), `company`
  (`ChronoAI Pte. Ltd.`), `contributions`, `ai_use`, `corresponding_author`
  and `authors_approved` (true). Provide a nonblank contribution per author
  in order (1–500 UTF-8 bytes each). Entry zero records the first author's
  actual research decisions and contributions, substantive review, approval
  of the final text and responsibility for corrections.
  The separate nonblank `ai_use` (1–1000 UTF-8 bytes) names the actual models,
  Skills, assisted steps and project software, methods and infrastructure.
  The contact index starts at zero and must select a person. Track-specific
  fields follow below.

For example, if documented, Alex Example identified a missing boundary case,
revised the induction argument, checked the scope of the result, approved
the final text and accepted responsibility for corrections. In `ai_use`,
describe the tool's actual part in selection, reasoning, Lean verification
and writing. Only attribute a step to a person or tool that performed it.

For another writer, the first solver's own verified public fork must provide
`lean4human-paper:paper/authorization.json` with exactly `problem`, `proof_sha`,
`authors`, `license`, `authorize_publication`, `authorize_zenodo` and
`allow_community_writer` (true). These existing fields express standing
permission. Recheck the grant for each submission, including after changes.
Do not infer a fresh signature over file digests from a standing grant.

#### Individual

List at least one person and no team author. The author checks for an earlier
deposit, confirms ownership of the personal Zenodo account and uploads the
approved original files from that account only when authorized. In a preview
with no `archive_doi`, Catalog returns `personal_upload_required` with a
handoff only. Actual intake requires `authorship.archive_doi`, a published
`10.5281/zenodo.<positive integer>` version DOI. Keep only personal creators.
Include Lean4Human as a contributor of type Other. Confirm version 1, title,
ordered creators, affiliations, ORCIDs, license and both file hashes against
public Zenodo metadata and bytes. Catalog also checks DataCite creator types.
Public metadata alone cannot prove the link between a Zenodo account and a
GitHub identity. The author and submitting Agent verify that link before
submission. Mathesis shows the same `archive.doi` and no `resolution_archive`.

#### Joint

Follow one or more people with exactly one final author named
`The Omega Institute`, affiliation `A project of ChronoAI Pte. Ltd., Singapore`,
without an ORCID. This project has no separate legal personality. List team
participants, actual research work and the responsible contact in the last
contribution. The company does not appear again as an author. Omit both
`archive_doi` and `company_approval` from the submission.

On Catalog `main`, `controls/lean4human-representatives.json` lists the numeric
GitHub IDs of separately authorized company representatives. It starts empty,
so real joint intake stays blocked. Repository access alone confers no company
authority. The representative makes a GitHub-verified signed commit with
their own author and committer identity, distinct from the writer. Preserve
that commit when integrating the file. The controlled public attestation
`controls/lean4human-approvals/<writer-commit>.json` contains exactly

- `company` (`ChronoAI Pte. Ltd.`), `approved` (true), `version` (1),
  `problem`, `commit` (writer's full SHA), `github_id` and `login` of the writer,
- `manifest_sha256` of the original `paper.json` bytes, binding the proof,
  disclosures, permissions, PDF and ZIP, plus the exact ordered `authors`,
- `participants` (public names listed in the team contribution) and
  `contact` (one of them). Keep private supporting documents elsewhere.

The receiver pins the Catalog main revision, checks the last change to
that path and compares its blob with the pinned current file. Only the approved
receipt gains `authorship.company_approval`, the 40-character lowercase
approval commit SHA. Changed submissions need their own approval.

#### Readback and recovery

Trusted intake publishes the receipt, files and SHA-256 index atomically by
fast-forward on `lean4human-notes`. A closed notification confirms storage.
Check the actual Mathesis list and `GET /api/v1/collected-papers/{id}?version=1`
for the same `authorship`, `authors`, `writing_credit` and files. Public GETs omit
private permission records and `authorize_zenodo`. Retry a transient failure
only on the original event. An existing first edition cannot be replaced.

For joint editions the live `lean4human-zenodo-v1` marker binds version 1,
authorization time and both digests. `archive-publications reconcile` produces
a `manual_upload_required` entry in its full report. The [offline example](joint-handoff.json)
is a review outline. No Legacy deposition call can represent the team safely.
An authorized company uploader checks for prior deposits, rechecks consent
and file hashes, and uses the Zenodo website's **Organization** choice for
the final creator. Stop if that choice is unavailable or the prior outcome is
unknown. Do not send the outline as an API request.

When an authorized manual upload has already completed and Mathesis does
not yet show the DOI, a Catalog maintainer records the published citation
under the work ID in `controls/lean4human-archives.json` on main. The value
contains `version` (1), `company_approval` and `doi`. Catalog verifies the
same edition and DataCite's Organizational type before adding a collected
index entry. Existing public citations take precedence. A historical marker
alone never starts or resumes a deposit. Preserve old metadata and uncertain
receipts. Only previously admitted publish intents can be settled by public
readback. No historical paper gains new authorship or permission.

#### One staging edition at a time, disabled by default

Catalog uses GitHub's actual fork `source.full_name` and positive numeric
`source.id` to identify the root. A writer and any granting solver must
have public forks of the same repository. A title, URL or manifest cannot
select a site. The two roots may have the same problem name.

| Root | Trusted problem API | SHA-256 input for the work ID |
| --- | --- | --- |
| `lean4human/<problem>` | `https://lean4human.org/api/v1/problems/<problem>` | The problem name only |
| `lean4human-staging/<problem>` | `https://just-for-staging.lean4human.org/api/v1/problems/<problem>` | The full staging root including the organization and slash |

Use `lean4human-` followed by the lowercase SHA-256 of the exact UTF-8
input without a newline. Production retains its existing name rules.
Staging accepts existing repository names up to 100 bytes in the form
`L4H-YYYYMMDD-HHMMSS-HEX-Phrase`. The date and time must be valid.
The suffix uses 4 to 16 uppercase hexadecimal digits in pairs. The phrase
uses nonempty ASCII alphanumeric segments joined by hyphens and includes
at least one letter.

The trusted `main` file `controls/lean4human-staging.json` defaults to `[]`.
For a separately authorized edition, use exactly one object in the array.
Changing the edition requires its own exact permit. Never append a second
entry or carry over a prior approval. No code change selects the next work.

| Field | Required value |
| --- | --- |
| `problem` | The verified staging root's problem name |
| `github_id`, `login` | The writer's numeric GitHub ID and login |
| `commit` | The writer's full fork snapshot SHA |
| `manifest_sha256` | SHA-256 of the unmodified `paper/paper.json` bytes |
| `staging` | Exactly three strings. `repository_id` is the canonical positive decimal root ID, `paper_commit` the release merge SHA and `tex_sha256` the raw TeX digest |

The permitted manifest binds `target_sha256`. Catalog compares it with
the registered target and the same site's `/solution-paper` release.
It checks the verified first solution for a conjecture or open question,
proof path, repository ID and URL, release tag, file paths and the three
digests against the original PDF, source ZIP and extracted TeX. A supplement
can have a different paper merge. Keep the first proof and first merge in
the original manifest.

Only Catalog adds `staging` to the receipt. Both tracks still require
their own publication and archive decisions. The solver's grant and a
joint edition's independently signed company approval remain separate.
Catalog checks both controls at the same main commit. Keep private
permissions out of public files. Test fixtures confer no permission.

The ordinary archive path checks both the listing and detail. It excludes
staging metadata and the staging marker, and independently matches a
resolution note's production problem URL, proof repository, revision and
recomputed work ID. Keep existing historical citations and approvals intact.

Once collected, check the one permitted work with
`scripts/catalog-control resolution-notes staging-readback`. It takes
no arguments and uses public GET requests only. The readback report records
two Catalog commits. These fields do not change the receipt.

- `notes_commit` is the single `lean4human-notes` snapshot for `index.json`,
  the indexed `paper.json`, `paper.pdf` and `source.zip`. An absent entry
  stops the check at the index. The two additional Catalog file reads run
  sequentially, each capped at the verified writer file length (up to 30 MiB).
  The reader compares the exact bytes across Catalog, the frozen writer
  submission and Mathesis version 1 and verifies the site's release digests.
- `controls_commit` is the `main` snapshot for the permit, any required
  company approval checks and the manual citation lookup when needed. The
  reader checks both branch heads and the Mathesis detail again before
  returning. An empty or invalid permit stops the reader before the index.

Missing evidence, changed controls or a mismatch stops readback. Never use
a live intake notification as a test.

- Individual editions require the same published personal DOI and no
  `resolution_archive`. They can only return verified archive evidence.
- Joint editions require `lean4human-staging-zenodo-v1` bound to the exact
  version, timestamp and file hashes. The production marker is refused.
  An existing citation is verified against the public records. Otherwise
  `manual_upload_required` provides the Organization handoff above.
  Recheck prior and pending deposits, uploader authority and the exact
  edition before any separately authorized manual upload.

This command cannot publish, create a draft, change a ledger or attach a
DOI. The output alone never grants permission to upload.

Independent preprints use the separate `archive-preprints` entry and explicit
`mathesis.preprint-archive-input.v1` consent contract described in
[research-preprints.md](research-preprints.md). They share this producer's Zenodo
transport, mutation/recovery engine and private ledger, but have separate kinds,
keys and public citation index. The accepted `WP-...` eligibility, consent marker,
PDF/source verification and original archive identities below remain required.

Run the native producer before allocating a new DOI-and-title repository:

```sh
scripts/catalog-control archive-publications reconcile \
  --output /absolute/run/accepted-archives.json

scripts/catalog-control archive-publications reconcile \
  --output /absolute/run/accepted-archives.json --apply
```

Without `--apply`, this reads public records and plans. With `--apply` but no
`MATHESIS_ZENODO_ACCESS_TOKEN`, missing archives report `configuration_required`;
neither Zenodo mutations nor production-state intents occur. An already published
exact DOI can still be verified without the publication credential. A configured
applying caller additionally needs the existing Core **state** GitHub capability
for `mathesis-production-state`. Never pass this token to Core, a paper repository,
a model, a renderer or a public workflow output. Do not put a token in CLI options
or URLs. The Zenodo token needs `deposit:write` and `deposit:actions`.

The hourly/manual publisher maps the dedicated repository secret
`MATHESIS_ZENODO_ACCESS_TOKEN`, falling back to the historical `ZENODO_TOKEN`
secret, into the archive steps. A secret private to the Outreach repository
is unavailable here. With `apply=true` and `configured=false`, configure the
secret in Catalog even when the workflow completed successfully. Ordinary
staging and publication never receive it. The
repository variable `MATHESIS_ACCEPTED_ARCHIVES=enabled` is an additional
activation gate. Keep it disabled until Core's additive canonical
`source.archive` reader is deployed (Core PR #212, compatibility change
`7009c795`). Older ZIP archives remain supported. A raw `.tex`, `.tar.gz` or PDF
upload retains its original bytes under `source.archive`; it is never renamed to
pretend it is a ZIP.

Each archive operation binds the accepted `WP-<year>-NNNN` record, current public
publication version, original PDF/source SHA-256 and byte lengths. It requires the
exact `public-archive-2026-11-12` receipt, its consent time and CC BY 4.0; a licence
alone grants no archive authority. Title, abstract, author names, affiliations and
ORCID values come from the confirmed public record. The producer does not invent
an institution or reconstruct metadata from a model. It checks those fields and
the current version/consent again before publication.

The deposited files are `paper.pdf`, `source.archive` and a small
`mathesis-archive.json` source/consent manifest. The PDF and source are the exact
downloaded bytes. Zenodo metadata additionally carries a stable archive-operation
keyword, a work keyword and the Mathesis paper URL. These identify the original
deposition during recovery; they grant no mathematical verification or credit.

The private ledger saves the request digest and intent **before** each registry
mutation. Bounded response status/digest/size receipts survive retries; rejected
attempts retain their earlier receipts. An interrupted create or publish is
`uncertain`. A later run reads the original draft, keyword search, publication
state and public exact-version record. An empty recovery search does not establish
that creation failed, and never authorizes another create. A definite
validation/auth/rate rejection may retry the same request; draft metadata and
bucket PUTs may recover idempotently with exact-byte readback.

For a new version, a saved intent and inherited parent keywords are insufficient
to claim a draft after a lost response: an unrelated manual draft can look the
same. The exact acknowledged draft ID and mutation receipt are saved together.
Without that identity or the exact new source marker, recovery remains uncertain
and does not replace metadata/files. A pending or uncertain publication also
permits reads only; asynchronous acceptance never races fresh draft writes.

A subsequent manuscript version uses `newversion` on the latest completed
Mathesis-owned archive operation. It keeps that original concept DOI. An unknown
concept, an unfinished earlier operation, changed bytes under the same version,
foreign draft, duplicate deposition or changed consent requires reconciliation.
The producer does not silently create another concept to bypass a problem.
Reusing a legacy exact DOI records a reference-only checkpoint. It grants no
provider ownership; a later edition waits for adoption of the original lineage
instead of creating a second concept simply because no producer intent existed.

Public readback mirrors Core's unique PDF/source file selection and exact size
and SHA checks, in addition to the existing metadata verifier. Producer-created
records must contain exactly the two frozen files and matching source manifest.
The requested record ID, exact/concept DOI, `submitted` and `done` fields must
agree. A source becoming private or superseded prevents fresh registry writes,
while an already published original intent may still settle through read-only
verification of its immutable saved source and receipt.

The output contains per-record states and an ordinary `mathesis.archive-index.v1`
under `archive_index`. Only independently read-back exact public versions enter
that index. Publishing this index through the existing Catalog route lets the
Core archive adapter validate and store the DOI using its established checks;
the Core never needs a Zenodo write credential.

`archive::naming_evidence` joins a completed producer receipt to the frozen SDK
paper and repeats the existing Zenodo metadata/file verifier. A caller may use
that verified evidence for `doi-title-v1` before DataCite indexing catches up.
`archive::merge_index` preserves existing exact-version DOI entries and rejects
replacements. Callers must first revalidate produced entries against the current
frozen projection; a report's status flag is not an admission authority. A
missing collected DOI should defer that repository alone and remain explicit in
the factory report.

`publish prepare --archive-report /absolute/run/accepted-archives.json` consumes
the result before repository naming, then revalidates each produced index row
against the final snapshot and current source/consent. Previously published index
entries are preserved and cannot be replaced. Missing or unconfigured new author
archives and missing upstream-owned collected DOIs appear in
`factory.json.deferred_repositories`; other papers keep publishing. Applying a
saved stage repeats the live checks before repository bootstrap and the Catalog
index commit. A stale source requires a fresh stage.

The native command writes the complete report at `--output` and a whitelisted
`.summary.json` sibling, and prints that summary. It states the actual `apply`
and credential-`configured` booleans and each record's outcome without arbitrary
error text or provider data. A successful stage alone establishes neither token
configuration nor archive publication. The existing `paper-factory-receipts`
artifact retains these pre-stage files and both the original and revalidated
stage reports/summaries even when later publication fails. `factory.json` is the
public repository inventory; credential state remains in operational receipts.
`configured` reports that this process received a credential; registry permission
and publication success are established separately by the recorded outcomes.

No live Zenodo write is exercised by the unit tests. They cover successful exact
publication, unchanged reruns, lost create/publish recovery, invisible uncertain
creation, definite rejection retry, idempotent file recovery, new-version concept
continuity, source/consent changes, absent credentials and real Git-ledger fencing.
Production enablement additionally needs the dedicated credential and actual
published-record/index/API readback.
