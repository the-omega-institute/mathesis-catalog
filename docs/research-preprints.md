# Independent preprints and author repository access

The existing publisher can opt into `preprint_publication: true`. It uses the
catalog SDK at `publisher.json`'s exact `mathesis_commit`, stages every anonymous
public preprint release and verifies its canonical manifest and selected media.
Preprints are author releases. Their separate permanent archive path below can
register an exact version DOI after explicit consent. Release publication and
archiving establish neither acceptance nor proof verification. Private
project/member/provider endpoints are not publisher inputs.

The admitted Core/SDK source is
[`766fcbd2202f6e90c293e60238fffcee10d1747e`](https://github.com/the-omega-institute/mathesis/commit/766fcbd2202f6e90c293e60238fffcee10d1747e),
pinned in `publisher.json`. It combines the private workspace/runtime with the
author-selected archive, genuine source-package and external-result contracts.
This is a remotely preserved source pin, not deployment evidence. Deploy the
compatible Mathesis API/worker and verify it before activating these paths.
The Core PR is [mathesis#261](https://github.com/the-omega-institute/mathesis/pull/261).
The later compatible Core source is
`c4e69742e976b7f4ae71d2a73d605660ea06233f`. Its internal runtime/authentication
and capture repairs leave the public source/preprint/target/result contracts
unchanged; the Catalog SDK, proof-harness and projection source trees are
identical to the immutable publisher pin. That pin remains the producer contract.
The existing GitHub App must have sufficient repository administration/member
permissions for the selected public paper repos. No extra publisher credential
is stored by Core. This PR does not dispatch publication or grant real accounts.

Versions share `mathesis-papers/paper-<project-uuid>`. The publisher owns only
`PREPRINTS.md`, `preprints/` and `.mathesis/preprints.json`; unrelated drafts remain.
It rechecks public releases and permission plans, preserves previous version
identities, uses Git CAS and disables force-push/deletion on a new default branch.
Existing branch protections remain authoritative and are not weakened.

For original accepted papers, the existing record/repository mapping remains the
allocator. Core's public GitHub-only plan names the record and verified numeric
GitHub identities. The publisher checks the repository's original `paper.json`
binding; this permission path neither creates another repo nor reads private
manuscript/review content. An empty plan with no prior grants needs no GitHub work.

Owners select verified identities in Mathesis. GitHub logins are resolved again
from numeric IDs before granting/revoking. Pending invitations are reported as
pending, never as applied write; repeat runs do not reinvite. Revocation cancels
pending invitations and removes direct write only for Core's append-only authorized
history. Editable Git manifests cannot nominate arbitrary users for revocation.
Organization-inherited authority may require organization-owner action; it is not
reported as revoked. Public read/fork/proposals confer no additional authority.

The generated preprint pages, catalog index and exact-version materials links
join the existing output hash inventory. The API advertises repository links only
after the actual published materials index has been consumed. GitHub draft edits
do not silently mutate Core's immutable releases or accepted-paper/proof status.

Validation includes stage/mapping boundary tests, live-plan drift before GitHub
work, numeric identity resolution, pending invitation readback/retry and revocation.
The historical workflow-policy fixture uses captured historical installed bytes
when testing its old checker pin, so a newly admitted SDK cannot relabel new
workflow bytes as historical evidence.

The native `archive-preprints reconcile --output /absolute/run/preprint-archives.json`
producer plans without writes. `--apply` uses the existing Zenodo `Registry` and
private Git `Checkpoints`, with the same step-local `MATHESIS_ZENODO_ACCESS_TOKEN`
and state-only Core App profile as accepted archiving. No Core/model credential
store is added. The workflow's independent repository variable
`MATHESIS_PREPRINT_ARCHIVES=enabled` activates this producer; leave it unset until
the pinned compatible Core is online and exact human author consent and registry
credentials are present. This checkout advances the source pin without activating
archiving, sending or deployment.

The exact input wire contract is the public Rust `archive::preprints::ArchiveInput`
and its nested `ReleasePin`, `FileDescriptor`, `MediaDescriptor`, `ArchiveConsent`
types in `src/archive/preprints.rs`. The executable fixture
`tests/fixtures/preprint-archive-input.json` contains `release`, `input`, and the
actual manuscript/media text, including verified digest values. Required routes:

| Core route | Required behavior |
| --- | --- |
| `GET /api/v1/preprints?limit=100&before=...` | Existing public release listing, bounded items and advancing `next_before`; all editions remain addressable. |
| `GET /api/v1/preprints/{id}` | Existing immutable release. The original `mathesis.preprint.v1` manifest/digest, author order, contributor/resource identities and `source_revision` remain unchanged. |
| `GET /api/v1/preprints/{id}/archive` | New anonymous descriptor, JSON `null` or 404 when absent/ineligible. No private parent/project/member/provider metadata. |
| `GET /api/v1/preprints/{id}/source.md` | Existing exact UTF-8 manuscript bytes; deterministic generation must remain stable for this release. |
| `GET /api/v1/preprints/{id}/resources/{resource}/{version}/file` | Existing selected immutable media, with exact public-release hash and size. |

The descriptor has `schema: "mathesis.preprint-archive-input.v1"`,
`kind: "manuscript"`, `release: {id,paper,version,sha256}`,
`manuscript: {url,sha256,bytes,license}`, `media` as an array of
`{resource,version,file:{url,sha256,bytes,license}}`, and
`consent: {marker,time,release_sha256,package_sha256}`. Optional `doi` and
`concept_doi` default to null and may later contain independently verified
citations. Unknown input fields are rejected. UUIDs use canonical lowercase
hyphenation. SHA-256 values are lowercase hexadecimal; times are RFC 3339.

The pinned Core provides an owner-cookie confirmation action through its existing
Layer2 release/ACL and Mongo durability interfaces. The action binds the exact archive
package, author order and licenses, requires a self-contained manuscript,
and saves the immutable descriptor/consent before exposing it. A public release,
repository grant, processing consent or `rights_confirmed_at` does not grant
permanent archive authority. The exact marker is
`preprint-permanent-archive-2026-12-09`; consent time must be at or after release
publication. `release_sha256` is the original release digest.
`package_sha256` hashes exactly
`{schema,kind,release,manuscript,media}` using Core's existing canonical research
JSON digest (sorted object keys, compact serde JSON, preserved array order).
Neither consent nor DOI fields enter that digest. Repeating confirmation must
reuse the same descriptor; a changed package needs a new public release, and
withdrawal prevents fresh mutations while original published intents can settle
by readback.

The first supported archive format is a UTF-8 `source.md` manuscript plus all
selected public media, `release.json` (canonical pretty JSON with newline of the
original manifest), and `mathesis-archive.json` (package, original manifest,
consent, exact file identities and registry metadata digest). It preserves source
and contributor facts and invents no affiliation. Manuscript and media must each
be nonempty and fit the 64 MiB total quota; selected media must match their
original resource/version/hash/length. The initial implementation supports
`CC-BY-4.0` and `CC0-1.0` with the same license for every file. Core must confirm
that owned/permitted resource rights cover that license and permanent deposit.
Reference-only resources, notes, mixed/unsupported licenses, unselected media,
changed routes or hashes, and missing consent are ineligible. Supporting other
licenses or PDF/source formats requires an explicit versioned extension.

Before each registry mutation the private ledger retains the original request
and digest. Known rejection retains its receipt and may retry that request;
unknown transport/5xx outcomes recover original provider identities. Invisible
create results cannot allocate a replacement concept. A new edition uses the
latest verified producer-owned parent; a public citation without its original
mutation receipt is reference-only and cannot create another lineage. An
unacknowledged inherited/manual new-version draft remains uncertain. Pending
publish permits reads only. Every public file and its manifest must pass exact
hash/length readback before a DOI is exported.

`publish prepare --preprint-archive-report FILE` independently revalidates the
candidate reports, joins them to the staged release and emits Catalog-owned
`preprint-archive-index.json`. Apply repeats validation before public writes. Its
wire schema is `mathesis.preprint-archive-index.v1`, with `entries` containing
`{kind:"preprint",id,paper,version,release_sha256,package_sha256,doi,concept_doi}`.
Existing exact citation rows survive disabled/missing producer reports and cannot
be replaced. Every project retains its original concept; releases retain their
original shared `paper-<project-uuid>` repository, whose frozen files cannot be
rewritten. This feature writes no per-commit DOI or GitHub release.

The pinned Core consumes this public index through the separately configured
HTTPS `WISHPOOL_PREPRINT_ARCHIVE_INDEX_URL`, using its existing archive
worker/transport. This remains separate from
`WISHPOOL_ARCHIVE_INDEX_URL` and its accepted/collected schema. Before attaching a
sidecar, Core must rejoin release ID/paper/version/digest, package/consent and
independently verify Zenodo's exact requested record ID, publication state,
metadata, concept and every file including `release.json` and
`mathesis-archive.json`. Persist the citation separately from the frozen release;
do not recompute its digest. Return the verified `doi`/`concept_doi` in the public
archive descriptor and UI; absent/configuration-required/uncertain remains
pending. Reject changed exact citation rows or competing concept lineages.

Catalog now reuses the merged #224 native sender. `preprint_source` adds an
adapter to `PublishedSources`, the ordinary source-first whole-paper preparation,
independent target audit, statement elaboration, owner staging/export and prepared
publisher. It does not allocate another preparation system or sender. Existing
record/collected source gates and archive consent are unchanged. New release IDs
are ordinary discovery candidates; saved runs keep their exact original release
and source package. Prepared rows use `source.kind: "preprint"` and retain the
public release and preparation descriptor in `source.preprint`. The sender keeps
the exact original `Target.lean`, package, environment, destination, machine subject,
idempotency key and original-ID recovery. Neither a DOI nor source selection
admits a proof or grants credit. Automatic sending remains independently controlled by the existing opt-in and
configured authorized identity. Result-only reads do not require sender credentials.

The pinned Core/SDK implements the additive source contract below. Local
source/helper validation does not establish live deployment. Catalog’s exact Rust
types and deterministic validators are
`preprint_source::{PreparationInput,PreparationState,Selection,Anchor,validate,package,current,validate_prepared}`.
`tests/fixtures/preprint-preparation-input.json` is executable: it includes the
original release, descriptor, complete UTF-8 manuscript, selected resource and
exact ZIP bytes as base64. Tests pass these through the ordinary whole-source
plan/start validator, without a model, acceptance or proof claim.

| Public Core route | Additive requirement |
| --- | --- |
| `GET /api/v1/preprints/{id}/preparation` | Return `PreparationState` for an exact public release with a saved author selection: `{schema:"mathesis.preprint-preparation-state.v1",input:PreparationInput,eligible:bool}`. Null/404 means no public package. Withdrawal sets eligible=false while preserving the already-public immutable input; no private parent/member/provider fields. |
| `GET /api/v1/preprints/{id}/preparation/source` | Exact pinned ZIP bytes; no redirect or private API dependency. The manuscript and every selected attachment must also equal their original public file routes. |

The descriptor contains exactly `{schema,kind,release,source,manuscript,media,
context,selection}`. `schema` is `mathesis.preprint-preparation-input.v1`, `kind`
is `manuscript`; `release`, `source`/`manuscript` and `media` use the same strict
`ReleasePin`, `FileDescriptor`, `MediaDescriptor` wire shapes documented above.
`source.url` is `/api/v1/preprints/{id}/preparation/source` and `manuscript.url`
is the original `/api/v1/preprints/{id}/source.md`. `selection` has exactly
`{marker,time,release_sha256,package_sha256}`; its marker is
`preprint-source-preparation-2026-12-09`, its RFC3339 time is at/after publication,
and its package digest is the canonical sorted compact JSON SHA-256 of all seven
other descriptor fields. Array order stays exact. Unknown descriptor fields,
noncanonical UUIDs, wrong routes/digests and unsupported rights/licenses fail.

`context` has exactly `question`, `main_result`, `argument`, `boundary_cases`,
`references`, each `{start,end}` using zero-based UTF-8 byte offsets in source.md,
with an exclusive end. Ranges must be valid, disjoint and at least 16 bytes each;
the manuscript must have at least 256 bytes and eight nonempty lines. These are
mechanical minimums that reject short notes, **not a completeness certificate**.
The author confirmation must identify the self-contained manuscript, definitions,
hypotheses, argument/dependencies and supporting references. The same independent
source audit still evaluates mathematical completeness and correspondence. Core
must store the author decision through its existing ACL/release/Mongo interfaces
before anonymous exposure. Persist the exact ZIP through the existing file/GridFS
store at confirmation and reuse it on every read/retry; do not regenerate ZIP
timestamps or change bytes under the same release. Publication rights, archive DOI consent and processing
consent cannot substitute for this selection. Selection withdrawal holds new
preparation; old provider operations and receiver observations retain their pins.

The first supported preparation package is a ZIP containing exactly `source.md`
and `media/{resource}-{version}` for every selected public attachment, without
extra members. All selected resources must have `owned`/`permitted` rights and
the release's `CC-BY-4.0` or `CC0-1.0` license. Every media descriptor rejoins the
release's resource ID/version/blob hash/length. It uses the ordinary parser's
16-member, 2-MiB expanded UTF-8 text limits and 32-MiB archive bound. Binary media,
PDF-only context, reference-only/mixed unauthorized resources, missing context,
unselected members and stale public bytes are explicit eligibility gaps; they
are never silently omitted or reconstructed as source text.

The state wrapper is strict and contains exactly `schema`, `input`, `eligible`.
Only the eligibility flag may change for an existing package; author order,
selection receipt, ZIP and resource bytes remain immutable. An inactive wrapper
keeps source accountability available without authorizing another preparation.

SDK at the admitted `766fcbd2202f6e90c293e60238fffcee10d1747e` source stages all
public releases in the existing `preprints/index.json` and one author repository
per paper. Its existing snapshot/publisher path preserves old files and stores
`preprints/vN/preparation.json` as
`{release,preparation}`, `preprints/vN/source.archive` as the exact ZIP, and every
ZIP member under `preprints/vN/manuscript/`. Here `release` is the original public
manifest fields plus `id,digest` (exclude request bookkeeping); `preparation` is
the exact immutable input. Snapshot that input even when eligibility was later
withdrawn, preserving frozen Git files; never rewrite it with the mutable eligible
flag. Catalog rechecks that flag before fresh preparation or projection. The
existing `preprint.md` is a decorated reading and must not stand in for the
original source.md. Include these files in the existing
repository inventory/seal. Catalog verifies the descriptor and complete ZIP,
then requires exact matching member bytes in the actual public Git tree and
rechecks all live public routes before fresh paid preparation or projection.
Old SDK snapshots with no preparation.json remain publishable and contribute
no preprint source candidates. `work` is the immutable release UUID, `version`
is the public release version and the repository remains `paper-{paper UUID}`.
The source identity adds the release pin and preparation package digest; accepted
and collected work identities keep their original representation.

Core at that same pin has `PreparedSourceKind::{Collected,Record,Preprint}` and a
strict `PreparedTargetSource`, with optional `preprint: {release,preparation}`.
Its preprint gate requires that binding, rejects it for other source kinds,
disallows PDF-derived reading, joins work/version/archive digest/authors/license/
repository and the member’s exact release ZIP identity, then rechecks the current
public selection and file bytes. The existing prepared-target source gate/API/SDK
serialization preserves the separate record and collected branches. The published
release digest, resource contributor/editor identities and author order remain
in the retained binding. The additive Core gate and SDK source snapshot are
included in the admitted source. The retained SDK fixture `sdk/catalog/tests/fixtures/native_preprint_bridge.rs`
constructs an actual Core workspace/release/selection, snapshots it through the SDK,
and checks native Catalog discovery and exact ZIP/member bytes. This source
acceptance does not establish compatibility with an older deployed Core.

Read-only result consumption and the precise Core consumer contract are described
in [LEAN4HUMAN_SYNC.md](LEAN4HUMAN_SYNC.md). The public result projection preserves
original release/source identity even after withdrawal or later publication.

Local fault tests cover publication, missing consent/credentials, exact-byte and
rights rejection, lost writes, no duplicate concept, original read-only recovery,
concept continuity and index immutability. They perform no live archive writes.
Live acceptance still requires the compatible Core deployment,
the dedicated Zenodo credential/permissions, an explicitly authorized nonprivate
manuscript, real registry/file/index/Core-sidecar readback, and ordinary review,
merge and deployment gates. No DOI registration, real grant, L4H delivery or
deployment is claimed by these fixtures.

The earlier 2026-12-10 integration is preserved at Catalog
`5267758c059288770496f8612e3a179a455acae2`, merging
`69e245bdea7dbf88dc9afa68661a5ce3479af536` and main
`b27a467b8136514b2a3e9c7fb8d17866242ff398` (including #225–#230).
That validation used the existing `scripts/build-catalog.sh`,
one SDK/Catalog target and the existing API target, debug info disabled and no
incremental builds. The full native suite passed 626 tests (39 expected ignores);
both captured owner-admission/history gates passed individually; formatting,
no-default-features checking and workflow/shell validation passed. The workflow
validator exercised 29 activation/trust/failure cases, including result-only
manual/automatic reads and sender/discovery failure independence. A credential-free
CLI plan read 1788 current rows with zero remote mutations, and all four command
guards passed.

The pinned SDK passed 58 tests (one original-artifact ignore); its release binary
and the existing proof harness release binary built. The harness workspace passed
84 tests (two external-check ignores), and projection passed its one test.
Formatting and locked workspace Clippy with `-D warnings` passed for all three
pinned helper packages (SDK, proof harness and projection). In a
temporary acceptance copy, the retained Core/SDK bridge plus native source tests
passed 7/7. Native results passed 10/10, plus an additional direct check that
fresh, late-attributed and unavailable observations are accepted by the actual
pinned Core parser. The unchanged pinned API workspace passed 809 tests with
8 expected ignores against real local MongoDB 8 and TeX. An initial full-run
two-second CLI-stream timing timeout passed alone (0.17 seconds) and the complete
workspace passed with two test threads; no test, timeout or Core source was changed.
These are local source/byte/durability checks, without a model, live publication,
receiver admission or kernel-proof claim.

The subsequent bounded current-main integration leaves the merge of preserved
Catalog `5267758c059288770496f8612e3a179a455acae2` and main
`ec6189350ad35dd713c6b5cabefcf690ab5761ab` staged and uncommitted. It retains
main's generated data, #231 terminal provisioning-failure batch stop and #233
authenticated original-publication observation/fairness alongside the distinct
public result collector. The merged controls and paused-delivery settings are
documented in [LEAN4HUMAN_SYNC.md](LEAN4HUMAN_SYNC.md).

This integration passed all 632 active native tests (39 expected ignores), both
exact CI-selected owner-admission/history checks, the workflow's sync filter
(42 passed, one live acceptance ignore), formatting, locked no-default checking
and the native build. The existing workflow validator passed 43 activation,
trust and failure cases plus seven actual shell dispatch/rejection cases, with
state-only result authority and sender credential isolation checked. Three
credential-free CLI plan variants agreed on 1788 rows and 1428 locally publishable
targets; eight action/missing-credential guards passed without live source reads
or receiver mutations. An initial suite invocation omitted the existing SDK
binary; supplying the pinned helper resolved those local setup failures before
the complete passing rerun. No gate was changed for that failure. The no-default
check retained five dead-code warnings. The unchanged pinned helper/source bridge
and Core test evidence above was reused; no full Core/web/harness rerun was needed.
Independent review and deployment remain caller-owned.

Supplemental `cargo clippy --locked --all-targets -- -D warnings` on native Catalog
exited 101 (1073 library / 1226 library-test diagnostics). Its first failure is
`result_large_err` at `src/archive/client.rs:14`, from the unchanged
`common::Error::Http` variant (`src/common.rs:28`, at least 146 bytes); the run
also reports existing argument-count, type-complexity and other lint findings.
No lint suppression, error-policy change, lock rewrite, ZIP migration or CI
exception was introduced. This supplemental failure is separate from the passing
required Native workflow commands. Live deployment, independent review/CI,
author archive consent/registry authority and receiver source approval remain
separate prerequisites.
