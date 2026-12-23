#!/usr/bin/env bash
# Folio Rust APK: cargo -> aapt2 -> zip (libs uncompressed) -> zipalign -p -> apksigner.
# Signing key: existing svecha-rust keystore in ../svecha-rust/signing (never regenerate).
# Supabase publishable key: taken from the working Svecha app sources at build time.
set -euo pipefail
cd "$(dirname "$0")"
export RUSTUP_HOME="$HOME/workspace/rust-toolchain/rustup"
export CARGO_HOME="$HOME/workspace/rust-toolchain/cargo"
export PATH="$CARGO_HOME/bin:$PATH"
NDK="$HOME/workspace/android-toolchain/ndk"
TOOLCHAIN="$HOME/workspace/android-toolchain"
BT="$TOOLCHAIN/sdk/build-tools/34.0.0"
export JAVA_HOME="$TOOLCHAIN/jdk"
export ANDROID_HOME="$TOOLCHAIN/sdk"
export ANDROID_SDK_ROOT="$TOOLCHAIN/sdk"
export PATH="$JAVA_HOME/bin:$PATH"
CLANG="$NDK/toolchains/llvm/prebuilt/linux-x86_64/bin/aarch64-linux-android26-clang"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$CLANG"
export CC_aarch64_linux_android="$CLANG"
export AR_aarch64_linux_android="$NDK/toolchains/llvm/prebuilt/linux-x86_64/bin/llvm-ar"
export RANLIB_aarch64_linux_android="$NDK/toolchains/llvm/prebuilt/linux-x86_64/bin/llvm-ranlib"
if [ -z "${FOLIO_SUPABASE_PUBLISHABLE_KEY:-}" ]; then
  FOLIO_SUPABASE_PUBLISHABLE_KEY="$(grep -o 'sb_publishable_[A-Za-z0-9_-]*' "$HOME/workspace/svecha-reader/assets/www/app.js" | head -1)"
  export FOLIO_SUPABASE_PUBLISHABLE_KEY
fi
test -n "$FOLIO_SUPABASE_PUBLISHABLE_KEY"
cargo build --release --target aarch64-linux-android --lib -p svecha
mkdir -p build/apk/lib/arm64-v8a
cp target/aarch64-linux-android/release/libsvecha.so build/apk/lib/arm64-v8a/
cp "$NDK/toolchains/llvm/prebuilt/linux-x86_64/sysroot/usr/lib/aarch64-linux-android/libc++_shared.so" build/apk/lib/arm64-v8a/
"$NDK/toolchains/llvm/prebuilt/linux-x86_64/bin/llvm-strip" build/apk/lib/arm64-v8a/libsvecha.so
# __hash_memory shim must be defined in our lib (Slint/Skia vs NDK r27 libc++)
"$NDK/toolchains/llvm/prebuilt/linux-x86_64/bin/llvm-nm" -D build/apk/lib/arm64-v8a/libsvecha.so | grep -q " T _ZNSt6__ndk113__hash_memoryEPKvm"
"$BT/aapt2" compile --dir android/res -o build/res.zip
rm -rf build/gen && mkdir -p build/gen
"$BT/aapt2" link -I "$TOOLCHAIN/sdk/platforms/android-34/android.jar" \
  --manifest android/AndroidManifest.xml --java build/gen \
  -o build/unsigned.apk build/res.zip
# Java-мост PackageInstaller для самообновления (как в Orbit)
rm -rf build/classes build/dex && mkdir -p build/classes build/dex
find android/src build/gen -name '*.java' > build/sources.txt
"$JAVA_HOME/bin/javac" -source 8 -target 8 -encoding UTF-8 \
  -classpath "$TOOLCHAIN/sdk/platforms/android-34/android.jar" \
  -d build/classes @build/sources.txt
mapfile -d '' classes < <(find build/classes -name '*.class' -print0)
"$BT/d8" --lib "$TOOLCHAIN/sdk/platforms/android-34/android.jar" --min-api 26 --output build/dex "${classes[@]}"
(cd build/dex && zip -q ../unsigned.apk classes.dex)
(cd build/apk && zip -q -0 ../unsigned.apk lib/arm64-v8a/libsvecha.so lib/arm64-v8a/libc++_shared.so)
"$BT/zipalign" -p -f 4 build/unsigned.apk build/aligned.apk
KS="$HOME/workspace/svecha-rust/signing/svecha-rust.keystore"
test -f "$KS"
# Keystore password lives in the old project build script; read it without printing.
PASS="$(sed -n 's/.*--ks-pass pass:\([^ ]*\).*/\1/p' "$HOME/workspace/svecha-rust/build-apk.sh" | head -1)"
test -n "$PASS"
"$BT/apksigner" sign --ks "$KS" --ks-key-alias svecha-rust \
  --ks-pass "pass:$PASS" --key-pass "pass:$PASS" \
  --out folio-rust.apk build/aligned.apk
"$BT/apksigner" verify --verbose folio-rust.apk
ls -lh folio-rust.apk
