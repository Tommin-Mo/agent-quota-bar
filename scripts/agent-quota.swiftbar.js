#!/bin/sh
':' //; exec "$(dirname "$(/bin/realpath "$0")")/quota" swiftbar "$@"
// Keep explicit `node script.js` invocations compatible as well.
require('./quota-entry.js')('swiftbar');
