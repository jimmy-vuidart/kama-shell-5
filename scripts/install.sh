#!/usr/bin/env bash
# Installs coquille for the current user.
#
#   scripts/install.sh               build and install (or update) everything
#   scripts/install.sh --uninstall   remove everything that was installed
#
# Everything is installed in one go: the programs in the home directory, the
# sessions of the login screen and the system portals, and, when greetd is
# there (its user `greeter`), the login screen of coquille. Nothing is asked
# for: what is missing is added, what exists is updated. greetd is never
# enabled, and its configuration is only written while greetd is not the
# active login manager.
#
# The icons come from the AUR package reversal-icon-theme-git: the script
# says when it is missing, and never installs it.
#
# Root (sudo) is only used for the system files: sessions and portals, and the
# login screen of coquille (programs in /usr/local, where the user `greeter`
# can run them, the polkit rule of the automatic login). Neither the default
# session nor the login manager is changed. PREFIX (default ~/.local) chooses
# where the rest goes.
set -euo pipefail
cd "$(dirname "$0")/.."

prefix="${PREFIX:-$HOME/.local}"
bin="$prefix/bin/coquille"
dock_bin="$prefix/bin/coquille-dock"
dock_watch="$prefix/bin/coquille-dock-watch"
settings_bin="$prefix/bin/coquille-settings"
files_bin="$prefix/bin/coquille-files"
keyring_bin="$prefix/bin/coquille-keyring"
polkit_bin="$prefix/bin/coquille-polkit"
session_bin="$prefix/bin/coquille-session"
entry="$prefix/share/applications/coquille.desktop"
# Named after the windows of the settings screen: their title bar and their
# icon in the dock take its name and its icon.
settings_entry="$prefix/share/applications/coquille-settings.desktop"
files_entry="$prefix/share/applications/coquille-files.desktop"
files_dbus_service="$prefix/share/dbus-1/services/org.freedesktop.impl.portal.desktop.coquille-files.service"
wallpapers_dir="$prefix/share/coquille/wallpapers"
fonts_dir="$prefix/share/fonts/coquille"
gtk4_theme_dir="${XDG_DATA_HOME:-$prefix/share}/coquille/gtk-4.0"
gtk_cleanup_autostart="${XDG_CONFIG_HOME:-$HOME/.config}/autostart/coquille-gtk-cleanup.desktop"
config="${XDG_CONFIG_HOME:-$HOME/.config}/coquille/config.toml"
# Logs of sessions started from the menu or the login screen.
log_dir="${XDG_STATE_HOME:-$HOME/.local/state}/coquille"
# Where display managers look for Wayland sessions.
sessions="${SESSIONS_DIR:-/usr/share/wayland-sessions}"
session_entries=("$sessions/coquille.desktop" "$sessions/coquille-essai.desktop")
# The login screen of coquille (--greeter): its programs, where greeter can
# read them, and its directory (`coquille_config::login`).
greeter_bin_dir="${GREETER_PREFIX:-/usr/local}/bin"
greeter_share="${GREETER_PREFIX:-/usr/local}/share/coquille"
greeter_programs=(coquille coquille-login coquille-login-config coquille-greeter)
login_dir="${LOGIN_DIR:-/var/lib/coquille-login}"
greetd_config="${GREETD_DIR:-/etc/greetd}/config.toml"
login_policy="${POLKIT_ACTIONS_DIR:-/usr/share/polkit-1/actions}/org.coquille.login.policy"
# No PipeWire for the user greeter: see config/greeter-no-audio.conf.
systemd_user_system_dir="${SYSTEMD_USER_DIR:-/etc/systemd/user}"
greeter_audio_units=(pipewire.socket pipewire.service pipewire-pulse.socket pipewire-pulse.service
    wireplumber.service)
# Where xdg-desktop-portal looks for its backends (system-wide only), and for
# the choices of the user among them.
portals="${PORTALS_DIR:-/usr/share/xdg-desktop-portal/portals}"
portal_entry="$portals/coquille.portal"
files_portal_entry="$portals/coquille-files.portal"
screencast_portal_entry="$portals/coquille-screencast.portal"
portals_config="${XDG_CONFIG_HOME:-$HOME/.config}/xdg-desktop-portal/coquille-portals.conf"
# User systemd units for the login session lifecycle (graphical-session.target,
# XDG autostart, and optional clipboard persistence).
systemd_user_dir="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
session_target="$systemd_user_dir/coquille-session.target"
clip_persist_service="$systemd_user_dir/coquille-clip-persist.service"
session_wants_dir="$systemd_user_dir/coquille-session.target.wants"
clip_persist_want="$session_wants_dir/coquille-clip-persist.service"

