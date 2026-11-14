#!/bin/sh

cargo clean
cargo build --target wasm32-unknown-unknown --release --workspace --exclude flo_scene_wasm_nostd_test

# The no_std test must be built on its own to avoid bringing std in via the workspace
cargo build --target wasm32-unknown-unknown --release -p flo_scene_wasm_nostd_test

WASM_FEATURES="--enable-bulk-memory --enable-bulk-memory-opt --enable-multivalue --enable-mutable-globals --enable-nontrapping-float-to-int --enable-reference-types --enable-sign-ext"

wasm-opt -Oz $WASM_FEATURES -o wasm/flo_scene_wasm_buffer_tests.wasm target/wasm32-unknown-unknown/release/flo_scene_wasm_buffer_tests.wasm
wasm-opt -Oz $WASM_FEATURES -o wasm/flo_scene_wasm_subprogram_test.wasm target/wasm32-unknown-unknown/release/flo_scene_wasm_subprogram_test.wasm
wasm-opt -Oz $WASM_FEATURES -o wasm/flo_scene_wasm_nostd_test.wasm target/wasm32-unknown-unknown/release/flo_scene_wasm_nostd_test.wasm

# cp target/wasm32-unknown-unknown/release/*.wasm ./wasm
