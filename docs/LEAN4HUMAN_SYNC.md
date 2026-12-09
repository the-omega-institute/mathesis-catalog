# Mathesis → Lean4Human publication sync

Mathesis owns this Rust sender and its GitHub Actions entry point. It consumes
Lean4Human's existing `POST /api/v1/problems/publications`, original-ID recovery
and public problem reads. It requires no Lean4Human code, workflow or release
change. Source review, admission, proof intake and contributor credit remain
Lean4Human's native operations.

## Planning and delivery

```sh
cargo build --locked
MATHESIS_CATALOG_CONTROL_BINARY=target/debug/mathesis-catalog-control \
  scripts/catalog-control lean4human-sync plan
MATHESIS_CATALOG_CONTROL_BINARY=target/debug/mathesis-catalog-control \
  scripts/catalog-control lean4human-sync reconcile --apply --limit 1 --max-in-flight 10
```

Without `--apply`, reconcile is a local plan and needs no credentials. The plan
reads the published `prepared-paper-targets-index.json` and original public
packages from the selected Catalog checkout. It checks each package, source and
Lean digest, full-file target, environment, bilingual text, attribution and the
receiver's UTF-8/body limits. Pending statement checks, complete source coverage
and unsupported additional libraries are explicit holds. Other invalid entries
are isolated with bounded diagnostics. A local plan does not certify live source
eligibility or destination admission.

Each new publication carries one bilingual `form` tag. A reviewed
`main_result`, `key_lemma` or `other_result` with the written-result kind and
matching preparation status becomes `proved-in-source`. The open role covers
both conjectures and questions. The producer records the exact edition's
`source_form` during manuscript review and the immutable public package carries
it to the sender. Use `conjecture` for a conjectured statement and
`open-question` for a question. An old open package without that distinction
is held as `ambiguous_original_source_form` until it has source review.
Conflicting role, status, kind or form are reported in the plan.

Immediately before each publication/recovery, the sender reads Mathesis's
existing public `/api/v1/prepared-targets/{identity}` endpoint and requires the
complete entry to equal the planned one, normalizing only the two typed
evidence timestamps to UTC (`Z` and `+00:00` represent the same instant).
Original source and Lean strings and all digests stay exact. This repeats Mathesis's current public
edition, consent, visibility and original-source gates without transferring
private review. An unavailable source read never means withdrawal. A missing or
changed live entry prevents that operation. This uses bounded per-target live
reads instead of downloading the entire proposition export every hour; the
existing `/propositions/export` and `/propositions/sync` interfaces stay unchanged.

The publication keeps the exact `Target.lean` in `leanInputKind: file`, original
authors, location, prior credit, mathematical value and source/environment pins.
The readable source note links the fixed original manuscript and records the
upstream identity and source/target/package digests. The complete original public
package remains an immutable ledger artifact, preserving source bytes, archive
and environment pins. Preparation evidence hashes and dependencies remain in the
published Catalog inventory, bound by the saved entry fingerprint. The sender
does not pretend that a newly generated destination manuscript is the original
source member. No raw proposal/audit is synthesized from public hashes.

## Durable recovery and capacity

### Existing personal-account pilot

A machine client is not required to exercise the receiver with an existing
authorized personal account. Use that account's connection to the receiver's
registered NyxID service. The receiver's account endpoints also accept custom
personal connections, but this does not grant those connections access to the
publication API: its signed service ID and audience must match the deployment's
trusted service. Select the exact existing connection with `--via-service` and
confirm that its subject is the expected person before publishing.

Use the same Rust mapping and freeze exactly one request:

```sh
scripts/catalog-control lean4human-sync prepare \
  --identity ORIGINAL_TARGET_ID --subject EXPECTED_NYXID_SUBJECT --state-dir PILOT_DIR
nyxid proxy request REGISTERED_SERVICE_SLUG /api/v1/me \
  --via-service REGISTERED_USER_SERVICE_ID --output json
nyxid proxy request REGISTERED_SERVICE_SLUG /api/v1/admin/problems \
  --via-service REGISTERED_USER_SERVICE_ID \
  --header 'X-Chrono-Expected-Subject:EXPECTED_NYXID_SUBJECT' --output json
nyxid proxy request REGISTERED_SERVICE_SLUG /api/v1/problems/publications \
  --via-service REGISTERED_USER_SERVICE_ID \
  --header 'Content-Type:application/json' \
  --method POST --header 'Idempotency-Key:UUID_FROM_PREPARE' \
  --header 'X-Chrono-Expected-Subject:EXPECTED_NYXID_SUBJECT' \
  --data @FROZEN_REQUEST_FILE --output json
```

