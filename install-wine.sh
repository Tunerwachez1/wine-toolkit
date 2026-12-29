#!/usr/bin/env bash
# Wine Toolkit standalone runtime installer.
# Run from the repository as a normal user.
set -euo pipefail

readonly version=11.0-20261015-nvidia
readonly asset="wine-$version.tar.zst"
readonly url="https://github.com/Tunerwachez1/wine-toolkit/releases/download/v$version/$asset"
readonly sha256=c6c8389744da0d3da2012d47b3960f3ffe9b13cdb745794b14f1d08d4207dd9f
readonly repo="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
: "${HOME:?HOME is not set}"
readonly root="$HOME/.local/share/wine-toolkit/standalone"
readonly runtime="$root/releases/$version"
readonly prefix="$root/prefix"
readonly bin="$root/bin"
archive_arg=
dry_run=no
set_default=yes

die() { printf 'ERROR: %s\n' "$*" >&2; exit 1; }
step() { printf '\n[Wine Toolkit] %s\n' "$*"; }
usage() {
    printf 'Usage: bash install-wine.sh [--archive FILE] [--dry-run] [--no-default]\n'
    printf 'Installs the pinned standalone runtime and Rust launcher for the current user.\n'
}
while (( $# )); do
    case "$1" in
        --archive) [[ $# -ge 2 && -n "$2" ]] || die 'Missing archive path'; archive_arg=$2; shift 2 ;;
        --dry-run) dry_run=yes; shift ;;
        --no-default) set_default=no; shift ;;
        --help|-h) usage; exit 0 ;;
        *) die "Unknown option: $1" ;;
    esac
done

printf '\nWine Toolkit / Standalone %s\n' "$version"
printf 'Runtime: %s\nPrefix:  %s\nCommand: %s/wine\n' "$runtime" "$prefix" "$bin"
printf 'Set default Fish Wine: %s\n' "$set_default"
if [[ "$dry_run" == yes ]]; then
    printf 'Archive: %s\nSHA-256: %s\nNo changes made.\n' "${archive_arg:-$url}" "$sha256"
    exit 0
fi
[[ $EUID -ne 0 ]] || die 'Do not use sudo.'
[[ "$(uname -s)" == Linux && "$(uname -m)" == x86_64 ]] || die 'This release targets x86_64 Linux.'
for cmd in cargo rustc cc curl sha256sum tar zstd flock realpath; do
    command -v "$cmd" >/dev/null || die "Missing dependency: $cmd"
done
[[ -f "$repo/wine-cachyos-standalone/Cargo.toml" ]] || die 'Copy this installer into the root of the wine-toolkit repository.'
[[ -z "$archive_arg" || -f "$archive_arg" ]] || die 'Local archive not found.'
umask 077
for dir in "$root" "$root/releases" "$bin"; do
    [[ ! -L "$dir" ]] || die "Refusing symbolic-link directory: $dir"
    mkdir -p -- "$dir"
    [[ -d "$dir" && -O "$dir" ]] || die "Not owned by you: $dir"
done
[[ ! -L "$root/.install.lock" ]] || die 'Unsafe lock path.'
exec 9>"$root/.install.lock"
flock -n 9 || die 'Another standalone installation is in progress.'

# Never replace a different program in this dedicated bin directory.
for name in wine wine-cachyos-standalone; do
    path="$bin/$name"
    if [[ -e "$path" || -L "$path" ]]; then
        [[ -f "$path" && ! -L "$path" && -f "$bin/.wine-toolkit-managed" && ! -L "$bin/.wine-toolkit-managed" ]] ||
            die "Unmanaged file: $path"
        [[ "$(cat "$bin/.wine-toolkit-managed")" == wine-toolkit-standalone-v1 ]] || die "Unknown installation marker"
    fi
done
[[ ! -L "$bin/.wine-toolkit-managed" ]] || die 'Unsafe marker path.'

stage=$(mktemp -d "$root/.install.XXXXXXXX")
trap 'rm -rf -- "$stage"' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
validate_runtime() {
    [[ -x "$1/bin/wine" && -x "$1/bin/wineserver" && -d "$1/lib/wine" ]]
}

if [[ -e "$runtime" || -L "$runtime" ]]; then
    [[ -d "$runtime" && ! -L "$runtime" && -f "$runtime/.wine-toolkit-archive-sha256" && ! -L "$runtime/.wine-toolkit-archive-sha256" ]] ||
        die "Unmanaged runtime already exists: $runtime"
    [[ "$(cat "$runtime/.wine-toolkit-archive-sha256")" == "$sha256" ]] || die 'Existing runtime belongs to a different archive.'
    validate_runtime "$runtime" || die 'Existing runtime is incomplete.'
    step 'Using existing runtime installed from this archive (not re-verifying extracted files).'