# Reloads systemd's user manager when its bus is reachable; never fails when
# running in a sandbox or without an active user systemd instance.
reload_systemd_user() {
    if command -v systemctl >/dev/null && systemctl --user show-environment >/dev/null 2>&1; then
        systemctl --user daemon-reload >/dev/null 2>&1 || true
    fi
}

# Runs a command as root unless the directory it writes in is already
# writable (a scratch SESSIONS_DIR or PORTALS_DIR, for trying the script out).
as_root() {
    local target="$1"
    shift
    if [[ -w "$target" || ( ! -e "$target" && -w "$(dirname "$target")" ) ]]; then
        "$@"
    else
        sudo "$@"
    fi
}

do_uninstall=false
case "${1:-}" in
    "") ;;
    --uninstall) do_uninstall=true ;;
    *)
        echo "Usage : scripts/install.sh [--uninstall]" >&2
        exit 2
        ;;
esac

staging=""
cleanup_staging() {
    if [[ -n "${staging:-}" && -d "$staging" ]]; then
        rm -rf -- "$staging"
    fi
}
trap cleanup_staging EXIT

if $do_uninstall; then
    if [[ -e "$greeter_bin_dir/coquille-greeter" ]] && grep -q coquille-greeter "$greetd_config" 2>/dev/null; then
        echo "Refus de désinstaller : greetd utilise encore coquille-greeter ($greetd_config)." >&2
        echo "Rétablissez d'abord GDM (ou un autre greeter), puis restaurez $greetd_config.orig." >&2
        exit 1
    fi
    if [[ -x "$bin" ]]; then
        "$bin" --cleanup-gtk-theme || true
    fi
    # The read access given to Flatpak applications for the GTK4 theme.
    flatpak_overrides="${XDG_DATA_HOME:-$HOME/.local/share}/flatpak/overrides/global"
    if [[ -f "$flatpak_overrides" ]]; then
        sed -i -e '/^filesystems=/{s|xdg-config/gtk-4\.0:ro;||;s|xdg-data/coquille/gtk-4\.0:ro;||}' \
            -e '/^filesystems=$/d' "$flatpak_overrides"
    fi
    rm -f -- "${bin:?}" "${dock_bin:?}" "${dock_watch:?}" "${settings_bin:?}" "${files_bin:?}" \
        "${session_bin:?}" "${keyring_bin:?}" "${polkit_bin:?}" "${entry:?}" "${settings_entry:?}" \
        "${files_entry:?}" "${files_dbus_service:?}" "${portals_config:?}" \
        "${gtk_cleanup_autostart:?}" "${session_target:?}" "${clip_persist_service:?}" \
        "${clip_persist_want:?}"
    rmdir --ignore-fail-on-non-empty "$session_wants_dir" 2>/dev/null || true
    reload_systemd_user
    rm -rf -- "${wallpapers_dir:?}" "${fonts_dir:?}" "${gtk4_theme_dir:?}"
    if command -v fc-cache >/dev/null; then
        fc-cache -f "$prefix/share/fonts" >/dev/null 2>&1 || true
    fi
    for session_entry in "${session_entries[@]}"; do
        if [[ -e "$session_entry" ]]; then
            as_root "$sessions" rm -f -- "${session_entry:?}"
        fi
    done
    if [[ -e "$portal_entry" ]]; then
        as_root "$portals" rm -f -- "${portal_entry:?}"
    fi
    if [[ -e "$files_portal_entry" ]]; then
        as_root "$portals" rm -f -- "${files_portal_entry:?}"
    fi
    if [[ -e "$screencast_portal_entry" ]]; then
        as_root "$portals" rm -f -- "${screencast_portal_entry:?}"
    fi
    if [[ -e "$greeter_bin_dir/coquille-greeter" ]]; then
        for program in "${greeter_programs[@]}"; do
            as_root "$greeter_bin_dir" rm -f -- "${greeter_bin_dir:?}/$program"
        done
        as_root "$greeter_share" rm -rf -- "${greeter_share:?}"
        as_root "$login_policy" rm -f -- "${login_policy:?}"
        for unit in "${greeter_audio_units[@]}"; do
            as_root "$systemd_user_system_dir" rm -f -- \
                "${systemd_user_system_dir:?}/$unit.d/coquille-greeter.conf"
        done
        echo "Restent : $login_dir (apparence et journaux de l'écran de connexion)"
    fi
    echo "coquille est désinstallé."
    echo "Restent, si vous voulez les supprimer : $config et $log_dir"
    echo "(le trousseau y est : keyring.bin, et sa clé scellée keyring.key)"
    exit 0
