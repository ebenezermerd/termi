#!/bin/sh
# Hands what Claude Code says to termi. It prints nothing and always succeeds, so that it can never
# stop, change or allow a command, whether termi is there or not.
for termi in "$(command -v termi)" "$HOME/.local/bin/termi" "$HOME/.cargo/bin/termi" \
    /opt/homebrew/bin/termi /usr/local/bin/termi; do
    if [ -x "$termi" ]; then
        "$termi" heard all >/dev/null 2>&1
        break
    fi
done
exit 0
