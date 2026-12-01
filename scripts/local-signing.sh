#!/bin/sh
# Sténo's local signing identity (self-signed certificate in the login keychain).
#
# Without an Apple developer account, the app used to be signed "ad hoc": macOS then identifies
# the app by the exact hash of the binary, which changes with every build, and asks again for
# microphone, system audio, accessibility and calendar access after each update. Signed with a
# stable certificate, the app keeps the same identity across versions and permissions are kept.
#
# The certificate is created once, on this Mac, and is only used to sign apps built here
# (it never leaves the keychain). To remove it: Keychain Access →
# "Steno Local Signing 2" → Delete.
#
# Trade-off: macOS grants Sténo's permissions to any app with Sténo's identifier signed with
# this key. So no program may use the key silently: it is imported without pre-authorizing
# `codesign` (`-T`), and macOS asks for access to the key at each signing, that is at each
# install or update. Answer "Allow", never "Always Allow".
#
# Identities created before that ("Steno Local Signing", imported with codesign pre-authorized
# by `-T`; install.sh refuses to run a signing script that still does it) are replaced: any program of the user could sign with them without a prompt. The old one is
# deleted, and so are the permissions macOS recorded for its certificate (`tccutil reset`):
# macOS asks for them once more.
#
# Prints the identity name to use with `codesign -s`, or fails (ad hoc signing then takes
# over). Messages for the user go to stderr.
set -eu
NAME="Steno Local Signing 2"
OLD_NAME="Steno Local Signing"
BUNDLE_ID="app.getsteno.steno"
KEYCHAIN="$HOME/Library/Keychains/login.keychain-db"

# `find-certificate -c` matches a substring: "Steno Local Signing" would also find the new one.
has_identity() {
  security find-certificate -a -c "$1" "$KEYCHAIN" 2>/dev/null | grep -q "\"labl\"<blob>=\"$1\""
}

if has_identity "$OLD_NAME"; then
  # The exact name: `delete-identity -c` matches a substring as well, so look up the hash.
  for HASH in $(security find-certificate -a -c "$OLD_NAME" -Z "$KEYCHAIN" 2>/dev/null \
    | awk -v n="\"labl\"<blob>=\"$OLD_NAME\"" '/^SHA-1 hash:/ { h = $3 } index($0, n) { print h }'); do
    security delete-identity -Z "$HASH" "$KEYCHAIN" >/dev/null 2>&1 \
      || security delete-certificate -Z "$HASH" "$KEYCHAIN" >/dev/null 2>&1 || true
  done
  if has_identity "$OLD_NAME"; then
    echo "Could not delete the old \"$OLD_NAME\" identity: delete it in Keychain Access." >&2
  else
    echo "Old signing identity \"$OLD_NAME\" deleted (any program could sign with it)." >&2
  fi
  # Permissions recorded for the old certificate: an app signed with the old key would still
  # get them. macOS asks again for the microphone, system audio, calendars and accessibility.
  if tccutil reset All "$BUNDLE_ID" >/dev/null 2>&1; then
    echo "macOS permissions of Sténo reset: grant them again at the next launch." >&2
  else
    echo "Could not reset Sténo's macOS permissions: run \`tccutil reset All $BUNDLE_ID\`." >&2
  fi
fi

if has_identity "$NAME"; then
  echo "macOS will ask to let codesign use the \"$NAME\" key: choose \"Allow\", not \"Always Allow\"." >&2
  echo "$NAME"
  exit 0
fi

TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
cat > "$TMP/cert.cnf" <<CNF
[req]
distinguished_name = dn
x509_extensions = ext
prompt = no
[dn]
CN = $NAME
[ext]
basicConstraints = critical, CA:false
keyUsage = critical, digitalSignature
extendedKeyUsage = critical, codeSigning
CNF
/usr/bin/openssl req -x509 -newkey rsa:2048 -nodes -days 3650 \
  -config "$TMP/cert.cnf" -keyout "$TMP/key.pem" -out "$TMP/cert.pem" >/dev/null 2>&1
PASS=$(/usr/bin/openssl rand -hex 16)
/usr/bin/openssl pkcs12 -export -inkey "$TMP/key.pem" -in "$TMP/cert.pem" \
  -name "$NAME" -out "$TMP/identity.p12" -passout "pass:$PASS" >/dev/null 2>&1
# No `-T`: no application may use the key without asking (see the top of this file).
security import "$TMP/identity.p12" -k "$KEYCHAIN" -P "$PASS" >/dev/null
echo "Local signing identity created: $NAME (login keychain)." >&2
echo "macOS will ask to let codesign use this key: choose \"Allow\", not \"Always Allow\"." >&2
echo "$NAME"
