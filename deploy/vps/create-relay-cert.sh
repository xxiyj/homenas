#!/bin/sh
set -eu
cd "$(dirname "$0")"
domain=${1:?Usage: sh create-relay-cert.sh nas.your-domain.com}
case "$domain" in *[!a-zA-Z0-9.-]*|'') echo 'Invalid DNS hostname' >&2; exit 1;; esac
if [ -e tls/server.key ] || [ -e tls/server.crt ]; then
  echo 'Existing certificate found; refusing to replace the trusted certificate.' >&2
  exit 1
fi
umask 077
mkdir -p tls
openssl req -x509 -newkey rsa:3072 -sha256 -nodes -days 825 \
  -keyout tls/server.key -out tls/server.crt \
  -subj "/CN=$domain" -addext "subjectAltName=DNS:$domain" \
  -addext 'basicConstraints=critical,CA:TRUE'
echo 'Copy only tls/server.crt to Windows as C:/HomeNAS/relay-ca.crt.'
