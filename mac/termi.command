#!/bin/sh
# Opened by the settings app, so that termi starts in the user's own terminal.
exec "$(dirname "$0")/../MacOS/termi"
