#!/usr/bin/env bash
# Folio Rust APK: cargo -> aapt2 -> zip (libs uncompressed) -> zipalign -p -> apksigner.
# This script is for the external Android builder. No signing material is generated.
set -euo pipefail
cd "$(dirname "$0")"
: "${FOLIO_KEYSTORE:?Set the path to the existing Folio Rust keystore}"
: "${FOLIO_STORE_PASS_FILE:?Set the path to its private password file}"
KEY_PASS_FILE="${FOLIO_KEY_PASS_FILE:-$FOLIO_STORE_PASS_FILE}"
for file in "$FOLIO_KEYSTORE" "$FOLIO_STORE_PASS_FILE" "$KEY_PASS_FILE"; do
  [[ -f "$file" && -r "$file" && -s "$file" ]] || { echo "Existing signing inputs unavailable" >&2; exit 1; }
done
TOOLCHAIN="${FOLIO_TOOLCHAIN:-$HOME/workspace/android-toolchain}"
if [[ -z "${CARGO_HOME:-}" && -d "$HOME/workspace/rust-toolchain/cargo" ]]; then
  export CARGO_HOME="$HOME/workspace/rust-toolchain/cargo"
fi
if [[ -z "${RUSTUP_HOME:-}" && -d "$HOME/workspace/rust-toolchain/rustup" ]]; then
  export RUSTUP_HOME="$HOME/workspace/rust-toolchain/rustup"
fi
export PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH"
NDK="${ANDROID_NDK_HOME:-$TOOLCHAIN/ndk}"
export JAVA_HOME="${JAVA_HOME:-$TOOLCHAIN/jdk}"
export ANDROID_HOME="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-$TOOLCHAIN/sdk}}"
export ANDROID_SDK_ROOT="$ANDROID_HOME"
BT="${FOLIO_BUILD_TOOLS:-$ANDROID_HOME/build-tools/34.0.0}"
export PATH="$JAVA_HOME/bin:$PATH"
CLANG="$NDK/toolchains/llvm/prebuilt/linux-x86_64/bin/aarch64-linux-android26-clang"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$CLANG"
export CC_aarch64_linux_android="$CLANG"
export AR_aarch64_linux_android="$NDK/toolchains/llvm/prebuilt/linux-x86_64/bin/llvm-ar"
export RANLIB_aarch64_linux_android="$NDK/toolchains/llvm/prebuilt/linux-x86_64/bin/llvm-ranlib"
# Optional public build configuration. Without it, local reading remains available.
cargo build --locked --release --target aarch64-linux-android --lib -p svecha
mkdir -p build/apk/lib/arm64-v8a
cp target/aarch64-linux-android/release/libsvecha.so build/apk/lib/arm64-v8a/
cp "$NDK/toolchains/llvm/prebuilt/linux-x86_64/sysroot/usr/lib/aarch64-linux-android/libc++_shared.so" build/apk/lib/arm64-v8a/
"$NDK/toolchains/llvm/prebuilt/linux-x86_64/bin/llvm-strip" build/apk/lib/arm64-v8a/libsvecha.so
# __hash_memory shim must be defined in our lib (Slint/Skia vs NDK r27 libc++)
"$NDK/toolchains/llvm/prebuilt/linux-x86_64/bin/llvm-nm" -D build/apk/lib/arm64-v8a/libsvecha.so | grep " T _ZNSt6__ndk113__hash_memoryEPKvm" >/dev/null
"$BT/aapt2" compile --dir android/res -o build/res.zip
rm -rf build/gen && mkdir -p build/gen
"$BT/aapt2" link -I "$ANDROID_HOME/platforms/android-34/android.jar" \
  --manifest android/AndroidManifest.xml --java build/gen \
  -o build/unsigned.apk build/res.zip
# Java-мост PackageInstaller для самообновления (как в Orbit)
rm -rf build/classes build/dex && mkdir -p build/classes build/dex
find android/src build/gen -name '*.java' > build/sources.txt
"$JAVA_HOME/bin/javac" -source 8 -target 8 -encoding UTF-8 \
  -classpath "$ANDROID_HOME/platforms/android-34/android.jar" \
  -d build/classes @build/sources.txt
mapfile -d '' classes < <(find build/classes -name '*.class' -print0)
"$BT/d8" --lib "$ANDROID_HOME/platforms/android-34/android.jar" --min-api 26 --output build/dex "${classes[@]}"
(cd build/dex && zip -q ../unsigned.apk classes.dex)
(cd build/apk && zip -q -0 ../unsigned.apk lib/arm64-v8a/libsvecha.so lib/arm64-v8a/libc++_shared.so)
"$BT/zipalign" -p -f 4 build/unsigned.apk build/aligned.apk
"$BT/apksigner" sign --ks "$FOLIO_KEYSTORE" --ks-key-alias "${FOLIO_KEY_ALIAS:-svecha-rust}" \
  --ks-pass "file:$FOLIO_STORE_PASS_FILE" --key-pass "file:$KEY_PASS_FILE" \
  --out folio-rust.apk build/aligned.apk
"$BT/apksigner" verify --verbose --print-certs folio-rust.apk
ls -lh folio-rust.apk