Preparation performs the same live-source gate, saves original request/package
bytes and publisher binding, and refuses caller/payload changes or clobbers. It
does not publish or put personal credentials into GitHub Actions. Retain the
raw response and HTTP status beside the original packet; a CLI process exit of
zero alone does not establish receiver success. In particular, signed identity
readback can succeed while publication rejects the connection or live
account/organization verification. Preserve that real failure and the original
key for diagnosis. Do not change a custom connection's identity to impersonate
the registered service.

The Lexa production pilot used the existing `lean4human-api-service` connection
(`72d0877c-ebca-475a-ba9e-bab5883cd5d3`), retained the original personal subject
and frozen request/key, and received publication `6b197b8ed6ca220dba87b425`.
The separately configured `lean4human-lexa` connection passed `/api/v1/me` but
was rejected by the publication API with `401 invalid_identity`; see
[Lean4Human #600](https://github.com/the-omega-institute/lean4human/issues/600).
Service selection is deployment-specific; inspect the current registered
connection rather than assuming this pilot's IDs are universal.

Personal pilots use the same deterministic target UUID as unattended delivery.
An accepted personal publication must be reconciled into the original durable
mapping before enabling a different machine publisher; caller-scoped receiver
idempotency does not deduplicate across personal and machine identities. Never
silently switch callers and recreate a topic after an unknown result.

Import an accepted pilot into the shared journal before starting the backlog:

```sh
scripts/catalog-control lean4human-sync adopt --apply \
  --identity ORIGINAL_TARGET_ID --state-dir ORIGINAL_PACKET_DIRECTORY \
  --receipt ORIGINAL_ACCEPTED_RESPONSE
```

The Rust importer checks the original caller, package, request bytes and key,
then reads the existing publication through the configured connection. It saves
the original packet and matching receipt in the journal without issuing a POST.
Historical requests that predate form tags keep their exact original bytes.

The existing private `mathesis-production-state` ledger holds one CAS index at
`lean4human-sync/state.json`, immutable requests at
`lean4human-sync/requests/<identity-sha256>.json`, and content-addressed original
packages under `lean4human-sync/packages/` and responses/readback evidence under
`lean4human-sync/receipts/`. The ordinary
publisher's jobs and original legacy deliveries are untouched.

An older packet frozen before form tags were introduced retains its original
UUID, payload bytes and publisher. Recovery checks the original package and
source fingerprint, validates the historical payload digest, and sends the
stored request bytes. A receiver-side metadata correction can then coexist
with the original receipt. New requests also verify the unique source form on
receiver readback.

One source identity has one permanent publication key. Exact request bytes are
saved before any HTTP mutation. The lowercase UUID is derived deterministically
from that identity; the destination and machine subject are fenced by the saved
index. A timeout or runner loss retains the same key and request. A partial HTTP
503 containing a publication ID is saved before waiting, so recovery uses the
original ID. A new credential for the same subject is compatible; a different
subject is refused because Lean4Human scopes idempotency by publisher. Never
delete/reset this index to fix credentials or create a new publication.

Each run handles 1–25 observations/deliveries, with at most 1–10000 in-flight
publications (defaults: 1 and 10). Waiting records rotate by observation time;
new entries can fill the remaining slots. Known service deadlines, HTTP 429,
authentication/policy failures, uncertain writes and 5xx results pause the
sender with a persisted deadline. There is no busy retry loop or per-target
Actions matrix. Invalid requests and conflicting bindings need attention and
retain their original evidence. Permanent rejection is not silently resubmitted
under a new key.

`accepted` means a bound receiver publication was observed. `ready` additionally
requires anonymous public readback of the same problem/repository, original Lean
bytes and digest, and the actual ready registry/environment plus Target.lean at
the admitted baseline commit. A delayed page or different environment stays
`awaiting_public_readback`. Statement elaboration, admission and a verified proof
remain distinct; this sender never awards proof credit.

## GitHub Actions and publisher configuration

`.github/workflows/lean4human-sync.yml` runs a secret-free plan by default on
manual dispatch. Once enabled, it runs after a successful trusted default-branch
`Publish Mathesis papers` workflow and hourly as recovery. It has its own
concurrency group with cancellation disabled; it cannot block the ordinary
publisher on a target's review. All selection, state and HTTP behavior is Rust.
Actions supplies only the trigger, existing state-only App capability and publisher
credentials. Each run writes a job summary and bounded plan/sync artifact. Those
artifacts are observational; the Git ledger remains the durable authority.

Configure on **Mathesis Catalog**:

| Setting | Storage | Meaning |
|---|---|---|
| `MATHESIS_LEAN4HUMAN_SYNC_SUBJECT` | variable | Stable NyxID `sub` of the existing person or service account |
| `MATHESIS_LEAN4HUMAN_SYNC_AUTH` | variable | `nyxid-proxy` for an existing registered connection; `service-account` retains direct client credentials |
| `MATHESIS_LEAN4HUMAN_SYNC_SERVICE_SLUG` | variable | Registered service slug, required for proxy mode |
| `MATHESIS_LEAN4HUMAN_SYNC_CONNECTION_ID` | variable | Exact existing UserService ID, required for proxy mode |
| `MATHESIS_LEAN4HUMAN_SYNC_NYXID_KEY` | secret | Proxy-scoped key for the same existing person, restricted to that service |
| `MATHESIS_LEAN4HUMAN_SYNC_CLIENT_ID` | variable | Client ID, required only for service-account mode |
| `MATHESIS_LEAN4HUMAN_SYNC_CLIENT_SECRET` | secret | Client secret, required only for service-account mode |
| `MATHESIS_LEAN4HUMAN_SYNC_AUTOMATION` | variable | `enabled` opts into automatic sends; absent stays off |
| `MATHESIS_LEAN4HUMAN_SYNC_LIMIT` | variable | Automatic run limit, initially `1` |
| `MATHESIS_LEAN4HUMAN_SYNC_MAX_IN_FLIGHT` | variable | In-flight bound, initially `10` |

Reuse the existing Core App settings with access only to
`mathesis-production-state` and Contents write for checkpointing. Proxy mode
uses the already authorized person's registered organization connection. Before
opening the journal, Rust reads `/api/v1/me` through that exact connection and
requires both the configured person and service ID. Every publication includes
`X-Chrono-Expected-Subject`, the original idempotency key and exact JSON bytes.
The proxy key goes only to the fixed NyxID origin, never directly to Lean4Human;
keys and login sessions never enter requests, receipts, reports or journal files.
Rotate an expiring key for the same person without changing publication identity.

The optional direct service-account mode requires client credentials with
`lean4human:problem.publish` and the existing destination organization policy
grant; its tokens refresh before expiry. Neither mode requires creating a new
account to replace a failed publication. Keep legacy
`MATHESIS_LEAN4HUMAN_AUTOMATION` disabled; the native sender refuses dual activation.

Start with the manual plan and a small real batch under the configured identity.
Keep `accepted` and `ready` separate: a source review can remain pending while
new topics fill the remaining capacity. For a large authorized backlog, select
an explicit outstanding bound that accommodates it (for example, 2000) and
retain the per-run limit of at most 25. Hourly runs and successful trusted
publisher runs advance the remaining eligible identities. A source that still
needs statement checking or an audited source form stays held. Local tests and
planning alone do not establish production throughput.

## Current receiver boundaries

- The existing publication call may wait for provisioning; bounded sender work
  and durable retries handle that without a new receiver inbox.
- Native source review still needs real review evidence. Public preparation
  hashes are provenance, not permission to skip this step. `awaiting_target` is
  retained as the receiver's step, not reported as ready.
- The receiver API chooses its environment. Additional upstream libraries are
  held locally; actual admitted pins must equal the source pins before ready.
- Revisions/withdrawals are detected and held with the original publication ID.
  This version does not edit frozen targets, delete public records, erase proofs
  or invent a revision API. Use Lean4Human's existing source-correction/admin
  process for affected original topics. Changed metadata never creates a second
  topic automatically.
- This path adds new identities incrementally. Connecting accepted declarations
  across topic DAGs and proof export back to TrureTuring remain separate work.
