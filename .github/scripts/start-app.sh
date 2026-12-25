#!/usr/bin/env bash
# Starts the finished app, checks that it keeps running, and photographs it.
set -u
mkdir -p screens
case "$RUNNER_OS" in
  Linux)
    app=$(find target/release/bundle/appimage -name 'MusicCast*.AppImage'); chmod +x "$app"
    logs="$HOME/.local/share/app.musiccastcontroller/logs" ;;
  macOS)
    app="target/universal-apple-darwin/release/bundle/macos/MusicCast Controller.app"
    codesign --verify --deep --strict "$app" && echo "signature is intact"
    lipo -archs "$app/Contents/MacOS/musiccast-controller"
    app="$app/Contents/MacOS/musiccast-controller"
    logs="$HOME/Library/Logs/app.musiccastcontroller" ;;
  Windows)
    app="target/release/musiccast-controller.exe"
    logs="$(cygpath "$LOCALAPPDATA")/app.musiccastcontroller/logs" ;;
esac
"$app" > output.txt 2>&1 &
pid=$!
sleep 20
case "$RUNNER_OS" in
  Linux) import -window root screens/linux.png ;;
  macOS) screencapture -x screens/macos.png ;;
  Windows) powershell -NoProfile -Command 'Add-Type -AssemblyName System.Windows.Forms,System.Drawing; $b=[System.Windows.Forms.Screen]::PrimaryScreen.Bounds; $i=New-Object System.Drawing.Bitmap $b.Width,$b.Height; [System.Drawing.Graphics]::FromImage($i).CopyFromScreen(0,0,0,0,$i.Size); $i.Save("screens\windows.png")' ;;
esac || echo "no picture"
failed=0
kill -0 $pid 2>/dev/null && echo "still running after 20 s" || { echo "::error::the app stopped by itself"; failed=1; }
echo "--- output"; head -40 output.txt
echo "--- log"; cat "$logs"/*.log | tail -40
grep -q "internal error" "$logs"/*.log && { echo "::error::the app reported an internal error"; failed=1; }
kill $pid 2>/dev/null
exit $failed
