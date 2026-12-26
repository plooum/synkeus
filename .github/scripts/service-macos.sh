#!/usr/bin/env bash
# Application et service système de macOS, sur une machine de test. Le serveur
# relais tourne déjà sur 127.0.0.1:8443.
set -uo pipefail
cd "$(dirname "$0")/../.."
server=127.0.0.1:8443
bureau=target/debug/examples/bureau
app=/Applications/Synkeus.app
exe=$app/Contents/MacOS/synkeus
status="/Library/Application Support/Synkeus/status.json"
failed=0

check() { # libellé, commande…
  local what=$1
  shift
  if "$@"; then echo "OK     $what"; else echo "ÉCHEC  $what"; failed=$((failed + 1)); fi
}
wait_for() { # secondes, commande…
  local n=$1
  shift
  while [ "$n" -gt 0 ]; do
    if "$@"; then return 0; fi
    sleep 1
    n=$((n - 1))
  done
  return 1
}
connected() { grep -qs '"status": "connected"' "$status"; }
agent_loaded() { launchctl print "gui/$(id -u)/org.synkeus.agent" > /dev/null 2>&1; }
agent_gone() { ! agent_loaded; }

(cd crates/client && npx --yes @tauri-apps/cli@2 build --ci --debug --bundles app,dmg)
check "image disque construite" test -n "$(ls target/debug/bundle/dmg/*.dmg)"
# « Y » : accepter la licence, comme le ferait une personne.
volume=$(yes | hdiutil attach -nobrowse target/debug/bundle/dmg/*.dmg | sed -n 's|.*\(/Volumes/.*\)|\1|p')
cp -R "$volume/Synkeus.app" /Applications/
hdiutil detach "$volume" > /dev/null
check "signature" codesign --verify --deep "$app"

# Autorisations de confidentialité, qu'une personne accorderait dans les
# Réglages Système.
for service in kTCCServiceScreenCapture kTCCServiceAccessibility kTCCServicePostEvent; do
  sudo sqlite3 "/Library/Application Support/com.apple.TCC/TCC.db" \
    "INSERT OR REPLACE INTO access (service, client, client_type, auth_value, auth_reason, auth_version) VALUES ('$service', 'org.synkeus.client', 0, 2, 4, 1);" \
    || echo "autorisation $service non accordée"
done

check "réglages" "$bureau" "$server" --reglages /tmp/reglages.json
check "installation du service" sudo "$exe" --install-system-service /tmp/reglages.json
check "agent chargé" wait_for 20 agent_loaded
check "service connecté" wait_for 40 connected
cat "$status"
echo
id=$(sed -n 's/.*"id": "\([0-9]*\)".*/\1/p' "$status")

# Le service tourne sous la même identité que l'application : l'ouvrir doit
# quand même montrer sa fenêtre, et une seule.
windows() { ps axww -o command= | grep -cx "$exe"; }
one_window() { [ "$(windows)" -eq 1 ]; }
agent_hidden() { # absent du Dock
  lsappinfo list | grep "pid = $(pgrep -f "$exe --agent" | head -1) " | grep 'type="UIElement"'
}
check "service absent du Dock" agent_hidden
open "$app"
check "application lancée" wait_for 30 one_window
sleep 5
open "$app"
sleep 5
check "une seule application" one_window
check "service toujours absent du Dock" agent_hidden
ps axww -o pid=,command= | grep "[S]ynkeus.app"
lsappinfo list | grep -i -A6 synkeus | grep -i "synkeus\|type="
SYNKEUS_BUREAU_IMAGES="$SYNKEUS_BUREAU_IMAGES/service" "$bureau" "$server" "$id" motdepasse-test
check "contrôle par le service" test $? -eq 0
cat "$status"
echo

check "désinstallation du service" sudo "$exe" --uninstall-system-service
check "agent arrêté" wait_for 20 agent_gone
echo "$failed échec(s)"
[ "$failed" -eq 0 ]
