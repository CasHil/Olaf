#!/bin/sh
# The replay test runs every case script with sh: hand over to Python.
exec python3 "$(dirname "$0")/rest_session.py" "$@"
