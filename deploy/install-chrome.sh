#!/usr/bin/env bash
# Pasang Google Chrome stable di Debian/Ubuntu x86_64.
set -euo pipefail

if [ "$(uname -m)" != "x86_64" ]; then
    echo "Google Chrome hanya tersedia untuk x86_64."
    echo "Untuk ARM, pasang Chromium dari distro: sudo apt install chromium"
    exit 1
fi

if command -v google-chrome >/dev/null 2>&1; then
    google-chrome --version
    exit 0
fi

sudo apt-get update
sudo apt-get install -y wget ca-certificates
wget -q -O - https://dl.google.com/linux/linux_signing_key.pub |
    sudo gpg --dearmor -o /usr/share/keyrings/google-chrome.gpg
echo "deb [arch=amd64 signed-by=/usr/share/keyrings/google-chrome.gpg] https://dl.google.com/linux/chrome/deb/ stable main" |
    sudo tee /etc/apt/sources.list.d/google-chrome.list >/dev/null
sudo apt-get update
sudo apt-get install -y google-chrome-stable
google-chrome --version
