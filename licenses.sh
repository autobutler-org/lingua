#!/usr/bin/env bash
# Print the license texts of every crate linked into a release binary. Run by `make licenses`.
set -euo pipefail
cd "$(dirname "$0")"

crates=$(for target in x86_64-unknown-linux-musl aarch64-unknown-linux-musl aarch64-apple-darwin; do
	cargo tree --locked -p lingua -e normal --target "$target" --prefix none --format '{p}'
done | awk '$1 != "lingua" { print $1 "-" substr($2, 2) }' | LC_ALL=C sort -u)

echo "The lingua compiler is CC0-1.0 (see LICENSE). Its executable contains the crates below."
for crate in $crates; do
	dir=$(find "${CARGO_HOME:-$HOME/.cargo}/registry/src" -mindepth 2 -maxdepth 2 -name "$crate" | head -n 1)
	if [ -z "$dir" ]; then
		echo "error: the source of $crate is missing; run \`cargo fetch --locked\`" >&2
		exit 1
	fi
	find "$dir" -iname 'license*' -type f | LC_ALL=C sort | while read -r file; do
		# A crate under a choice of licenses is used under MIT
		case "$file" in *-APACHE | *-ISC) [ -e "${file%-*}-MIT" ] && continue ;; esac
		# No version, so an upgrade changes this file only when a license changes
		printf '\n%s\n%s: %s\n\n' "$(printf '=%.0s' {1..80})" "${crate%-*}" "${file#"$dir"/}"
		tr -d '\r' < "$file"
	done
done
