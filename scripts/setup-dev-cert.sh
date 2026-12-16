#!/usr/bin/env bash
set -euo pipefail

# Creates a local self-signed "Recordit Dev" code-signing certificate in your login Keychain.
# Once created, macOS TCC ties Screen Recording / Camera / Mic permissions to this stable
# certificate + bundle ID instead of each rebuild's ad-hoc binary hash, so you only grant
# permission ONCE and never have to re-grant after rebuilding!

CERT_NAME="Recordit Dev"

if security find-identity -v -p codesigning 2>/dev/null | grep -q "\"$CERT_NAME\""; then
    echo "Certificate '$CERT_NAME' already exists and is valid for code signing."
    exit 0
fi

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

cat > "$TMP_DIR/cert.cfg" <<'EOF'
[ req ]
default_bits       = 2048
distinguished_name = dn
x509_extensions    = codesign
prompt             = no

[ dn ]
CN = Recordit Dev

[ codesign ]
keyUsage = critical, digitalSignature
extendedKeyUsage = critical, codeSigning
basicConstraints = critical, CA:false
EOF

openssl req -x509 -newkey rsa:2048 -nodes \
    -keyout "$TMP_DIR/key.pem" \
    -out "$TMP_DIR/cert.pem" \
    -days 3650 \
    -config "$TMP_DIR/cert.cfg" >/dev/null 2>&1

openssl pkcs12 -export \
    -out "$TMP_DIR/cert.p12" \
    -inkey "$TMP_DIR/key.pem" \
    -in "$TMP_DIR/cert.pem" \
    -passout pass:recordit-dev >/dev/null 2>&1

echo "Importing '$CERT_NAME' into your login keychain..."
security import "$TMP_DIR/cert.p12" \
    -k "$HOME/Library/Keychains/login.keychain-db" \
    -P recordit-dev \
    -T /usr/bin/codesign

echo "Trusting '$CERT_NAME' for code signing (macOS may prompt for your password once)..."
security add-trusted-cert -p codeSign -k "$HOME/Library/Keychains/login.keychain-db" "$TMP_DIR/cert.pem"

echo "Clearing any stale ad-hoc Screen Recording entry for com.recordit.studio..."
tccutil reset ScreenCapture com.recordit.studio || true

echo ""
echo "Done! Verify with: security find-identity -v -p codesigning"
echo "Now run: ./scripts/dev.sh"
