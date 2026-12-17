#!/usr/bin/env bash
# Sets up a Fedora machine to build and run wifi-vrx: packages, the Rust and Go toolchains (mise.toml), mediamtx,
# USB access to the adapters, then builds everything. Safe to run again; each step skips what is already done.
#
#   script/setup-fedora.sh [options]
#
#   --no-build        install only; don't run `rake build iq` or build the server
#   --no-rpmfusion    keep Fedora's ffmpeg-free (no libx264, so the server's x264 encoder won't work)
#   --keep-rtw88      don't blacklist the kernel's rtw88_8822bu driver (wvrx-iq then can't own the adapters)
#   --open-firewall   open the server's ports in firewalld's default zone
#   --dry-run         print what would run, change nothing
#
# Run it as yourself, not root: it uses sudo for the system steps, and installs the toolchains for your user.
set -euo pipefail

repo=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
cd "$repo"
build=1 rpmfusion=1 rtw88_blacklist=1 firewall=0 dry=0
for arg in "$@"; do
  case $arg in
    --no-build) build=0 ;;
    --no-rpmfusion) rpmfusion=0 ;;
    --keep-rtw88) rtw88_blacklist=0 ;;
    --open-firewall) firewall=1 ;;
    --dry-run) dry=1 ;;
    -h | --help) sed -n '2,13p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "unknown option: $arg (see --help)" >&2; exit 2 ;;
  esac
done

say() { printf '\n\033[1m==> %s\033[0m\n' "$*"; }
run() {
  if ((dry)); then printf '+ %s\n' "$*"; else "$@"; fi
}
sudo_run() {
  if ((EUID == 0)); then run "$@"; else run sudo "$@"; fi
}
have() { command -v "$1" >/dev/null 2>&1; }
# install_file SRC DEST: copy a file from linux/ into a system directory, root-owned, mode 644.
install_file() { sudo_run install -D -m 0644 "$1" "$2"; }

if ((EUID == 0)) && ((!dry)); then
  echo "run this as your own user; it calls sudo where it needs root" >&2
  exit 1
fi
# shellcheck source=/dev/null
. /etc/os-release
if [[ ${ID:-} != fedora ]]; then
  echo "warning: written for Fedora, this is ${PRETTY_NAME:-unknown}; carrying on" >&2
fi
fedora=$(rpm -E %fedora)
arch=$(uname -m)
user=$(id -un)
bindir=$(systemd-path user-binaries)

say "Fedora packages"
# Build: C/C++ for wvrx-iq (wifi-sdr, devourer), libusb, xxd and MIPS binutils for wifi-sdr's on-chip programs.
# Ruby's build dependencies are there for mise, which may compile Ruby; rake comes with Ruby.
packages=(
  gcc gcc-c++ make cmake ninja-build git pkgconf-pkg-config libusb1-devel xxd binutils-mips64-linux-gnu
  usbutils curl tar gzip 'dnf-command(copr)'
  openssl-devel libyaml-devel readline-devel zlib-ng-compat-devel libffi-devel gmp-devel
)
sudo_run dnf install -y "${packages[@]}"

say "ffmpeg"
if ((rpmfusion)); then
  # Fedora's ffmpeg-free has no libx264, which the server uses on Linux; RPM Fusion's ffmpeg does (and ffplay).
  if ! rpm -q rpmfusion-free-release >/dev/null 2>&1; then
    sudo_run dnf install -y "https://mirrors.rpmfusion.org/free/fedora/rpmfusion-free-release-${fedora}.noarch.rpm"
  fi
  if rpm -q ffmpeg-free >/dev/null 2>&1; then
    sudo_run dnf swap -y ffmpeg-free ffmpeg --allowerasing
  else
    sudo_run dnf install -y ffmpeg
  fi
else
  sudo_run dnf install -y ffmpeg-free
fi

say "MIPS binutils"
# wifi-sdr wants mipsel-linux-gnu-{as,ld,objcopy}. Fedora ships only the mips64 cross binutils, which assemble and
# link the same 32-bit little-endian programs when told to (-32, -m elf32ltsmip); these wrappers do that.
if have mipsel-linux-gnu-as && have mipsel-linux-gnu-ld && have mipsel-linux-gnu-objcopy; then
  echo "mipsel-linux-gnu tools already on PATH"
else
  run mkdir -p "$bindir"
  declare -A wrap=([as]='mips64-linux-gnu-as -32' [ld]='mips64-linux-gnu-ld -m elf32ltsmip' [objcopy]='mips64-linux-gnu-objcopy')
  for tool in as ld objcopy; do
    dest="$bindir/mipsel-linux-gnu-$tool"
    if ((dry)); then
      echo "+ write $dest: exec ${wrap[$tool]} \"\$@\""
    else
      printf '#!/bin/sh\n# wifi-vrx: mipsel via Fedora'"'"'s mips64 cross binutils (script/setup-fedora.sh)\nexec %s "$@"\n' \
        "${wrap[$tool]}" >"$dest"
      chmod 0755 "$dest"
    fi
  done
  echo "wrote mipsel-linux-gnu-{as,ld,objcopy} in $bindir"