fi

cargo build --release --locked -p coquille -p coquille-dock -p coquille-settings \
    -p coquille-files -p coquille-keyring -p coquille-polkit -p coquille-login-core \
    -p coquille-login
install -Dm755 target/release/coquille "$bin"
install -Dm755 target/release/coquille-dock "$dock_bin"
install -Dm755 target/release/coquille-settings "$settings_bin"
install -Dm755 target/release/coquille-files "$files_bin"
install -Dm755 target/release/coquille-keyring "$keyring_bin"
install -Dm755 target/release/coquille-polkit "$polkit_bin"
install -Dm755 scripts/coquille-dock-watch "$dock_watch"
install -Dm755 scripts/coquille-session "$session_bin"
mkdir -p "$wallpapers_dir"
if compgen -G "assets/wallpapers/*.png" > /dev/null; then
    install -Dm644 -t "$wallpapers_dir" assets/wallpapers/*.png
fi

# The shell writes in a system font now (Adwaita Sans or Segoe UI, chosen in
# the settings): the Figtree of older installs goes away.
if [ -d "$fonts_dir" ]; then
    rm -rf -- "${fonts_dir:?}"
    if command -v fc-cache >/dev/null; then
        fc-cache -f >/dev/null 2>&1 || true
    fi
fi

# Generate coquille's GTK4 / libadwaita theme from crates/theme. Outside a
# coquille session, ~/.config/gtk-4.0/gtk.css stays untouched so GNOME and
# Plasma remain isolated; inside coquille, it is activated immediately.
XDG_DATA_HOME="${XDG_DATA_HOME:-$prefix/share}" "$bin" --install-gtk-theme
if [[ ":${XDG_CURRENT_DESKTOP:-}:" == *":coquille:"* ]]; then
    gtk4_theme_note="installé et actif dans cette session ($gtk4_theme_dir/coquille.css)"
else
    gtk4_theme_note="installé dans $gtk4_theme_dir/coquille.css (actif uniquement dans coquille, isolé de GNOME/Plasma)"
fi

# Crash-proof isolation guard: if a coquille session ended abruptly, GNOME or
# Plasma clears coquille's import block at Phase 0 before launching any apps.
mkdir -p "$(dirname "$gtk_cleanup_autostart")"
cat >"$gtk_cleanup_autostart" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Isolation du thème GTK4 de coquille
Comment=Retire l'import GTK4 de coquille hors session coquille (GNOME / Plasma)
Exec=$bin --cleanup-gtk-theme
NotShowIn=coquille;
NoDisplay=true
X-GNOME-Autostart-Phase=Initialization
X-KDE-autostart-phase=0
DESKTOP

if [[ ! -e "$config" ]]; then
    install -Dm600 config/config.toml "$config"
    config_note="créée (rôles des écrans : à vérifier)"
else
    config_note="conservée"
fi

# Sandboxed applications reach the shell's portals and fallback portals
# through this file; if the user already has one, only add missing entries.
if [[ ! -e "$portals_config" ]]; then
    install -Dm644 config/coquille-portals.conf "$portals_config"
else
    if ! grep -q '^default=' "$portals_config"; then
        printf '\ndefault=gtk\n' >>"$portals_config"
    fi
    if ! grep -q '^org\.freedesktop\.impl\.portal\.FileChooser=' "$portals_config"; then
        printf '\norg.freedesktop.impl.portal.FileChooser=coquille-files;gtk\n' >>"$portals_config"
    fi
    if ! grep -q '^org\.freedesktop\.impl\.portal\.ScreenCast=' "$portals_config"; then
        sed -i '/^\[preferred\]/a org.freedesktop.impl.portal.ScreenCast=coquille-screencast' "$portals_config"
    fi
fi

# Systemd user target and optional clipboard persistence service for real login
# sessions (never started in nested mode or manual VT runs).
install -Dm644 config/coquille-session.target "$session_target"
install -Dm644 config/coquille-clip-persist.service "$clip_persist_service"
mkdir -p "$session_wants_dir"
ln -sfn ../coquille-clip-persist.service "$clip_persist_want"
reload_systemd_user

# The icons of the shell come from a package, never installed from here.
icons_package=reversal-icon-theme-git
if command -v pacman >/dev/null && pacman -Q "$icons_package" >/dev/null 2>&1; then
    icons_note="paquet $icons_package"
elif compgen -G "/usr/share/icons/Reversal*/index.theme" >/dev/null \
    || compgen -G "${XDG_DATA_HOME:-$HOME/.local/share}/icons/Reversal*/index.theme" >/dev/null \
    || compgen -G "$HOME/.icons/Reversal*/index.theme" >/dev/null; then
    icons_note="Reversal trouvé, hors du paquet $icons_package"
