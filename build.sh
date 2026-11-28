#!/usr/bin/env bash
# Linux build: checks, tests, release binary in dist/.
# Requires Rust and the GTK 3 development files (Arch: gtk3, Debian/Ubuntu: libgtk-3-dev, Fedora: gtk3-devel).
set -euo pipefail
cd "$(dirname "$0")"

cargo fmt --check
cargo test --locked
cargo clippy --all-targets --locked -- -D warnings
cargo build --release --locked

mkdir -p dist
# Write next to the target and rename, so a running copy keeps its file intact.
cp target/release/simplenotes dist/.simplenotes.next
mv -f dist/.simplenotes.next dist/simplenotes
cp README.md dist/README.md
echo "Ready: dist/simplenotes"

if [[ "${1:-}" == "--install" ]]; then
    bin="${HOME}/.local/bin"
    apps="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
    mkdir -p "$bin" "$apps"
    cp dist/simplenotes "$bin/.simplenotes.next"
    mv -f "$bin/.simplenotes.next" "$bin/simplenotes"
    cat > "$apps/simplenotes.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=SimpleNotes
Comment=Desktop sticky notes and to-do lists
Exec="$bin/simplenotes"
Icon=accessories-text-editor
Terminal=false
Categories=Utility;
EOF
    echo "Installed: $bin/simplenotes (also in your application menu)"
fi
