#!/bin/sh
# Makes the certificates the TLS tests use, for a server that exists only in
# the tests. The tests set their own clock, so none of these goes stale.
# The CA's key isn't kept: run it again to change one, and all change.
set -eu
cd "$(dirname "$0")"
work=$(mktemp -d)
trap 'rm -r "$work"' EXIT
new() { openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-256 -out "$1" 2>/dev/null; }

new "$work/ca.key"
openssl req -x509 -new -key "$work/ca.key" -subj "/CN=Kinda test CA" -not_before 20260101000000Z -not_after 20460101000000Z \
    -addext "basicConstraints=critical,CA:TRUE" -outform DER -out ca.der
openssl x509 -inform DER -in ca.der -out "$work/ca.pem"

new "$work/server.key"
openssl pkcs8 -topk8 -nocrypt -in "$work/server.key" -outform DER -out server.key.der
openssl req -new -key "$work/server.key" -subj "/CN=books.test" -out "$work/server.csr"
printf 'subjectAltName=DNS:books.test\nbasicConstraints=CA:FALSE\n' > "$work/ext"
openssl x509 -req -in "$work/server.csr" -CA "$work/ca.pem" -CAkey "$work/ca.key" -extfile "$work/ext" \
    -not_before 20270101000000Z -not_after 20280101000000Z -outform DER -out server.der 2>/dev/null

openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:2048 -out "$work/rsa.key" 2>/dev/null
openssl pkcs8 -topk8 -nocrypt -in "$work/rsa.key" -outform DER -out rsa.key.der
openssl req -new -key "$work/rsa.key" -subj "/CN=books.test" -out "$work/rsa.csr"
openssl x509 -req -in "$work/rsa.csr" -CA "$work/ca.pem" -CAkey "$work/ca.key" -extfile "$work/ext" \
    -not_before 20270101000000Z -not_after 20280101000000Z -outform DER -out rsa.der 2>/dev/null