else
    icons_note="ABSENTES : paru -S $icons_package (AUR), sinon le thème d'icônes du système"
fi

# Started from the menu there is no terminal to read: the log goes to a file.
# The dock comes along, as in the real session.
launch() {
    printf '"%s" --backend nested --log-file "%s/coquille.log" --spawn "exec %s" %s' \
        "$bin" "$log_dir" "$dock_watch" "$1"
}

mkdir -p "$(dirname "$entry")"
cat >"$entry" <<DESKTOP
[Desktop Entry]
Type=Application
Name=coquille
GenericName=Compositeur Wayland
Comment=Compositeur Wayland, une fenêtre par écran, imbriqué dans la session actuelle
Exec=$(launch "--role right")
Icon=preferences-desktop-display
Terminal=false
Categories=System;
Actions=three;left;center;right;

[Desktop Action three]
Name=Plein écran, les trois écrans simulés
Exec=$(launch "--fullscreen --three-screens")

[Desktop Action left]
Name=Plein écran, comme écran gauche
Exec=$(launch "--fullscreen --role left")

[Desktop Action center]
Name=Plein écran, comme écran central
Exec=$(launch "--fullscreen --role center")

[Desktop Action right]
Name=Plein écran, comme écran droit
Exec=$(launch "--fullscreen --role right")
DESKTOP

# The settings screen only makes sense inside coquille, where the dock opens
# it; elsewhere it still edits the configuration file.
cat >"$settings_entry" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Paramètres de coquille
GenericName=Paramètres
Comment=Apparence, écrans et dock, mode jeu, clavier
Exec="$settings_bin"
Icon=preferences-system
Terminal=false
Categories=Settings;
StartupWMClass=coquille-settings
DESKTOP

cat >"$files_entry" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Fichiers
GenericName=Gestionnaire de fichiers
Comment=Parcourir et grouper les fichiers locaux, réseau et cloud
Exec="$files_bin" %U
Icon=system-file-manager
Terminal=false
Categories=System;FileTools;FileManager;
MimeType=inode/directory;
StartupWMClass=coquille-files
DESKTOP

mkdir -p "$(dirname "$files_dbus_service")"
cat >"$files_dbus_service" <<SERVICE
[D-BUS Service]
Name=org.freedesktop.impl.portal.desktop.coquille-files
Exec=$files_bin --portal --session
SERVICE

if command -v update-desktop-database >/dev/null; then
    update-desktop-database -q "$(dirname "$entry")" || true
fi

# Sessions of the login screen and system portals: always (re)installed, so
# they follow the session script and the portal files.
{
    # The display managers derived from SDDM (plasmalogin among them) hand
    # Exec to a shell script that runs it unquoted (`exec $@`): quotes would
    # stay part of the program name, and a space would cut it in two. The
    # path is therefore written bare, and must have no blank in it.
    if [[ "$session_bin" =~ [[:space:]] ]]; then
        echo "Le chemin $session_bin contient un espace : l'écran de connexion ne saurait pas le lancer." >&2
        echo "Choisissez un PREFIX sans espace." >&2
        exit 1
    fi
    staging="$(mktemp -d)"
    cat >"$staging/coquille.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=coquille
Comment=Compositeur Wayland, une fenêtre par écran
Exec=$session_bin
DesktopNames=coquille
DESKTOP
    cat >"$staging/coquille-essai.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=coquille (essai, 60 secondes)
Comment=Se ferme tout seul après une minute : pour un premier essai
Exec=$session_bin --exit-after 60
DesktopNames=coquille
DESKTOP
    echo "Ajout de coquille à l'écran de connexion (droits administrateur) :"
    as_root "$sessions" install -Dm644 -t "$sessions" "$staging/coquille.desktop" "$staging/coquille-essai.desktop"
    session_note="installée dans $sessions"
    as_root "$portals" install -Dm644 -t "$portals" config/coquille.portal config/coquille-files.portal config/coquille-screencast.portal
    rm -rf -- "$staging"
    staging=""
}
greeter_user=greeter
if ! getent passwd "$greeter_user" >/dev/null; then
    greeter_note="non installé : greetd absent (sudo pacman -S greetd, puis relancer)"
