#!/usr/bin/env bash
# Make the certificates that tests/support/server.rs serves. Needs OpenSSL 3.4 or newer.
# They are valid for 100 years, so this runs again only to change them. The CA's key is
# thrown away, and every certificate is made again with a new one.
set -euo pipefail
cd "$(dirname "$0")"

ca_key=$(mktemp)
trap 'rm -f "$ca_key"' EXIT

key=(-algorithm EC -pkeyopt ec_paramgen_curve:P-256)
openssl genpkey "${key[@]}" -out "$ca_key"
openssl genpkey "${key[@]}" -out key.pem

openssl req -x509 -new -key "$ca_key" -subj "/CN=lingua test CA" -out ca.pem \
	-not_before 20250101000000Z -not_after 21250101000000Z \
	-addext "keyUsage=critical,keyCertSign"

# leaf FILE NOT_AFTER SUBJECT_ALT_NAMES
leaf() {
	openssl req -x509 -new -key key.pem -CA ca.pem -CAkey "$ca_key" -subj "/CN=lingua test" \
		-out "$1" -not_before 20250101000000Z -not_after "$2" \
		-addext "basicConstraints=critical,CA:FALSE" -addext "subjectAltName=$3"
}
leaf localhost.pem 21250101000000Z "DNS:localhost,IP:127.0.0.1"
leaf expired.pem 20250201000000Z "DNS:localhost,IP:127.0.0.1"
leaf other.pem 21250101000000Z "DNS:other.example"
