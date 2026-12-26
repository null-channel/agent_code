# Sourced by the Android build and verification scripts.
sdk_dir=${ANDROID_HOME:-${ANDROID_SDK_ROOT:-$HOME/Android/Sdk}}
tools_dir="$sdk_dir/build-tools/${ANDROID_BUILD_TOOLS_VERSION:-34.0.0}"
android_jar="$sdk_dir/platforms/android-34/android.jar"
min_sdk=26
target_sdk=34

if [[ ! -f "$android_jar" || ! -x "$tools_dir/aapt2" ]]; then
    printf 'Android SDK platform 34 and build-tools %s are required. Set ANDROID_HOME to the SDK directory.\n' \
        "${ANDROID_BUILD_TOOLS_VERSION:-34.0.0}" >&2
    exit 1
fi
