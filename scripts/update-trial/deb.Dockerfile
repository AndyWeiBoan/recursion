# A clean Ubuntu to be updated in: a screen of its own, polkit, and someone who has to type a password.
FROM ubuntu:24.04
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update -qq && apt-get install -y -qq --no-install-recommends libasound2t64 libwebkit2gtk-4.1-0 libgtk-3-0 libfontconfig1 libfreetype6 libxkbcommon0 libxkbcommon-x11-0 \
  libx11-xcb1 libxcursor1 libxi6 libgl1-mesa-dri libgl1 libegl1 mesa-vulkan-drivers ca-certificates xvfb xdotool imagemagick python3 procps expect dbus polkitd pkexec sudo fonts-noto-cjk fuse3 curl > /dev/null
# Its own "ubuntu" away, or polkit asks who of the two is there.
RUN userdel -r ubuntu; useradd -m -s /bin/bash -G sudo me && echo me:trial | chpasswd
