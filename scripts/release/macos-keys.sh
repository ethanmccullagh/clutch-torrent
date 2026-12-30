# Sourced by release-build.sh: exports what Tauri needs to sign and notarize the macOS app and
# sign its update package. Asks for each secret once, then keeps it in the login keychain.
keychain_service=clutch-release
forget_keys="To enter the keys again, delete the $keychain_service items in Keychain Access."

# Prints a saved secret; the first time, asks for it with the given question.
secret() { # name, question
  local value
  if ! value=$(security find-generic-password -s "$keychain_service" -a "$1" -w 2> /dev/null); then
    read -r -p "$2 " value < /dev/tty
    # Dragging a file into Terminal types its path, with spaces escaped.
    value=${value//\\ / }
    value=${value%% }
    if [[ -f $value ]]; then value=$(tr -d '\n' < "$value"); fi
    [[ -n $value ]] || die "Nothing entered."
    # Through stdin: an argument would show in the process list.
    printf 'add-generic-password -U -s %s -a %s -w "%s"\n' "$keychain_service" "$1" "$value" | security -i
  fi
  printf %s "$value"
}

identity=$(security find-identity -v -p codesigning | sed -n 's/.*"\(Developer ID Application: .*\)"/\1/p' | head -1)
[[ -n $identity ]] || die "No Developer ID Application certificate in this Mac's keychain."
export APPLE_SIGNING_IDENTITY=$identity
APPLE_TEAM_ID=$(sed 's/.*(\(.*\))$/\1/' <<< "$identity")
APPLE_ID=$(secret apple-id "Apple developer account email:")
APPLE_PASSWORD=$(secret app-password "App-specific password (from account.apple.com):")
TAURI_SIGNING_PRIVATE_KEY=$(secret update-key "Update signing key (drag its file here, or paste it):")
export APPLE_TEAM_ID APPLE_ID APPLE_PASSWORD TAURI_SIGNING_PRIVATE_KEY
export TAURI_SIGNING_PRIVATE_KEY_PASSWORD="" # the key has none
