#!/bin/bash
# package_duo.sh [--local] [--debug] [--id <application id>] <out.apk>
#
# TboiDroid Duo's APK, from android/build-jit/libisaac.so (build_android.py --jit --skip-java --skip-apk), the Java, the resources
# and the panel. Needs a JDK and the Android SDK:
#   ANDROID_HOME        the SDK, with platforms/android-35 and build-tools/35.0.0
#   KEYSTORE, KEYPASS   the signing key, and a file with its password (left out: a key made for the occasion)
#   VERSION, CODE       0.2.0 and 2 if left out
# --local  also brings what is in android/assets-local: mods that may not be shared
# --debug  android:debuggable, and with it files/dev.lua (DuoPanel.devScript)
set -euo pipefail
A=$(cd "$(dirname "$0")" && pwd); LOCAL=; DEBUG=; ID=io.github.espi0207.tboidroidduo
while [ $# -gt 1 ]; do case $1 in --local) LOCAL=1;; --debug) DEBUG=1;; --id) ID=$2; shift;; *) echo "what is $1?" >&2; exit 2;; esac; shift; done
OUT=$(realpath -m "$1"); V=${VERSION:-0.2.0}; C=${CODE:-2}
J=$ANDROID_HOME/platforms/android-35/android.jar; B=$ANDROID_HOME/build-tools/35.0.0
AL=${OPENAL:-$A/vendor/openal-soft-1.24.3/build-android/libopenal.so}
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT; cd "$T"; mkdir cls dex gen
cp -r "$A/assets" assets; cp "$A/AndroidManifest.xml" m.xml
if [ -n "$LOCAL" ] && [ -d "$A/assets-local/mods" ]; then
  mkdir -p assets/mods; cp -r "$A/assets-local/mods/." assets/mods/
fi
if [ -n "$DEBUG" ]; then V=$V-dev; else sed -i '/android:debuggable/d' m.xml; fi
"$B/aapt2" compile --dir "$A/res" -o res.zip
"$B/aapt2" link -o base.apk --manifest m.xml -I "$J" -A assets res.zip --min-sdk-version 30 --target-sdk-version 34 \
  --java gen --rename-manifest-package "$ID" --version-code "$C" --version-name "$V"
find "$A/java" gen -name '*.java' > src.txt
javac -encoding UTF-8 -nowarn --release 8 -Xlint:-options -classpath "$J" -d cls @src.txt
find cls -name '*.class' > cls.txt
"$B/d8" --release --min-api 30 --lib "$J" --output dex @cls.txt
mkdir -p lib/arm64-v8a; cp "$AL" lib/arm64-v8a/; "$(ls "$ANDROID_HOME"/ndk/*/toolchains/llvm/prebuilt/linux-x86_64/bin/llvm-strip | tail -1)" --strip-unneeded -o lib/arm64-v8a/libisaac.so "$A/build-jit/libisaac.so"; cp dex/classes.dex .
python3 - <<'PY'
import glob, zipfile
with zipfile.ZipFile('base.apk', 'a') as z:
    for f in ['classes.dex'] + sorted(glob.glob('lib/*/*.so')): z.write(f, f, zipfile.ZIP_STORED)
PY
"$B/zipalign" -P 16 -f 4 base.apk al.apk
if [ -z "${KEYSTORE:-}" ]; then
  echo "no KEYSTORE: signed with a key made for the occasion" >&2; KEYSTORE=$T/k.jks; KEYPASS=$T/k; echo temporary > "$KEYPASS"
  keytool -genkeypair -keystore "$KEYSTORE" -storepass:file "$KEYPASS" -alias k -keyalg RSA -validity 10000 -dname CN=local 2>/dev/null
fi
mkdir -p "$(dirname "$OUT")"
"$B/apksigner" sign --ks "$KEYSTORE" --ks-pass "file:$KEYPASS" --out "$OUT" al.apk
rm -f "$OUT.idsig"; "$B/aapt2" dump badging "$OUT" | head -1