else
    echo "Installation de l'écran de connexion de coquille (droits administrateur) :"
    staging="$(mktemp -d)"
    install -m755 target/release/coquille target/release/coquille-login \
        target/release/coquille-login-config scripts/coquille-greeter "$staging/"
    as_root "$greeter_bin_dir" install -Dm755 -t "$greeter_bin_dir" \
        "$staging/coquille" "$staging/coquille-login" "$staging/coquille-login-config" \
        "$staging/coquille-greeter"
    # Found by the compositor beside its program (../share/coquille).
    if compgen -G "assets/wallpapers/*.png" > /dev/null; then
        as_root "$greeter_share" install -Dm644 -t "$greeter_share/wallpapers" assets/wallpapers/*.png
    fi
    as_root "$login_policy" install -Dm644 config/org.coquille.login.policy "$login_policy"
    for unit in "${greeter_audio_units[@]}"; do
        as_root "$systemd_user_system_dir" install -Dm644 config/greeter-no-audio.conf \
            "$systemd_user_system_dir/$unit.d/coquille-greeter.conf"
    done
    # appearance/: written by the session of this account; last-session/
    # and log/: by the login screen.
    as_root "$login_dir" install -d -m755 "$login_dir"
    as_root "$login_dir" install -d -m755 -o "$USER" -g "$(id -gn)" "$login_dir/appearance"
    as_root "$login_dir" install -d -m755 -o "$greeter_user" -g "$greeter_user" \
        "$login_dir/last-session" "$login_dir/log"
    if grep -q coquille-greeter "$greetd_config" 2>/dev/null; then
        greetd_note="déjà configuré"
    elif systemctl is-enabled greetd >/dev/null 2>&1; then
        # greetd already serves another greeter: never replaced behind the user's back.
        greetd_note="actif avec un autre greeter, $greetd_config laissé tel quel"
    else
        if [[ -e "$greetd_config" ]]; then
            as_root "$greetd_config" cp -n -- "$greetd_config" "$greetd_config.orig"
        fi
        as_root "$greetd_config" install -Dm644 config/greetd.toml "$greetd_config"
        greetd_note="configuré (l'ancien fichier gardé en config.toml.orig)"
    fi
    # The appearance is left at once, not at the next login.
    if [[ -e "$config" ]]; then
        "$bin" --share-appearance || true
    fi
    rm -rf -- "$staging"
    staging=""
    greeter_note="installé dans $greeter_bin_dir, greetd $greetd_note"
    if systemctl is-enabled greetd >/dev/null 2>&1; then
        greeter_note="$greeter_note, greetd actif"
    else
        greeter_note="$greeter_note ; greetd n'est pas activé (voir docs/developpement.md)"
    fi
fi
if [[ -e "$portal_entry" ]]; then
    portal_note="portail $portal_entry"
else
    portal_note="portail de gnome-keyring en attendant"
fi
if [[ -e "$files_portal_entry" ]]; then
    files_portal_note="portail $files_portal_entry"
else
    files_portal_note="portail gtk en attendant"
fi

if locker_note="$("$bin" --check-locker --config "$config")"; then
    locker_note="commande sélectionnée : $locker_note"
else
    locker_note="indisponible (installer swaylock ou vérifier lock_command)"
fi

cat <<DONE

coquille est installé :
  programme        $bin
  dock             $dock_bin
  paramètres       $settings_bin  (bouton du dock, à côté de la déconnexion)
  fichiers         $files_bin  ($files_portal_note)
  session          $session_bin  (lance aussi le dock, le trousseau, l'agent polkit et le portail fichiers)
  cible systemd    $session_target
  partage d’écran  $screencast_portal_entry
  trousseau        $keyring_bin  ($portal_note)
  agent polkit     $polkit_bin  (mots de passe administrateur)
  menu             $entry
  configuration    $config  ($config_note)
  fonds d'écran    $wallpapers_dir/
  thème GTK4       $gtk4_theme_note
  icônes           $icons_note
  écran de connexion  $session_note
  verrouillage   $locker_note
  connexion coquille  $greeter_note
  journaux         $log_dir/

Dans la session actuelle (fenêtre) :   coquille --three-screens
Sur les vrais écrans, depuis un TTY :  coquille-session --exit-after 60
Quitter : Super+Maj+E (Alt+Maj+E en fenêtre) ou Ctrl+Alt+Retour arrière.
Sans le dock : COQUILLE_NO_DOCK=1 coquille-session
Désinstaller : scripts/install.sh --uninstall
DONE