else
    if [[ -n "$archive_arg" ]]; then
        archive="$(realpath -- "$archive_arg")"
    else
        step "Downloading $asset"
        archive="$stage/$asset"
        curl --fail --location --show-error --retry 3 --proto '=https' --proto-redir '=https' \
            --progress-bar --output "$archive" "$url"
    fi
    step 'Checking archive SHA-256'
    actual=$(sha256sum < "$archive")
    [[ "${actual%% *}" == "$sha256" ]] || die 'SHA-256 mismatch; refusing extraction.'
    step 'Extracting runtime'
    mkdir -- "$stage/unpacked"
    tar --zstd --extract --file "$archive" --directory "$stage/unpacked" \
        --no-same-owner --no-same-permissions
    # Support either bin/ at the archive root or one top-level release directory.
    candidate=
    if validate_runtime "$stage/unpacked"; then
        candidate="$stage/unpacked"
    else
        shopt -s nullglob
        for dir in "$stage/unpacked/"*; do
            [[ -d "$dir" && ! -L "$dir" ]] || continue
            if validate_runtime "$dir"; then
                [[ -z "$candidate" ]] || die 'Multiple runtime roots found.'
                candidate="$dir"
            fi
        done
        shopt -u nullglob
    fi
    [[ -n "$candidate" ]] || die 'Archive layout is not supported (missing bin/wine, bin/wineserver or lib/wine).'
    printf '%s\n' "$sha256" > "$candidate/.wine-toolkit-archive-sha256"
    mv -T -- "$candidate" "$runtime"
fi

step 'Building the original Rust launcher'
cargo build --manifest-path "$repo/wine-cachyos-standalone/Cargo.toml" \
    --locked --release --bin wine-cachyos-standalone --target-dir "$stage/target"
launcher="$stage/target/release/wine-cachyos-standalone"
[[ -x "$launcher" ]] || die 'Native launcher build was not found.'

# The existing standalone code creates and provisions a new prefix with
# DXVK, VKD3D-Proton, NVAPI and x64 NVML. Never use an existing production prefix.
if [[ -e "$prefix" || -L "$prefix" ]]; then
    [[ -d "$prefix" && ! -L "$prefix" && -f "$prefix/.standalone-runtime" &&
        ! -e "$prefix/.standalone-transaction" ]] ||
        die "Existing or incomplete prefix retained for inspection: $prefix"
    [[ "$(head -n 1 "$prefix/.standalone-runtime")" == "$(realpath -- "$runtime")" ]] ||
        die 'Prefix belongs to another runtime.'
    step 'Using previously prepared standalone prefix'
else
    step 'Preparing isolated prefix (Wine may display setup dialogs)'
    env WINE_CACHYOS_RUNTIME="$runtime" WINEPREFIX="$prefix" "$launcher" prepare
fi
step 'Checking Wine version'
env WINE_CACHYOS_RUNTIME="$runtime" WINEPREFIX="$prefix" "$launcher" --version

# The default command is a separate wrapper. Do not overwrite system Wine,
# users' ~/.local/bin/wine, or existing file associations.
cat > "$stage/wine" <<'WRAPPER'
#!/usr/bin/env bash
set -euo pipefail
root="$HOME/.local/share/wine-toolkit/standalone"
prefix="$root/prefix"
if [[ -n "${WINEPREFIX:-}" && "$WINEPREFIX" != "$prefix" ]]; then
    printf 'Standalone Wine uses its isolated prefix. Unset WINEPREFIX to continue.\n' >&2
    exit 1
fi
export WINEPREFIX="$prefix"
export WINE_CACHYOS_RUNTIME="$root/releases/11.0-20261015-nvidia"
exec "$root/bin/wine-cachyos-standalone" "$@"
WRAPPER
install -m 755 -- "$launcher" "$stage/launcher"
chmod 755 "$stage/wine"
printf 'wine-toolkit-standalone-v1\n' > "$stage/managed"
mv -T -- "$stage/managed" "$bin/.wine-toolkit-managed"
mv -T -- "$stage/launcher" "$bin/wine-cachyos-standalone"
mv -T -- "$stage/wine" "$bin/wine"

# For Fish set a persistent, removable startup fragment. Do not modify the
# user's fish config or other shells automatically. Current shell activation
# is printed at the end.
if [[ "$set_default" == yes ]] && command -v fish >/dev/null; then
    step 'Configuring default Wine for Fish'
    confdir="${XDG_CONFIG_HOME:-$HOME/.config}/fish/conf.d"
    conf="$confdir/wine-toolkit-standalone.fish"
    cat > "$stage/fish.conf" <<'FISH'
# Managed by Wine Toolkit standalone installer.
if test -x "$HOME/.local/share/wine-toolkit/standalone/bin/wine"
    fish_add_path --path --prepend --move "$HOME/.local/share/wine-toolkit/standalone/bin"
end
FISH
    mkdir -p -- "$confdir"
    if [[ -e "$conf" || -L "$conf" ]]; then
        if [[ -L "$conf" || ! -f "$conf" ]] || ! cmp -s -- "$conf" "$stage/fish.conf"; then
            printf 'Existing configuration preserved: %s\n' "$conf" >&2
            printf 'Set the PATH manually using the command below.\n'
        fi
    else
        # Noclobber: even a concurrently created config is not overwritten.
        (set -o noclobber; cat "$stage/fish.conf" > "$conf") ||
            printf 'Could not create Fish config; use the PATH command below.\n' >&2
    fi
fi
step 'Installed'
printf 'Activate in your current Fish terminal:\n  fish_add_path --path --prepend --move "$HOME/.local/share/wine-toolkit/standalone/bin"\n'
printf 'For Bash/Zsh, add to your shell configuration:\n  export PATH="$HOME/.local/share/wine-toolkit/standalone/bin:$PATH"\n'
printf '\nThen verify:\n  type -a wine\n  wine --version\n'
printf '\nSystem Wine, desktop file associations and old prefixes were not changed.\n'
