#!/bin/sh
# Stub hole resolver: reads AIL2_NODE / AIL2_CONTRACT (also JSON on stdin) and prints a JSON value.
case "$AIL2_CONTRACT" in
  number) echo 42 ;;
  string) echo '"resolved-by-stub"' ;;
  *) echo null ;;
esac
