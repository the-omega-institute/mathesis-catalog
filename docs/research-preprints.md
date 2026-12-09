# Independent preprints and author repository access

The existing publisher can opt into `preprint_publication: true`. It uses the
catalog SDK at `publisher.json`'s exact `mathesis_commit`, stages every anonymous
public preprint release and verifies its canonical manifest and selected media.
Preprints are author releases. Their separate permanent archive path below can
register an exact version DOI after explicit consent. Release publication and
archiving establish neither acceptance nor proof verification. Private
project/member/provider endpoints are not publisher inputs.

Deploy the corresponding Mathesis API/worker before enabling this configuration.
The Core PR is [mathesis#261](https://github.com/the-omega-institute/mathesis/pull/261).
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
the following additive Core contract is implemented and deployed. This checkout
does not change the admitted Core source pin or activate the live feature.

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

Core must add an owner-cookie confirmation action through its existing Layer2
release/ACL and Mongo durability interfaces. It must show the exact archive
package, author order and licenses, check that it is a self-contained manuscript,
and save the immutable descriptor/consent before exposing it. A public release,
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

Core's subsequent assignment must consume this public index through a separately
configured HTTPS URL, recommended `WISHPOOL_PREPRINT_ARCHIVE_INDEX_URL`, using
the existing archive worker/transport. Keep this separate from
`WISHPOOL_ARCHIVE_INDEX_URL` and its accepted/collected schema. Before attaching a
sidecar, Core must rejoin release ID/paper/version/digest, package/consent and
independently verify Zenodo's exact requested record ID, publication state,
metadata, concept and every file including `release.json` and
`mathesis-archive.json`. Persist the citation separately from the frozen release;
do not recompute its digest. Return the verified `doi`/`concept_doi` in the public
archive descriptor and UI; absent/configuration-required/uncertain remains
pending. Reject changed exact citation rows or competing concept lineages.

Catalog PR #224 (`origin/feat/lean4human-prepared-sync`, observed
`5fc5ea9e01af91f604007089fe72c4897bb46978`) owns D6. This change leaves its
`output/catalog/paper-targets-index.json` feed, sealed stage,
`paper_targets::delivery_packet`, `mathesis.source-delivery.v1` packet identities,
original receiver receipts and prepared-target sender untouched. Preprint source
preparation still needs an explicit release-bound eligibility/packet mapping in
Core/Catalog's existing preparation adapters. The sender selects only `ready`
rows without proofs or a shared-request alias; preprint preparation must satisfy
that existing admission contract before it can enter the sender. Its original
`externalKey`, `requestDigest`, target/environment and receiver result/credit
identities remain authoritative. An archive DOI grants no delivery,
proof admission or credit. The caller owns integration of #224.

Local fault tests cover publication, missing consent/credentials, exact-byte and
rights rejection, lost writes, no duplicate concept, original read-only recovery,
concept continuity and index immutability. They perform no live archive writes.
Live acceptance still requires Core's deployed contract and admitted SDK pin,
the dedicated Zenodo credential/permissions, an explicitly authorized nonprivate
manuscript, real registry/file/index/Core-sidecar readback, and ordinary review,
merge and deployment gates. No DOI registration, real grant, L4H delivery or
deployment is claimed by these fixtures.
