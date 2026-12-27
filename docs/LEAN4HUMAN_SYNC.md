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

Without `--apply`, reconcile and observe are local plans and need no credentials. The plan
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
New publications use plain-language English and Chinese titles. The reading
producer and the sender report the specific language when a title contains TeX
or mathematical operators. The original formula remains in the statement.
A collected citation uses the work record matching the edition, archive and
authors. A preprint uses its pinned release. Each citation links the original
manuscript. A checked byte-range quote becomes a manuscript line link and a
localized line locator. An evidenced edition year is recorded as the source
year. Earlier proposers and their dates require separate historical evidence.
The immutable source package retains byte ranges, upstream identities and
source, archive, environment and Lean pins. Preparation evidence hashes and dependencies remain in the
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
[Lean4Human #600 (closed)](https://github.com/the-omega-institute/lean4human/issues/600#issuecomment-7557502001).
Service selection is deployment-specific; inspect the current registered
connection rather than assuming this pilot's IDs are universal.

Caller readback on 2026-12-10 through that exact existing registered connection
returned HTTP 200 for `/api/v1/admin/problems/6b197b8ed6ca220dba87b425`, repository
`1490126940`, provisioning `awaiting_target` and no error. The original request/key
is `d3f03a7e-e19a-8596-8519-b3959874d61c`. Its repository is
`lean4human/L4H-20261209-160222-B425-Closed-form-of-int-0-1-T-m-with-numerators-A164660-and-denomina`,
with frozen baseline `d73fc41bcbebec4242c2c0ef9c0ee88953e2f37c`. The caller independently
hashed the 1337 public Target bytes to
`5f65feb4d978ea63aa075cfe5744c1e6bc7d9a4d2a8e0b6a2f488e1d62af9fed`.
Source approval remains independently pending, and the public problem read is
404 until admission. These observations establish the existing delivery and
original bytes; they do not establish readiness or proof completion. Preserve
this identity and key for authorized recovery; no replay or second target is
needed to address the earlier custom-connection trust failure.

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

A packet frozen before an editorial mapping or form-tag change retains its original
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

A bound HTTP 200 with receiver stage `failed` is `receiver_failed`, including
the original provisioning step and error. It stops the delivery batch and saves
the pause deadline; the next eligible reconcile handles that original failed ID
before creating new topics. Historical `accepted` records with a saved failed
stage are reported truthfully without rewriting their old evidence. `accepted`
alone does not mean provisioning succeeded or source approval was granted.

`lean4human-sync observe --apply --limit 1 [--identity ORIGINAL_TARGET_ID]`
uses the configured publisher identity to GET existing original publication IDs.
It preserves main's source gate, original request binding, pause deadlines and
readiness checks, and never publishes or recovers a publication. It skips
uncertain sends that have no confirmed remote ID. Bounded observations visit the
oldest observation times first, including older pending IDs before recently
observed failures; selecting an identity requires an existing original record.
A missing credential or unavailable read remains an error/pending state and does
not permit a publication POST. This authenticated publication-status path can
track provisioning and source approval while deliveries are paused. The public
proof/result collector below reads a different surface after readiness.

`accepted` means a bound receiver publication was observed. `ready` additionally
requires anonymous public readback of the same problem/repository, original Lean
bytes and digest, and the actual ready registry/environment plus Target.lean at
the admitted baseline commit. A delayed page or different environment stays
`awaiting_public_readback`. Statement elaboration, admission and a verified proof
remain distinct; this sender never awards proof credit.

The public result reader and result-projection validator use the same mathematical
binding as original-ID intake. After the first assigned-ID binding, editorial
titles, citations and localized source display may change through Lean4Human's
metadata interface. This does not replace the retained original request. Statement,
assumptions, Lean input and registered source, supplied translated statements and
assumptions, and the primary source form must still match. Publisher, publication,
repository, public target, baseline and environment checks remain mandatory.

For an already curated formula title, `lean4human-editorial-titles.json` can
provide a reviewed bilingual publication title without changing the prepared
package or running curation again. Each entry pins the original identity, source
and target digests, and both original reading titles. Rust rejects stale pins,
duplicate identities and formula replacements. Only new publication display
titles and their repository slug use the replacement; original statements,
source/audit evidence, Lean bytes and existing saved request bytes are retained.
Add replacements in bounded reviewed batches and use the native plan to measure
the remaining holds. A locally unblocked title is not a delivery or ready receipt.

`lean4human-editorial-text.json` (`mathesis.lean4human-editorial-text.v1`) does
the same for the registered mathematical value and the prior credit, which the
receiver reads as plain text. An entry names the original `identity`, its
`source_sha256` and `target_sha256`, and at least one of:

- `value`: `en` and `zh` plain-language text for `targetRegistration.value`,
  each a motivation paragraph, a blank line and a contribution paragraph, with
  `original_sha256` over the two curated value strings (each
  `motivation`, a blank line, `contribution`) joined by one NUL byte;
- `credit`: `en` plain-language text for `targetRegistration.priorCredit` and
  its `zh` counterpart for the source review, with `original_sha256` over the
  curated `reading.en.credit` and `reading.zh.credit` joined by one NUL byte;
- `citation`: a `replacement` of at most 2048 UTF-8 bytes, with
  `original_sha256` over the complete generated citation string (authors,
  original paper title and version, with no trailing NUL). This is an explicit
  reviewed rendering of formulas in the title as words, not a change to the
  formal bibliographic title in `works.json` or the pinned preprint release.
  Rust still verifies the work edition, archive and authors before applying it.
  Only `references[0].citation` changes: the original source URL, quote line
  links, localized locators, role and evidenced year remain exact. Stale
  source, Target or citation pins hold the candidate. Previously saved
  publication requests and their idempotency keys remain authoritative.

Rust rejects a duplicate identity, an entry without a field and a replacement
the receiver's scan reads as a formula. A replacement whose digests differ from
the current source, target or curated strings holds the candidate; the curated
reading, the prepared package, the statement, the assumptions and the Lean bytes
are never rewritten, and saved request bytes of earlier publications are
retained. A replacement describes the same mathematics in words and adds no
claim; formulas a reader must check stay in the statement and the quoted source.

## GitHub Actions and publisher configuration

`lean4human-sync advance-existing --apply --limit 1 --budget-seconds 600` completes
the original-ID intake path. It recovers failed original IDs, reads the receiver's
frozen review coordinates and files, and reuses the independently curated bank at
the original Catalog revision. Source bytes, checked Lean bytes/environment,
bilingual statements, authors, source locator and original request must agree.
The existing audit argument and provenance are retained in the receiver review;
the request explicitly identifies reuse of that audit. No model/CMA call or new
curation is required. Missing or changed evidence stops that item with a precise
error rather than supplying a supported placeholder. The exact review request is
saved before POST and reused after uncertain acceptance or for the same source PR.
Protected merge/admission remain owned by Lean4Human. Only the ordinary anonymous
Target/environment readback marks the original ledger record ready.

The separate `lean4human-intake.yml` workflow is manual by default; repository
variable `MATHESIS_LEAN4HUMAN_INTAKE_AUTOMATION=enabled` enables its bounded periodic
runs. It shares the adapter's existing concurrency group and defaults to two
pending original admissions with new publication disabled. The explicit
replenishment setting below controls new publications. This opt-in is independent
of `SYNC_AUTOMATION=observe`, whose observation route remains GET-only.
The workflow uses the original publisher and existing state-only checkpoint scope;
it requires no CMA credential. Full new-delivery resumption remains a separate
explicit setting after the original-ID production acceptance.

With `RESULTS_AUTOMATION=enabled`, each intake run first invokes the existing
Rust public-result reader with only state checkpoint credentials and the original
subject. This ensures reads progress even when GitHub replaces a pending standalone
read workflow with another intake run in the shared concurrency group. It adds no
receiver POST and keeps the standalone result-only entry point available. Result
reads and intake remain sequential against the same journal; a failed result read
is visible as a workflow warning and does not stop original-ID intake. Logs show
only counts; the result projection is retained with the intake summary.

For an already admitted original whose older intake retained a pending receipt
pointer, the reader can reuse its saved ready response. Both responses must match
the original publisher, request, publication ID and repository. It updates the
pointer only after validating the saved admission evidence and completing the
public target/environment/proof readback. The old response remains an immutable
artifact; this compatibility path issues no publication or recovery request.

Intake retains a non-200 original-publication read response and its HTTP status
before choosing recovery behavior. HTTP 408 and 5xx reads defer that original for
five minutes by default while other due originals can progress. A provider retry
deadline or HTTP 429 pauses receiver calls through the saved shared deadline;
intake checks `receiverNextAttemptAt` before identity verification. An unrelated
Mathesis source-read deadline does not block frozen original-ID recovery.
Authorization or binding failures
remain explicit errors. An admission recovery that returns a bound failed stage
waits on the same ID and keeps its response instead of being treated as normal
pending admission and replayed every pass.

When an admission recovery itself returns a bound `ready` publication, intake
immediately runs the same anonymous target, registry and environment readback
used for an already-ready publication. Only complete matching evidence marks the
original ready and advances its result-reader receipt pointer. A temporarily
unavailable public GET (including propagation 404, 408, 429 or 5xx) retains the
original admission response and waits two minutes before a GET-only readback;
it does not repeat review or recovery POSTs. The saved `publicReadbackError`
identifies a failed read. Binding, environment and authorization errors remain
explicit failures, with the original response and diagnostic retained.

Source-review submissions and accepted-review replays retain every response and
its HTTP status before handling errors. HTTP 408/429/5xx defer the same frozen
request (five minutes by default; receiver deadlines and 429 shared backoff take
precedence), while other due originals continue when no shared deadline applies.
These responses are not mathematical review rejections. Only a saved HTTP
400/422 `invalid_source_review` response permits repairing a definitely rejected
request; a temporary or uncertain outcome keeps the original request bytes.

A definite `invalid_source_review` rejection concerns one original. Its stage
becomes `review_rejected`, the saved request and response are kept, the same
bytes are revisited hourly, and the pass continues with the other originals. The
run report counts these as `review_rejections` and each event carries the
receiver's diagnostic. Any other non-success status still stops the pass.

The receiver validates a review with the Mathesis preparation contract, which
requires at least 20 bytes in every reading field. A curated credit shorter than
that (for example surnames only) is completed in the review request with the
frozen source authors of the same package: `<credit> Original source authors:
<names>.` and `<credit> 原始来源作者：<names>。`. A sufficient credit is sent
byte-for-byte unchanged, and no other reading field is altered.

Lean4Human's inline participation contract requires `agentDisclosure.agents` on
each authenticated business write, including an otherwise bodyless recovery.
The supervising agent must verify every current participant's actual runtime
model and work before configuring the explicit JSON roster in repository variable
`MATHESIS_LEAN4HUMAN_AGENT_DISCLOSURE`. Each row has `tool`, `model` and `role`;
the adapter rejects missing fields, placeholders and the published size limits
before POST. It does not infer a model from the Rust program, tool branding or a
default provider setting. Update the roster when the actual participants or their
models change. Roles describe the current transport/adaptation work; importing an
existing audit does not relabel its historical mathematical authors or agents.

Rust adds this metadata only at the HTTP boundary. The original business request,
source-review audit, source/Target binding, account, ID and idempotency key remain
frozen in the journal. The transmitted business JSON is canonically ordered before
the extra field is attached. Both its frozen-input digest and wire digest are kept
with the attempt. After the write, Rust takes `X-Agent-Disclosure-Id` or the NyxID
`x-request-id` and reads the private receipt through the same authenticated
connection. It checks participants, operation path, business request/response
digests, HTTP status, outcome and returned object ID. The original business
response and raw receipt are retained as immutable private evidence; a verified
failed operation is still a failure.

If that private GET is unavailable or mismatched, the saved original waits in
`agent_disclosure_readback_wait`. Later intake attempts retry that GET before any
review/recovery replay. This never converts a missing disclosure receipt into a
fresh publication. One case has no receipt to read: a business request the
receiver did not accept and answered without a receipt ID, as its HTTP 500
`internal_error` does. Its observation is kept as evidence under
`agentDisclosureState: unreceipted`, no readback is awaited, and the same frozen
request is offered again on its ordinary retry schedule with its own
observation. An accepted request without a receipt ID still waits. A confirmed
checkpoint avoids further private reads. Public
`observe` and `read-results` remain free of publication/recovery POSTs and do not
require a model roster. The existing workflow gates, runners and capacity controls
are unchanged. See the receiver's
[participation contract](https://github.com/the-omega-institute/lean4human/blob/cdb0653c27adaffdc23419e6267df4e0fc5ba30c/docs/PRD-agent-disclosure.zh.md).

Existing-ID intake checkpoints only its original index and immutable response
artifacts. If Git rejects a ref update because one unrelated job commit moved
the shared branch, intake can retry that same checkpoint through the bounded
receipt writer. This writer also accepts a bounded run of independent
statement-check additions as described below. It never replays a receiver
operation inside this retry. A changed sync index or sync evidence, uncertain
ref response, incompatible intervening history or
exhausted retry budget still requires a fresh domain read. New-publication sender
and capacity-reservation checkpoints retain their existing strict fences.

`lean4human-sync advance --apply --allow-new --max-in-flight 10` runs intake and
replenishes from the already curated inventory through the same original sender.
New delivery requires at least two verified public-ready originals and available
delivery capacity; otherwise originals continue advancing with zero new sends.
The capacity includes failed/unconfirmed original operations, and ambiguous sends
are resolved with their original key and bytes ahead of fresh backlog topics.
Only `advance` accepts this opt-in; `advance-existing` remains original-ID-only.
The workflow's `allow_new` defaults false. After production acceptance,
`MATHESIS_LEAN4HUMAN_INTAKE_NEW_TARGETS=enabled` opts periodic runs into replenishment,
and `MATHESIS_LEAN4HUMAN_INTAKE_MAX_IN_FLIGHT` sets the bounded capacity (default two,
maximum 2000). This driver adds no curation or model dependency and leaves the
independent observation/result-reader controls intact.

Three further repository variables pace a run. `MATHESIS_LEAN4HUMAN_INTAKE_PASS_LIMIT`
(default 4, maximum 25) is the number of due originals advanced in one pass.
`MATHESIS_LEAN4HUMAN_INTAKE_NEW_PER_PASS` (default 1, maximum 25) is the number of
new publications attempted after each pass while capacity remains; the batch still
ends at the first failed provisioning, HTTP 429/5xx or authorization error, and
the failed original is recovered under its own ID before another topic is created.
`MATHESIS_LEAN4HUMAN_INTAKE_BUDGET_SECONDS` (default 1200, maximum 1500) bounds the
run. The budget is checked between originals and before each batch of new
publications, which is sized to the remaining budget at 90 seconds per publication;
a pass therefore ends at a saved checkpoint and the next run continues from the
ledger. A zero budget runs exactly one complete pass.

The receiver opens the source-review pull request as a draft, runs its draft check,
marks the pull request ready when the same review is replayed, runs the full checks,
and merges when the original ID is recovered afterwards. These receiver steps take
minutes each, so an accepted review is revisited every five minutes; each visit
replays the saved review and recovers the original ID as before. Every event in the
run report carries `elapsed_ms`, the wall time of that original's receiver and
ledger work, so the configured pace can be compared with measured durations.

A measured serial run (48607737770) spent 1,415 of its 1,500 seconds on 35 visits:
a median of 28 seconds for an admission check, 43 seconds for the ready readback
and 53 seconds for a review submission. Those durations are the receiver's own
synchronous GitHub work, so `MATHESIS_LEAN4HUMAN_INTAKE_WORKERS` (default 1,
maximum 8) lets a pass visit several due originals at once. Each worker has its
own authenticated receiver client and visits one original at a time with the
unchanged per-original procedure. The ledger keeps a single writer: the
coordinating thread merges a worker's own record into the one index and saves it
before that worker continues, so durable intent still precedes every receiver
write. After a failed checkpoint no further checkpoint of the pass is written. A
shared receiver deadline (HTTP 429 or `Retry-After`) or any error stops all
workers after their current original.

Checkpoints of different workers that reach the coordinating thread while it
is writing are merged into the next ledger write. Each worker still continues
only after the write carrying its own checkpoint succeeded; when that write
fails, every worker in it receives an error and no further checkpoint is
written from the snapshot. On 2026-12-11 the ledger accepted one checkpoint
every 4.4 seconds, so with one write per checkpoint the workers waited on the
ledger instead of on the receiver.

New publications of one pass are sent in batches of up to four, one request
per worker. The durable intent (`sending`) of every original of a batch is
saved before the first request of that batch; the requests are then sent
concurrently, and every reply of the batch is recorded in order. A reply that
stops the pass (rate limit, unavailable service, authorization refusal, failed
provisioning, lost response) stops it after its batch: the other requests of
that batch were already sent and their replies are saved, and no further batch
starts. An interrupted batch leaves `sending` records, which the next pass
resends under their original idempotency keys. With one worker the pass is
serial as before. Measured on run 48709620820, one publication took 46
seconds, 35 of them inside the receiver's reply, so a serial pass could publish
at most about 78 originals an hour.

Two receiver conditions were measured on 2026-12-10 (runs 48615307617 and
48618627718). A publication still at provisioning step `verifying_initial_tree`
answers the review-context read with HTTP 409 `problem_not_published`; that
original is saved as `review_context_wait` with the response in
`contextResponsePath` and is read again after five minutes, and the pass
continues. Only a definite refusal of that read (any status other than 408, 409,
429 or 5xx) ends the run. When the receiver's own GitHub access is unavailable it
answers a review submission with HTTP 503 `review_repository_unavailable` and
fails an admission call with `installation_unavailable` (no GitHub status or
request ID): in the second run seven publications that were waiting for
admission were failed this way, one per admission call. The first HTTP 503 of an
original, and the first `installation_unavailable` failure of an original,
therefore set the shared receiver deadline ten minutes ahead, so the pass stops
after the current originals and the next scheduled run tries again. A repeated
503 or a repeated `installation_unavailable` on the same original keeps only
that original's own wait, so one permanently unavailable repository cannot hold
back the others or new publications.

Since Lean4Human `691938b8` (2026-12-10 19:15 UTC) the receiver answers a
publication with HTTP 400 `formula_in_plain_text` and the JSON pointer of the
field when any text of the publication document other than `statement`,
`assumptions` (document and translations), `leanStatement` and a reference `url`
contains a formula. Run 48638273682 sent eleven such requests; each is retained
as `attention` with `publication_rejected`. `lean4human_sync::plain_text` now
applies the same rule before a request is built: it carries the receiver's
executable scan from `api/src/repository_policy.rs` at `bc021a79` without its
verification annotations and walks the document as the receiver's `display_tree`
does. A candidate that would be refused is held locally with
`<pointer> requires plain language (receiver rule formula_in_plain_text)` and no
request is sent. The local scan gave the receiver function's verdict on all
23,257 title, motivation, contribution, credit, locator and author strings of the
1,789-entry inventory. On that inventory the plan reports 24 locally publishable
entries (1,252 before the rule); the holds are `/targetRegistration/value/en` 965,
the existing title rule 536, `/targetRegistration/priorCredit` 141,
`/statementSlug` 50, `/title` 46 and `/references/0/citation` 26, each entry
counted at its first refused field. When the receiver's grammar changes, copy the
function again and repeat the comparison; a local difference either sends a
request the receiver refuses or holds one it would accept.

Since Lean4Human `e1c17041` (2026-12-10 18:26 UTC) a new publication's
`statementSlug` must match `^[A-Z][A-Za-z0-9]{0,62}$`; older records keep their
hyphenated phrases. Run 48649730653 sent 24 formula-free publications with
hyphenated phrases and each was refused with HTTP 400 `invalid_statement_slug`.
The sender now writes the phrase the receiver derives from an ASCII title: the
title's alphanumeric words, each starting with a capital, joined without a
separator and cut at 63 bytes; a phrase that would start with a digit is
prefixed with `On`.

A definite refusal (HTTP 400, 404, 409, 413, 415 or 422 with no receiver ID)
leaves the record in `attention` with `publication_rejected`, and the refused
bytes are never sent again. The receiver stores nothing under the idempotency
key of a refused request. When the candidate's current request differs from the
refused bytes, because reviewed display text or the sender's encoding changed
while the source is unchanged, the next pass offers the publication again under
the same idempotency key: the record restarts as a new publication counted
against the new-publication slots, the new bytes are frozen at
`requests/<sha256 of the request>.json` and named by `requestPath`, and
`refusedRequests` keeps each refused digest, request path, receipt path and
HTTP status. The refused request file and its receipt are retained unchanged.

A publication the receiver numbers (HTTP 200) while its repository provisioning
failed stops the pass: nothing else is sent, and the numbered original is
recovered under its own ID first. Without a receiver deadline that wait is ten
minutes, the same as for receiver GitHub unavailability during review; it was
one hour. Run 48660923772 published five originals in fifteen minutes, the
fifth returned `target_initialization_unconfirmed`, and the hour then also held
the six originals already in review. HTTP 5xx without a receiver deadline
waits the same ten minutes: at 02:36 UTC on 2026-12-11 one 503 on the daily
replay of a ready original held every new publication for an hour. HTTP 429,
401 and 403 keep the receiver's deadline or one hour.

The receiver also reads the `reading` of a review proposal (motivation,
contribution and credit in both languages) as plain text and refuses a formula
there with HTTP 400 `formula_in_plain_text` and a pointer such as
`/proposal/reading/en/contribution`. Like `invalid_source_review`, that refusal
concerns one original: it is saved, the original moves to `review_rejected` and
is revisited hourly, and the pass continues. Run 48683712982 ended with exit 1
at such a refusal before this rule.

The source review therefore states the wording that was published. Where the
saved publication request of an original carries exactly the replacement that
`lean4human-editorial-text.json` registers for it, the review reading takes its
motivation and contribution from the two paragraphs of that published value and
its credit from the registered credit in both languages, and its provenance
says so. Every other original keeps the curated reading byte for byte:
historical requests hold other text in `priorCredit`, so the published text
alone never selects a replacement. A value replacement is a motivation
paragraph and a contribution paragraph separated by one blank line; a credit
replacement states English and Chinese and pins both curated credits
(`original_sha256` is the digest of the English credit, a NUL byte and the
Chinese credit). The publication request carries the English credit only, so a
formula in the Chinese credit holds the publication with
`/review/reading/zh/credit` before anything is sent.

For a historical original whose frozen publication predates these display rules,
an explicit `review` entry in `lean4human-editorial-text.json` can reword only the
source-review motivation, contribution and credit. It pins the source and Target
digests, original source repository/target identity, and the digest of the complete
old bilingual review reading (`original_sha256`, canonical sorted compact JSON).
Both locales supply exactly those three plain-text fields in `replacement`.
Mathematical clauses, source/Target bytes and the original publication request
retain their bytes. The review provenance identifies the display adaptation.
The existing replay protocol still resolves uncertain outcomes on old bytes;
only a definite saved validation rejection authorizes replacing an unaccepted
request, retaining it in `rejectedRequestPaths`. An already submitted review must
confirm the exact replacement through its existing same-owner protocol.

For a durable attempted intent whose publication response was lost before its ID
was checkpointed, an operator may identify the existing publication through the
documented management reads. `lean4human-original-bindings.json` pins that ID,
exact problem/repository IDs, original identity and frozen request/package
digests. At the start of Rust intake, before either serial or parallel visits,
the resolver reads the original object with the configured account. It verifies
the frozen package/request, key, owner, coordinates, mathematical content and
first-binding display fields through the existing binding checks. This path is
GET-only even while new deliveries are disabled. It accepts only previously
attempted `sending`/`retry` intents, honors their saved deadlines, and rejects
conflicts or edited first-binding content. The raw management response is
checkpointed with `evidence_kind=receiver_management_read`; it is not relabeled as
a historical POST response. Ready acceptance still requires the ordinary public
Target/environment readback. Already confirmed pins consume no further GETs.

`.github/workflows/lean4human-sync.yml` runs a secret-free plan by default on
manual dispatch. Publication controls and public result collection have independent,
default-off automation switches. `SYNC_AUTOMATION=enabled` selects delivery
reconciliation hourly at minute 47 and after a successful trusted default-branch
`Publish Mathesis papers` workflow. `SYNC_AUTOMATION=observe` selects authenticated
original-publication observation on the hourly schedule while delivery stays
paused. `RESULTS_AUTOMATION=enabled` independently selects public result collection
on both triggers, including when delivery is paused or unconfigured. These names
use the full `MATHESIS_LEAN4HUMAN_` prefix in the settings table below.
Only same-repository publisher runs originating from schedule or manual dispatch
qualify. The sync job and checkout both require the Catalog default branch;
forks, other refs and untrusted workflow completions cannot reach credentials.

Result collection runs immediately after native checks, before any current-source
plan or sender credential use. A result-only run skips discovery and reconciliation.
When collection and publication controls are both selected, each executes once
in sequence with a fresh state-only App token. A failed result mint/read does not
suppress the selected publication plan and observe/reconcile operation; failed
discovery or unavailable publisher credentials cannot suppress the earlier result
read. Failures remain visible as failed steps/jobs. The existing
concurrency group keeps runs serialized with cancellation disabled, while Rust
CAS checkpoints retain the admitted evidence. There is no retry action, fan-out
matrix or second sender. The ordinary publisher has its independent cadence.

All selection, state and HTTP behavior is Rust. Actions supplies only triggers,
the existing state-only App capability and, for authenticated publication controls,
the configured publisher credentials. Each
run writes job summaries and bounded plan/result/sync artifacts for the selected
operations. Those artifacts are observational; the Git ledger remains the durable
authority.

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
| `MATHESIS_LEAN4HUMAN_SYNC_AUTOMATION` | variable | `enabled` opts into delivery reconciliation; `observe` only observes original publication IDs hourly; absent stays off |
| `MATHESIS_LEAN4HUMAN_SYNC_LIMIT` | variable | Automatic run limit, initially `1` |
| `MATHESIS_LEAN4HUMAN_SYNC_MAX_IN_FLIGHT` | variable | In-flight bound, initially `10` |
| `MATHESIS_LEAN4HUMAN_RESULTS_AUTOMATION` | variable | `enabled` opts into automatic public result reads/checkpoints independently of sends; absent stays off |
| `MATHESIS_LEAN4HUMAN_RESULTS_LIMIT` | variable | Original ready publications read per automatic run, `1..100`, default `10` |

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

To collect existing deliveries while sends stay paused, leave
`MATHESIS_LEAN4HUMAN_SYNC_AUTOMATION` off and enable only
`MATHESIS_LEAN4HUMAN_RESULTS_AUTOMATION`. Retain the **original**
`MATHESIS_LEAN4HUMAN_SYNC_SUBJECT` and the existing state-only Core App settings.
The collector neither receives nor requires a publication client ID/secret,
personal token, legacy token, source-reader capability or provider credential.
Changing the configured subject cannot move old publications to a new machine:
Rust requires it to equal the saved ledger subject. To pause collection, disable
only its automation variable; existing observations remain available to the
publisher. Pausing sends similarly preserves result collection.

For one explicit manual public result read/checkpoint, select `read_results=true`,
`result_limit=10` (or another `1..100` bound), and keep `apply=false`. That dispatch
is collector-only regardless of `mode`. To checkpoint authenticated publication
observations, select `apply=true, mode=observe` (the default mode), optionally
with the original `identity`. For delivery reconciliation, explicitly select
`apply=true, mode=reconcile` and leave `identity` empty. An unsupported mode or
identity outside observe mode fails before an observe/reconcile command runs. Selecting
`read_results=true` alongside either authorized mode first collects public
results, then performs that bounded publication operation. With both booleans
false, dispatch stays a credential-free local plan even when automation variables
are enabled. The separate `limit` and `max_in_flight` ranges/defaults are unchanged.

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

## Public result readback

`lean4human-sync read-results --apply --limit 10 --report FILE` reads only native
public Lean4Human APIs and immutable public Git files. `--apply` authorizes
checkpointing in the existing private Git ledger; it performs no Lean4Human
mutation and requires no sender client secret or legacy/personal token. The
configured original `MATHESIS_LEAN4HUMAN_SYNC_SUBJECT` and state-only App still
identify the existing ledger. The existing sync workflow invokes this exact Rust
command through the independently controlled periodic/manual result path above.
Result collection does not activate the sender or request new submissions.

It enumerates saved ready publication records, including missing/changed current
sources, and uses their **original** package, exact serialized request and bound
publication response. A later unbound error body cannot replace the last bound
publication response (`publicationReceiptPath`, with the old `receiptPath` as a
compatibility fallback). The reader preserves every original artifact and never
needs current discovery or a model to reconnect a late result.

The published source inspected for the reader was Lean4Human commit
`6a0f2da94ef142aa74aecb4eca7323b4300d2c57`, `api/src/proof-openapi.json` and
`api/src/proofs.rs`. Existing interfaces are:

- `GET /api/v1/problems/{problemId}`: original problem ID, repository numeric ID
  (JSON string), target `{id,digest,baselineSha,sourcePath,proofPath}`, statement
  bytes and receiver status.
- `GET /api/v1/problems/{problemId}/proofs`: `{status,proofs,nextCursor}`; at most
  50 proof rows per page, continued using `?after={nextCursor}`. Cursor is the
  last proofSha, strictly ascending. Status is `unproved`, `proved` or `disproved`.
- Original baseline raw Git `lean/targets.json` and `Target.lean`, checked against
  the saved target digest, exact full-file bytes and declared environment.

Anonymous reads on 2026-12-09 of
`L4H-20261209-131853-0B99-ChammamCauchyPositivityAttainment` and its proofs returned
a bound ready target and `unproved`/empty history. This demonstrates the public
read interface; it is not a Mathesis delivery, source verification or solution.

The reader pins the problem/repository/target/baseline to the original sender
ready evidence, or establishes that binding from the first complete public
readback of a known bound ready publication. It rechecks the same binding on
later reads and compares registry environment pins. Wrong identity, original
request/package/response digest, target, baseline, source bytes or environment
cannot become a complete observation. Status must agree across pages and both
problem reads surrounding history. Reads are bounded to 100 pages, 2 MiB per
response and 16 MiB total, with a 32-MiB published result-index bound. Repeated/nonadvancing cursors, missing pages, status
races, malformed/partial responses and transport errors preserve the previous
complete observation and mark the latest read `unavailable_or_mismatched`.
They do not mean withdrawal or proof regression. The native API has no snapshot
token: a complete traversal is not an atomic database snapshot. A concurrent
insert below a cursor may appear only on the next read; every read starts at the
first page again. Raw returned response bytes
remain in a content-addressed incomplete attempt artifact; a transport failure
without a body cannot supply bytes to retain.

Every complete observation retains exact public GET response bytes as base64,
URL, length and SHA-256, plus original request and publication response bytes.
Artifacts use the existing immutable `lean4human-sync/receipts/{sha256}.json`
namespace and CAS index; no database, proof queue or second delivery adapter is
added. Identical repeat reads produce the same observation digest; late proofs
or attribution produce a new immutable observation for the same original source
version. A failed Git checkpoint retains the original reads and binding for
ordinary reconciliation.

Only the GET-based `observe` and `read-results` commands opt into observation
checkpoint retries. After a definite rejected non-force ref update, they may
commit the already collected bytes on one verified descendant commit if every
intervening change is outside `lean4human-sync/`. The held index and immutable
evidence must remain unchanged, and at most three commit attempts are made.
For both observation and existing-ID intake receipts, a run of 2 to 60 commits
is eligible only when all changes are new `prepared-checks/<64 hex digits>.json`
files. The complete comparison and each commit are read individually. Empty
or potentially truncated file lists, edits, removals and renames are refused.
Same-namespace changes, uncertain outcomes, other ref errors and any other
multi-commit histories stop for reconciliation. Publication, recovery/adoption and paid job or
capacity transitions retain their existing checkpoint policy.

A definite rejected ref update is GitHub's HTTP 422 on the non-force `PATCH` with
the message `Update is not a fast forward` or `Reference cannot be updated`. The
second is what GitHub returns while another update of the same ref is in
progress or has just landed. If the fresh read shows the ref did not move, the
refused update is offered again to the same parent; otherwise the rules above
apply to the advanced branch. Both cases share the three-attempt budget.

The ordinary publisher's job transitions share that ledger branch and do not read
or write `lean4human-sync/`. After a definite rejected non-force ref update, a job
transition may pass up to 60 intervening commits when the endpoint trees differ
only under `lean4human-sync/` and every intervening commit, read individually
through GitHub's commit endpoint, lists fewer than 300 files, all under that
prefix. A job or statement-check file that changed inside the range, including
one changed and restored, an incomplete commit list or a longer history still
stops for reconciliation. The single-commit rule for statement-check appends is
unchanged.

The ordinary prepared-data publisher projects the saved observations to Catalog
and Pages as `lean4human-results-index.json`. The existing hourly publisher starts
at minute 23, so a scheduled minute-47 checkpoint is eligible for the next checked
publication about 36 minutes later, plus normal runner/build/publication time.
Only a successful existing checked publication updates the public index; failed
publication leaves the durable checkpoint for the next successful run. The
collector writes private state only and never dispatches the publisher. Its
completion is not a publisher trigger, so this adds no event-trigger cycle or
model/proof pipeline. Core's separate HTTPS consumer reads that published index.
The index wire schema remains
`mathesis.lean4human-results-index.v1`. `lean4human_sync::results::validate_projection`
is the deterministic executable consumer validator, and
`tests/fixtures/lean4human-results-index.json` is an exact executable output
fixture (synthetic teaching identity, not a production receipt). The validator
checks exact envelope fields/digests and replays the original public response
bytes through the same target/history validator without network or model calls.

The exact index has `{schema,destination,entries,remote_mutations:0}`.
Each entry has `{observation_sha256,observation,last_read_state,last_checked_at}`.
`last_checked_at` is Unix seconds; read state is `complete` or
`unavailable_or_mismatched`. The observation digest hashes sorted compact JSON,
not its pretty file representation. The observation has exactly:

- `schema: mathesis.lean4human-result-observation.v1`;
- `origin`: `{identity,work,version,archive_sha256,source,repository,target,
  package_sha256,request_sha256,request_base64,entry_fingerprint,catalog_revision,
  subject,idempotency_key,publication_id,publication_receipt}`. Source, repository
  and target are the original prepared-package objects; preprint source includes
  its complete original release/selection binding. The request digest hashes the
  decoded exact request bytes. `publication_receipt` is `{sha256,base64}` of the
  exact original bound response. Catalog revision can be null for old local
  snapshots; otherwise it is a full original Git SHA.
- `receiver`: `{problem_id,repository_id,repository_url,target_id,target_sha256,
  baseline_sha,source_path,proof_path,environment}`. Repository ID is the original
  numeric string. Environment is the exact declaration in the baseline registry,
  checked against the original prepared environment; this is not a new kernel run.
- `reported_status`, the complete `proofs` array, and ordered `evidence`, each
  `{url,sha256,bytes,base64}`. Native proof rows retain verdict, proofSha/proofUrl,
  runId/runAttempt/runUrl, pullRequestNumber/pullRequestUrl, optional
  trureturingRevision/pullRequestCreatedAt and nullable author `{githubId,login}`.
  Missing attribution stays null and may be filled by later receiver reads.
- `evidence_kind: receiver_public_report`, `kernel_receipt: null`,
  `mathesis_proof_admission: false`, `mathesis_credit: false`.

These verdicts and authors are **receiver reports**. The APIs expose proof commit
URLs, run/attempt and PR citations, author IDs/logins, and original target/baseline
Git files. They do not expose the internal archived kernel receipt, its signature
or full verification inputs through these endpoints. Catalog does not invent or
infer those hidden receipts, equate a public status to Mathesis proof admission,
or mint/reassign contribution credit. Native receiver semantics remain authoritative.

The admitted Core/SDK source
`766fcbd2202f6e90c293e60238fffcee10d1747e` implements the external-result consumer
through the existing Rust source-sync/worker transport, configured by the distinct
HTTPS `WISHPOOL_LEAN4HUMAN_RESULTS_INDEX_URL`, with bounded response parsing and
the validation above. This source pin does not establish a deployed consumer. Rejoin the entire `origin` to Core's own original prepared source,
release/version/resources/digests and target/environment; a current/new source
must not substitute for an older origin. A known delivery's problem/repository/
target/baseline/publication/machine identity is immutable. Deduplicate observations
by original identity plus observation digest, and proof reports by original
receiver binding plus proofSha; update late native attribution without duplicating
credit. Keep observation history and last-read uncertainty separately from the
receiver's reported status. Unknown/mismatched source or delivery identity is a
quarantined public report, never an automatic proof/credit write. Store the raw
evidence or immutable references and hashes durably, and present this as external
receiver progress on the original research release. Existing proof admission and
credit routes require their own original evidence. Compatible Core deployment,
configuration and checked Catalog/Pages publication remain caller-owned live
prerequisites; local bridge acceptance never supplies a production receipt.
