#!/usr/bin/env bash
# Failure modes of scripts/check-migrations.sh.
#
# The checker finds migrations relative to its own path, so each case copies
# it into a throwaway tree. The real crates/db/migrations.sha256 is never
# read or written. CI already runs the checker on that manifest; these cases
# are what that happy path cannot see: duplicate versions, edited or deleted
# releases, and an --update that would rewrite history.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SRC="$ROOT/scripts/check-migrations.sh"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

failures=0
LAST_OUT=""
LAST_CODE=0

pass() { printf 'ok  %s\n' "$1"; }

fail() {
  printf 'FAIL %s\n' "$1" >&2
  if [ -n "$LAST_OUT" ]; then
    printf '%s\n' "$LAST_OUT" >&2
  fi
  failures=$((failures + 1))
}

sha256_of() {
  sha256sum "$1" | cut -d' ' -f1
}

new_tree() {
  local dir="$WORK/$1"
  mkdir -p "$dir/scripts" "$dir/crates/db/migrations"
  cp "$SRC" "$dir/scripts/check-migrations.sh"
  chmod +x "$dir/scripts/check-migrations.sh"
  printf '%s' "$dir"
}

add_sql() {
  local dir="$1" name="$2" body="$3"
  printf '%s\n' "$body" > "$dir/crates/db/migrations/$name"
}

manifest_line() {
  local dir="$1" name="$2"
  printf '%s  %s\n' "$(sha256_of "$dir/crates/db/migrations/$name")" "$name"
}

write_manifest() {
  local dir="$1"
  shift
  : > "$dir/crates/db/migrations.sha256"
  local name
  for name in "$@"; do
    manifest_line "$dir" "$name" >> "$dir/crates/db/migrations.sha256"
  done
}

run_check() {
  local dir="$1"
  shift
  set +e
  LAST_OUT="$("$dir/scripts/check-migrations.sh" "$@" 2>&1)"
  LAST_CODE=$?
  set -e
}

expect_ok() {
  local name="$1" dir="$2"
  shift 2
  run_check "$dir" "$@"
  if [ "$LAST_CODE" -ne 0 ]; then
    fail "$name (exit $LAST_CODE)"
    return
  fi
  pass "$name"
}

expect_fail() {
  local name="$1" dir="$2" pattern="$3"
  shift 3
  run_check "$dir" "$@"
  if [ "$LAST_CODE" -eq 0 ]; then
    fail "$name (expected failure)"
    return
  fi
  if ! printf '%s\n' "$LAST_OUT" | grep -F -q -- "$pattern"; then
    fail "$name (output missing: $pattern)"
    return
  fi
  pass "$name"
}

# --- unique versions and a matching manifest pass ---------------------------
tree="$(new_tree happy)"
add_sql "$tree" "20260101120000_add_alpha.sql" "select 1;"
add_sql "$tree" "20260101120001_add_beta.sql" "select 2;"
write_manifest "$tree" "20260101120000_add_alpha.sql" "20260101120001_add_beta.sql"
expect_ok "unique versions pass" "$tree"
printf '%s\n' "$LAST_OUT" | grep -F -q "2 migrations OK" || fail "unique versions pass (count)"

# A shorter version must not be treated as a duplicate of a longer one.
tree="$(new_tree prefix-versions)"
add_sql "$tree" "10_short.sql" "select 1;"
add_sql "$tree" "100_longer.sql" "select 2;"
write_manifest "$tree" "10_short.sql" "100_longer.sql"
expect_ok "version prefix is not a duplicate" "$tree"
if printf '%s\n' "$LAST_OUT" | grep -F -q "Duplicate"; then
  fail "version prefix is not a duplicate (false duplicate)"
fi

# Comments and blank lines in the manifest are not entries.
tree="$(new_tree comments)"
add_sql "$tree" "20260101120000_add_alpha.sql" "select 1;"
{
  printf '# released\n\n'
  manifest_line "$tree" "20260101120000_add_alpha.sql"
  printf '\n'
} > "$tree/crates/db/migrations.sha256"
expect_ok "comments and blank lines are ignored" "$tree"

# --- failures that the live manifest cannot produce -------------------------
tree="$(new_tree duplicate)"
add_sql "$tree" "20260101120000_add_alpha.sql" "select 1;"
add_sql "$tree" "20260101120000_add_beta.sql" "select 2;"
write_manifest "$tree" "20260101120000_add_alpha.sql" "20260101120000_add_beta.sql"
expect_fail "duplicate version fails" "$tree" "Duplicate migration version 20260101120000"
printf '%s\n' "$LAST_OUT" | grep -F -q "20260101120000_add_alpha.sql" || fail "duplicate names alpha"
printf '%s\n' "$LAST_OUT" | grep -F -q "20260101120000_add_beta.sql" || fail "duplicate names beta"

tree="$(new_tree edited)"
add_sql "$tree" "20260101120000_add_alpha.sql" "select 1;"
write_manifest "$tree" "20260101120000_add_alpha.sql"
before="$(cat "$tree/crates/db/migrations.sha256")"
add_sql "$tree" "20260101120000_add_alpha.sql" "select 1; -- edited"
expect_fail "edited release fails" "$tree" "has been modified"
printf '%s\n' "$LAST_OUT" | grep -F -q "$(sha256_of "$tree/crates/db/migrations/20260101120000_add_alpha.sql")" \
  || fail "edited release fails (actual hash)"
[ "$(cat "$tree/crates/db/migrations.sha256")" = "$before" ] || fail "failed check rewrote the manifest"

tree="$(new_tree deleted)"
add_sql "$tree" "20260101120000_add_alpha.sql" "select 1;"
write_manifest "$tree" "20260101120000_add_alpha.sql"
rm "$tree/crates/db/migrations/20260101120000_add_alpha.sql"
expect_fail "deleted release fails" "$tree" "deleted or renamed"

