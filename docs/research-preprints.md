# Independent preprints and author repository access

The existing publisher can opt into `preprint_publication: true`. It uses the
catalog SDK at `publisher.json`'s exact `mathesis_commit`, stages every anonymous
public preprint release and verifies its canonical manifest and selected media.
Preprints are author releases, not accepted papers, DOI registrations or proof
receipts. Private project/member/provider endpoints are not publisher inputs.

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
