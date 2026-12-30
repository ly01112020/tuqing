#!/bin/sh
set -eu
cd "$(dirname "$0")"
platform=macos
. ./scripts/package-common.sh

app="$payload/Tuqing.app"
contents="$app/Contents"
mkdir -p "$contents/MacOS" "$contents/Resources"
cp "$binary" "$contents/MacOS/tuqing"

icons="$stage/Tuqing.iconset"
mkdir "$icons"
for size in 16 32 128 256 512; do
    for scale in 1 2; do
        suffix=""
        if [ "$scale" = 2 ]; then suffix="@2x"; fi
        pixels=$((size * scale))
        sips -z "$pixels" "$pixels" assets/yangmei-96.png \
            --out "$icons/icon_${size}x${size}$suffix.png" >/dev/null
    done
done
iconutil -c icns "$icons" -o "$contents/Resources/Tuqing.icns"

release=${version%%[-+]*}
cat > "$contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleIdentifier</key><string>com.github.ly01112020.tuqing</string>
    <key>CFBundleName</key><string>Tuqing</string>
    <key>CFBundleDisplayName</key><string>图轻</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleExecutable</key><string>tuqing</string>
    <key>CFBundleIconFile</key><string>Tuqing.icns</string>
    <key>CFBundleShortVersionString</key><string>$release</string>
    <key>CFBundleVersion</key><string>$release</string>
    <key>NSLocalNetworkUsageDescription</key><string>开启局域网服务后，允许同一网络的设备连接图轻进行图片压缩。</string>
</dict>
</plist>
EOF
plutil -lint "$contents/Info.plist"
codesign --force --sign - "$app"
codesign --verify --strict "$app"
ditto -c -k --sequesterRsrc "$payload" "$stage/$name.zip"
mv -f "$stage/$name.zip" "$dist/$name.zip"
echo "Created $dist/$name.zip"
