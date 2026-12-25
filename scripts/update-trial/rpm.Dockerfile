FROM registry.fedoraproject.org/fedora:44
RUN dnf -y -q install --setopt=install_weak_deps=False alsa-lib gtk3 webkit2gtk4.1 fontconfig freetype libxkbcommon libxkbcommon-x11 xorg-x11-server-Xvfb mesa-dri-drivers mesa-libGL \
  mesa-vulkan-drivers vulkan-loader libXcursor libXi python3 procps-ng ImageMagick xdotool expect dbus-daemon polkit google-noto-sans-cjk-vf-fonts fuse3 shadow-utils sudo > /dev/null
RUN useradd -m -s /bin/bash -G wheel me && echo me:trial | chpasswd
