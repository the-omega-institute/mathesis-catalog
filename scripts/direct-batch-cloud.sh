#!/usr/bin/env bash
# Scheduled cloud run of the direct preparation pipeline.
#
# Clones the public Core and formalization repositories beside the catalog
# when absent, bootstraps the pinned Lean toolchain and Mathlib cache when absent, builds
# the proof harness and this control binary, merges the latest catalog
# (works.json) from main, prepares every accepted paper whose bank is absent
# or bound to an older edition (`--works pending`), and pushes the changed
# prepared-batch/ files to $BRANCH. All preparation, checking, retry and export
# behaviour is the Rust `paper-pipeline direct-run`; this file only installs
# its inputs and records its output.
set -euo pipefail

CATALOG=${CATALOG:-$(cd "$(dirname "$0")/.." && pwd)}
BASE=$(dirname "$CATALOG")
CORE=${CORE:-$BASE/mathesis}
FORMALIZATION=${FORMALIZATION:-$BASE/mathesis-formalization}
WORK=${WORK:-$HOME/direct-batch}
LEAN_WS=${LEAN_WS:-$WORK/lean-ws}
BRANCH=${BRANCH:-claude/happy-pasteur-y39fcf}
PARALLEL=${PARALLEL:-3}
LEAN=v4.35.0
TOOLCHAIN=${TOOLCHAIN:-$HOME/.elan/toolchains/leanprover--lean4---$LEAN}

step() { printf '%s %s\n' "$(date -u +%H:%M:%S)" "$*" >&2; }
retry() { local n; for n in 1 2 3 4; do "$@" && return 0; sleep $((n * 10)); done; return 1; }
mkdir -p "$WORK"

# The public Core and formalization repositories are read only: clone them
# anonymously beside the catalog when absent, otherwise bring them current.
for repo in "$CORE" "$FORMALIZATION"; do
  if [ -d "$repo/.git" ]; then
    git -C "$repo" pull -q --ff-only || step "could not update $repo; using it as is"
  else
    step "cloning $(basename "$repo")"
    retry git clone -q --depth 1 "https://github.com/the-omega-institute/$(basename "$repo")" "$repo"
  fi
done

if [ ! -x "$TOOLCHAIN/bin/lean" ]; then
  step "installing Lean $LEAN"
  command -v zstd >/dev/null || { apt-get update -q >/dev/null && apt-get install -y -q zstd >/dev/null; }
  mkdir -p "$(dirname "$TOOLCHAIN")"
  retry curl -sSfL -o "$WORK/lean.tar.zst" \
    "https://github.com/leanprover/lean4/releases/download/$LEAN/lean-${LEAN#v}-linux.tar.zst"
  tar --use-compress-program=zstd -xf "$WORK/lean.tar.zst" -C "$(dirname "$TOOLCHAIN")"
  mv "$(dirname "$TOOLCHAIN")/lean-${LEAN#v}-linux" "$TOOLCHAIN"
  rm "$WORK/lean.tar.zst"
fi
export PATH="$WORK/target/release:$TOOLCHAIN/bin:$PATH"

step "preparing the pinned Mathlib workspace"
mkdir -p "$LEAN_WS"
for f in lakefile.toml lean-toolchain lake-manifest.json; do
  cmp -s "$FORMALIZATION/ci/mathlib/$f" "$LEAN_WS/$f" || cp "$FORMALIZATION/ci/mathlib/$f" "$LEAN_WS/$f"
done
(cd "$LEAN_WS" && retry lake exe cache get >/dev/null)
# A cold page cache makes the first elaborations miss their deadline.
find "$LEAN_WS/.lake" -name '*.olean' -print0 | xargs -0 cat >/dev/null

step "building the proof harness and the control binary"
cargo build -q --release --locked --manifest-path "$CORE/sdk/proof-harness/Cargo.toml" --target-dir "$WORK/target"
cargo build -q --release --locked --manifest-path "$CATALOG/Cargo.toml" --target-dir "$WORK/target"
export MATHESIS_PROOF_HARNESS_BINARY="$WORK/target/release/mathesis-proof-harness"

step "merging the latest catalog"
cd "$CATALOG"
retry git fetch -q origin "+refs/heads/main:refs/remotes/origin/main" \
  "+refs/heads/$BRANCH:refs/remotes/origin/$BRANCH"
git checkout -q -B "$BRANCH" "origin/$BRANCH"
git merge -q --no-edit origin/main

step "preparing pending works"
mathesis-catalog-control paper-pipeline direct-run --root "$CATALOG" --state "$WORK/state" \
  --registry "$FORMALIZATION/index/paper-targets.json" --workspace "$LEAN_WS" \
  --works pending --parallel "$PARALLEL" ${LIMIT:+--limit "$LIMIT"} | tee "$WORK/run.json"

git add prepared-batch
if ! git diff --cached --quiet; then
  git commit -q -m "Prepare newly accepted papers into the direct bank" \
    -m "Co-Authored-By: Claude <noreply@anthropic.com>"
fi
push() {
  git push -q origin "HEAD:$BRANCH" && return 0
  git fetch -q origin "+refs/heads/$BRANCH:refs/remotes/origin/$BRANCH" && git merge -q --no-edit "origin/$BRANCH"
  return 1
}
retry push

# Deliver the banks to main through a pull request. A delivery that changes
# only prepared-batch/ is data the publisher re-verifies and no CI covers, so
# it is merged at once; anything else waits for its CI and a manual merge.
REPO=${REPO:-the-omega-institute/mathesis-catalog}
retry git fetch -q origin "+refs/heads/main:refs/remotes/origin/main"
changed=$(git diff --name-only origin/main...HEAD)
if [ -n "$changed" ]; then
  pr=$(gh api "repos/$REPO/pulls?head=${REPO%%/*}:$BRANCH&base=main&state=open" --jq '.[0].number // empty')
  if [ -z "$pr" ]; then
    pr=$(gh api "repos/$REPO/pulls" -f title="Prepare newly accepted papers into the direct bank" \
      -f head="$BRANCH" -f base=main --jq .number -f body="Banks of newly accepted or revised papers from the scheduled direct preparation run (\`direct-run --works pending\`).

$(printf '%s\n' "$changed" | sed 's/^/- /')

🤖 Generated with [Claude Code](https://claude.com/claude-code)")
  fi
  if ! printf '%s\n' "$changed" | grep -qv '^prepared-batch/'; then
    retry gh api -X PUT "repos/$REPO/pulls/$pr/merge" -f merge_method=merge >/dev/null
    step "merged pull request #$pr"
  else
    step "pull request #$pr changes code; it waits for CI and a manual merge"
  fi
fi
step "done: $(git log --oneline -1)"
