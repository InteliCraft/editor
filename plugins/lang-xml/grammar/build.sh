#!/bin/sh
# Rebuilds tree-sitter-xml.wasm from the tree-sitter-xml 0.7.0 sources
# (https://github.com/tree-sitter-grammars/tree-sitter-xml, MIT, or the
# `tree-sitter-xml` crate), the way `tree-sitter build --wasm` does, with a
# clang that targets wasm32 and wasm-ld. The scanner's libc calls are
# imported from the host's tree-sitter Wasm stdlib, so a few declarations
# stand in for the C headers.
#
#   plugins/lang-xml/grammar/build.sh /path/to/tree-sitter-xml-0.7.0
set -eu
src=${1:?usage: build.sh <tree-sitter-xml source dir>}
out=$(cd "$(dirname "$0")" && pwd)/tree-sitter-xml.wasm
shim=$(mktemp -d)
trap 'rm -rf "$shim"' EXIT
cat > "$shim/stdlib.h" <<'H'
#pragma once
#include <stddef.h>
void *malloc(size_t);
void *calloc(size_t, size_t);
void *realloc(void *, size_t);
void free(void *);
void abort(void);
H
cat > "$shim/string.h" <<'H'
#pragma once
#include <stddef.h>
void *memchr(const void *, int, size_t);
int memcmp(const void *, const void *, size_t);
void *memcpy(void *, const void *, size_t);
void *memmove(void *, const void *, size_t);
void *memset(void *, int, size_t);
int strcmp(const char *, const char *);
size_t strlen(const char *);
int strncmp(const char *, const char *, size_t);
char *strncpy(char *, const char *, size_t);
H
cat > "$shim/wctype.h" <<'H'
#pragma once
typedef unsigned int wint_t;
int iswalnum(wint_t); int iswalpha(wint_t); int iswblank(wint_t);
int iswdigit(wint_t); int iswlower(wint_t); int iswpunct(wint_t);
int iswspace(wint_t); int iswupper(wint_t); int iswxdigit(wint_t);
wint_t towlower(wint_t); wint_t towupper(wint_t);
H
printf '#pragma once\n#define assert(x) ((void)0)\n' > "$shim/assert.h"
printf '#pragma once\n' > "$shim/stdio.h"
clang --target=wasm32-unknown-unknown -fPIC -shared -Os -nostdlib \
    -fno-exceptions -fvisibility=hidden \
    -Wl,--export=tree_sitter_xml -Wl,--allow-undefined -Wl,--no-entry \
    -I "$shim" -I "$src/xml/src" \
    "$src/xml/src/parser.c" "$src/xml/src/scanner.c" -o "$out"
echo "wrote $out"
