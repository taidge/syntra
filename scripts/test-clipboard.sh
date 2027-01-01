#!/usr/bin/env bash
# One private X server per engine. Never give xclip the caller's display.
set -euo pipefail
cd "$(dirname "$0")/.."
for engine in chromium firefox; do
    env -u WAYLAND_DISPLAY GDK_BACKEND=x11 MOZ_ENABLE_WAYLAND=0 SYNTRA_CLIPBOARD_BROWSER="$engine" \
        xvfb-run -a -s "-screen 0 1440x900x24 -nolisten tcp" bash -c '
            export NO_PROXY=127.0.0.1,localhost no_proxy=127.0.0.1,localhost
            export SYNTRA_CLIPBOARD_DISPLAY="$DISPLAY"
            exec pwsh ./scripts/test-e2e.ps1 -SkipBuild -Project clipboard "$@"
        ' bash "$@"
done