fi

say "mise (Rust and Go at mise.toml's versions)"
if ! have mise; then
  sudo_run dnf copr enable -y jdxcode/mise
  sudo_run dnf install -y mise
fi
run mise trust "$repo/mise.toml"
run mise install
if ! grep -qs 'mise activate' "$HOME/.bashrc"; then
  if ((dry)); then
    echo "+ append 'eval \"\$(mise activate bash)\"' to ~/.bashrc"
  else
    # shellcheck disable=SC2016 # written for the shell to expand later
    printf '\n# wifi-vrx: tools from mise.toml\neval "$(mise activate bash)"\n' >>"$HOME/.bashrc"
  fi
  echo "added mise activate to ~/.bashrc (other shells: https://mise.jdx.dev/getting-started.html)"
fi

say "mediamtx"
if have mediamtx; then
  echo "mediamtx already on PATH: $(command -v mediamtx)"
else
  case $arch in
    x86_64) mtx_arch=amd64 ;;
    aarch64) mtx_arch=arm64 ;;
    *) echo "no mediamtx release for $arch; install it by hand" >&2; exit 1 ;;
  esac
  # The latest release, like brew's on the Mac.
  if ((dry)); then
    tag=vLATEST
  else
    # releases/latest redirects to the latest tag's page
    latest=$(curl -fsSLI -o /dev/null -w '%{url_effective}' https://github.com/bluenviron/mediamtx/releases/latest)
    tag=${latest##*/}
  fi
  url="https://github.com/bluenviron/mediamtx/releases/download/${tag}/mediamtx_${tag}_linux_${mtx_arch}.tar.gz"
  run mkdir -p "$bindir"
  if ((dry)); then
    echo "+ curl $url | tar -xz -C $bindir mediamtx"
  else
    curl -fsSL "$url" | tar -xz -C "$bindir" mediamtx
  fi
  echo "installed mediamtx $tag in $bindir"
fi

say "USB access to the adapters"
rules=/etc/udev/rules.d/70-wifi-vrx.rules
blacklist=/etc/modprobe.d/wifi-vrx-rtw88.conf
usbfs=/etc/tmpfiles.d/wifi-vrx-usbfs.conf
if ! getent group wifi-vrx >/dev/null; then
  sudo_run groupadd --system wifi-vrx
fi
if ! id -nG "$user" | tr ' ' '\n' | grep -qx wifi-vrx; then
  sudo_run usermod -aG wifi-vrx "$user"
  relogin=1
fi
install_file "$repo/linux/70-wifi-vrx.rules" "$rules"
install_file "$repo/linux/wifi-vrx-usbfs.conf" "$usbfs"
sudo_run systemd-tmpfiles --create "$usbfs"
if ((rtw88_blacklist)); then
  install_file "$repo/linux/wifi-vrx-rtw88.conf" "$blacklist"
  sudo_run modprobe -r rtw88_8822bu 2>/dev/null || true
else
  echo "leaving rtw88_8822bu alone (--keep-rtw88)"
fi
sudo_run udevadm control --reload
sudo_run udevadm trigger --subsystem-match=usb --attr-match=idVendor=2357
sudo_run udevadm trigger --subsystem-match=usb --attr-match=idVendor=0bda

if ((firewall)); then
  say "firewall"
  if systemctl is-active --quiet firewalld; then
    # web page and API, RTSP (OBS), RTMP (FPV Trackside), WebRTC signalling and its UDP media
    for p in 8090/tcp 8554/tcp 1935/tcp 8889/tcp 8189/udp; do
      sudo_run firewall-cmd --permanent --add-port="$p"
    done
    sudo_run firewall-cmd --reload
  else
    echo "firewalld isn't running; nothing to open"
  fi
fi

if ((build)); then
  say "build"
  # wifi-sdr's build finds the mipsel wrappers and mediamtx's directory on PATH
  case ":$PATH:" in *":$bindir:"*) ;; *) export PATH="$bindir:$PATH" ;; esac
  run mise exec -- rake build iq target/wvrx-server
fi

say "done"
cat <<EOF
Next:
  - Replug the adapters, so the udev rule and the rtw88 blacklist apply to them.${relogin:+
  - Log out and in again: you were added to the wifi-vrx group (the logged-in seat already has access).}
  - Open a new shell (for mise), then in $repo:
      rake server FAKE=2    test patterns, no adapters
      rake server           the attached adapters; web page on http://localhost:8090
EOF
case ":$PATH:" in
  *":$bindir:"*) ;;
  *) echo "  - $bindir is not on PATH; add it, for mediamtx and the mipsel wrappers." ;;
esac
