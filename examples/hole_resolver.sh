#!/bin/sh
# Stub hole resolver: reads AIL_NODE / AIL_CONTRACT (also JSON on stdin) and prints a JSON value.
case "$AIL_CONTRACT" in
  number) echo 42 ;;
  string) echo '"resolved-by-stub"' ;;
  *) echo null ;;
esac