tree="$(new_tree unlisted)"
add_sql "$tree" "20260101120000_add_alpha.sql" "select 1;"
add_sql "$tree" "20260101120001_add_beta.sql" "select 2;"
write_manifest "$tree" "20260101120000_add_alpha.sql"
before="$(sha256_of "$tree/crates/db/migrations.sha256")"
expect_fail "unlisted migration fails" "$tree" "missing from"
[ "$(sha256_of "$tree/crates/db/migrations.sha256")" = "$before" ] || fail "check mode changed the manifest"

tree="$(new_tree bad-name)"
add_sql "$tree" "not_a_migration.sql" "select 1;"
: > "$tree/crates/db/migrations.sha256"
expect_fail "bad filename fails" "$tree" "Invalid migration filename"

tree="$(new_tree bad-line)"
add_sql "$tree" "20260101120000_add_alpha.sql" "select 1;"
printf 'not-a-sha  20260101120000_add_alpha.sql\n' > "$tree/crates/db/migrations.sha256"
expect_fail "malformed manifest line fails" "$tree" "malformed line"

tree="$(new_tree uppercase-sha)"
add_sql "$tree" "20260101120000_add_alpha.sql" "select 1;"
hash="$(sha256_of "$tree/crates/db/migrations/20260101120000_add_alpha.sql" | tr 'a-f' 'A-F')"
printf '%s  %s\n' "$hash" "20260101120000_add_alpha.sql" > "$tree/crates/db/migrations.sha256"
expect_fail "uppercase hash fails" "$tree" "malformed line"

tree="$(new_tree listed-twice)"
add_sql "$tree" "20260101120000_add_alpha.sql" "select 1;"
line="$(manifest_line "$tree" "20260101120000_add_alpha.sql")"
printf '%s\n%s\n' "$line" "$line" > "$tree/crates/db/migrations.sha256"
expect_fail "duplicate manifest entry fails" "$tree" "listed more than once"

# Several problems are reported together, not just the first one.
tree="$(new_tree several)"
add_sql "$tree" "20260101120000_add_alpha.sql" "select 1;"
add_sql "$tree" "20260101120000_add_beta.sql" "select 2;"
write_manifest "$tree" "20260101120000_add_alpha.sql" "20260101120000_add_beta.sql"
add_sql "$tree" "20260101120000_add_alpha.sql" "select 9;"
expect_fail "duplicate and edit are both reported" "$tree" "Duplicate migration version"
printf '%s\n' "$LAST_OUT" | grep -F -q "has been modified" || fail "duplicate and edit are both reported (edit)"

# --- --update appends and does not rewrite ----------------------------------
tree="$(new_tree update)"
add_sql "$tree" "20260101120000_add_alpha.sql" "select 1;"
add_sql "$tree" "20260101120001_add_beta.sql" "select 2;"
# No trailing newline, so the append path has to add one.
alpha="$(manifest_line "$tree" "20260101120000_add_alpha.sql")"
printf '%s' "${alpha%$'\n'}" > "$tree/crates/db/migrations.sha256"
expect_ok "update appends the new migration" "$tree" --update
manifest="$(cat "$tree/crates/db/migrations.sha256")"
first="${manifest%%$'\n'*}"
[ "$first" = "${alpha%$'\n'}" ] || fail "update rewrote the existing entry"
printf '%s\n' "$manifest" | grep -F -q "20260101120001_add_beta.sql" || fail "update did not append beta"
expect_ok "updated manifest passes a second check" "$tree"
expect_ok "second update is a no-op" "$tree" --update
[ "$(cat "$tree/crates/db/migrations.sha256")" = "$manifest" ] || fail "second update changed the manifest"

tree="$(new_tree update-keeps-hash)"
add_sql "$tree" "20260101120000_add_alpha.sql" "select 1;"
add_sql "$tree" "20260101120001_add_beta.sql" "select 2;"
write_manifest "$tree" "20260101120000_add_alpha.sql"
released="$(cat "$tree/crates/db/migrations.sha256")"
add_sql "$tree" "20260101120000_add_alpha.sql" "select 1; -- edited"
expect_fail "update does not refresh an edited release" "$tree" "has been modified" --update
[ "$(cat "$tree/crates/db/migrations.sha256")" = "$released" ] || fail "update rewrote an edited release"
if printf '%s\n' "$LAST_OUT" | grep -F -q "20260101120001_add_beta.sql"; then
  fail "update listed a new file after an edit"
fi

tree="$(new_tree update-blocked)"
add_sql "$tree" "20260101120000_add_alpha.sql" "select 1;"
add_sql "$tree" "20260101120000_add_beta.sql" "select 2;"
: > "$tree/crates/db/migrations.sha256"
expect_fail "update refuses while versions collide" "$tree" "Not updating" --update
[ ! -s "$tree/crates/db/migrations.sha256" ] || fail "refused update still wrote the manifest"

tree="$(new_tree unknown-arg)"
add_sql "$tree" "20260101120000_add_alpha.sql" "select 1;"
write_manifest "$tree" "20260101120000_add_alpha.sql"
run_check "$tree" --nope
if [ "$LAST_CODE" -eq 2 ] && printf '%s\n' "$LAST_OUT" | grep -F -q "Unknown argument"; then
  pass "unknown argument exits 2"
else
  fail "unknown argument exits 2 (exit $LAST_CODE)"
fi

if [ "$failures" -ne 0 ]; then
  printf '%s check-migrations failure mode(s) failed\n' "$failures" >&2
  exit 1
fi

printf 'check-migrations failure modes passed\n'
